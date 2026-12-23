//! OrbolayBridge (`src/equicordplugins/orbolayBridge/index.tsx`, GPL-3.0-or-later): tells the Orbolay overlay running
//! on this machine who is in the call, who speaks, and which messages came, and does what its buttons ask.

use super::super::Root;
use super::super::saved::ToastIcon;
use crate::net::Request;
use crate::plugins::State;
use crate::plugins::orbolay_bridge::{COMMAND_KEY, DEFAULT_PORT, OPEN_KEY, Told};
use dc_state::{Id, User};
use gpui::Context;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use tokio::sync::mpsc::UnboundedSender;

const ID: &str = "OrbolayBridge";

#[derive(Default)]
struct Bridge {
    /// The connection's port and line in; `None` while the plugin is off.
    link: Option<(u16, UnboundedSender<String>)>,
    open: bool,
    /// The account and the streamer mode the overlay was told of.
    account: Option<Id>,
    streamer: Option<bool>,
    /// The overlay shows the chat of the voice channel.
    chat: bool,
    told: Told,
}

thread_local! {
    static BRIDGE: RefCell<Bridge> = RefCell::new(Bridge::default());
}

impl Bridge {
    fn send(&self, line: &Value) {
        if let Some((_, lines)) = &self.link
            && self.open
        {
            let _ = lines.send(line.to_string());
        }
    }

    /// Forgets what the overlay was told: it starts empty with every connection.
    fn reset(&mut self, open: bool) {
        *self = Self {
            link: self.link.take(),
            open,
            ..Self::default()
        };
    }
}

fn port_in(state: &State) -> Option<u16> {
    state.is_on(ID).then(|| {
        state
            .value(ID, "port")
            .as_f64()
            .unwrap_or(f64::from(DEFAULT_PORT))
            .clamp(1024., 65535.) as u16
    })
}

fn open() -> bool {
    BRIDGE.with(|bridge| bridge.borrow().open)
}

/// The author's picture; the overlay always wants one with a notification.
fn picture(user: &User) -> String {
    match &user.avatar {
        Some(hash) => format!(
            "https://cdn.discordapp.com/avatars/{}/{hash}.png?size=80",
            user.id
        ),
        None => format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (user.id >> 22) % 6
        ),
    }
}

impl Root {
    /// Starts or ends the connection with the plugin, and keeps the overlay's account, streamer mode and call current.
    pub(in crate::ui) fn orbolay_ensure(&mut self) {
        let port = if crate::plugins::bypassed() {
            None
        } else {
            crate::plugins::with(port_in)
        };
        let running = BRIDGE.with(|bridge| bridge.borrow().link.as_ref().map(|link| link.0));
        if port != running {
            let link = port.map(|port| {
                crate::plugins::note(ID);
                let (lines, outgoing) = tokio::sync::mpsc::unbounded_channel();
                let _ = self.requests.send(Request::PluginOrbolay { port, outgoing });
                (port, lines)
            });
            BRIDGE.with(|bridge| {
                *bridge.borrow_mut() = Bridge {
                    link,
                    ..Bridge::default()
                }
            });
            return;
        }
        if !open() {
            return;
        }
        let Some(me) = self.stores.current_user.as_ref().map(|user| user.id) else {
            return;
        };
        let streamer = self.streamer_mode_enabled();
        let room = self.call.as_ref().map(|call| call.channel);
        let moved = BRIDGE.with(|bridge| {
            let mut bridge = bridge.borrow_mut();
            let new_account = bridge.account != Some(me);
            if new_account {
                bridge.account = Some(me);
                bridge.send(&json!({"cmd": "REGISTER_CONFIG", "userId": me.to_string()}));
            }
            if bridge.streamer != Some(streamer) {
                bridge.streamer = Some(streamer);
                bridge.send(&json!({"cmd": "STREAMER_MODE", "enabled": streamer}));
            }
            new_account || bridge.told.channel != room
        });
        if moved {
            self.orbolay_sync();
            if room.is_some() {
                self.orbolay_sounds();
            }
        }
    }

    /// Tells the overlay what changed in the call.
    fn orbolay_sync(&self) {
        if !open() {
            return;
        }
        let room = self.call.as_ref().map(|call| {
            let people = self
                .stores
                .voice_states
                .get(&call.guild)
                .into_iter()
                .flatten()
                .filter(|state| state.channel_id == call.channel)
                .map(|state| {
                    let person = self.orbolay_person(call.guild, state);
                    (state.user_id, person)
                })
                .collect::<HashMap<_, _>>();
            (call.channel, people)
        });
        BRIDGE.with(|bridge| {
            let mut bridge = bridge.borrow_mut();
            for line in bridge.told.catch_up(room) {
                bridge.send(&line);
            }
        });
    }

    /// `stateToPayload`.
    fn orbolay_person(&self, guild: Id, state: &dc_state::VoiceState) -> Value {
        let user = self.voice_user_identity((guild != 0).then_some(guild), state.user_id);
        json!({
            "userId": state.user_id.to_string(),
            "username": self.orbolay_name(guild, &user),
            "avatarUrl": user.avatar,
            "channelId": state.channel_id.to_string(),
            "deaf": state.deaf || state.self_deaf,
            "mute": state.mute || state.self_mute,
            "streaming": state.self_stream,
            "speaking": false,
        })
    }

    /// `usernameFor`: the server nickname, or a friend's own one in a private call. Nothing until the person is known.
    fn orbolay_name(&self, guild: Id, user: &User) -> Option<String> {
        let nick = if guild == 0 {
            self.nickname_for(user.id).map(str::to_owned)
        } else {
            self.stores
                .members
                .get(guild, user.id)
                .and_then(|member| member.nick.clone())
        };
        nick.or_else(|| Some(user.display_name().to_owned()))
            .filter(|name| !name.is_empty())
    }

    fn orbolay_sounds(&self) {
        let sounds: Vec<Value> = self
            .soundboard
            .defaults
            .iter()
            .chain(self.soundboard.guilds.values().flatten())
            .map(|sound| {
                json!({
                    "sound_id": sound.id,
                    "name": sound.name,
                    "volume": sound.volume,
                    "emoji_id": sound.emoji_id,
                    "emoji_name": sound.emoji_name,
                    "guild_id": sound.guild.parse::<Id>().ok().filter(|guild| *guild != 0)
                        .map(|guild| guild.to_string()),
                    "available": sound.available,
                })
            })
            .collect();
        if !sounds.is_empty() {
            BRIDGE.with(|bridge| {
                bridge
                    .borrow()
                    .send(&json!({"cmd": "SOUNDBOARD_UPDATE", "sounds": sounds}));
            });
        }
    }

    /// Somebody in the call started or stopped speaking.
    pub(in crate::ui) fn orbolay_speaking(&self, user: Id, speaking: bool) {
        BRIDGE.with(|bridge| {
            let bridge = bridge.borrow();
            if bridge.open {
                bridge.send(&json!({
                    "cmd": "VOICE_STATE_UPDATE",
                    "state": {"userId": user.to_string(), "speaking": speaking},
                }));
            }
        });
    }

    /// An event of the gateway, after the stores took it.
    pub(in crate::ui) fn orbolay_on_dispatch(&mut self, name: &str, data: &Value) {
        self.orbolay_ensure();
        if !open() {
            return;
        }
        if name == "MESSAGE_CREATE" {
            self.orbolay_chat(data);
        } else if ["VOICE_STATE", "GUILD_MEMBER", "CALL_", "USER_UPDATE", "READY"]
            .iter()
            .any(|kind| name.starts_with(kind))
        {
            self.orbolay_sync();
        }
    }

    /// A message in the chat of the call's voice channel, when the overlay shows it.
    fn orbolay_chat(&self, message: &Value) {
        let Some(call) = self.call.as_ref().filter(|call| call.guild != 0) else {
            return;
        };
        let id = |value: &Value| value.as_str().and_then(|text| text.parse::<Id>().ok());
        if !BRIDGE.with(|bridge| bridge.borrow().chat)
            || id(&message["channel_id"]) != Some(call.channel)
            || self.streamer_mode_enabled()
            || super::passcode_lock::locked()
        {
            return;
        }
        let Some(author) = id(&message["author"]["id"]) else {
            return;
        };
        let person = |user: &Value| {
            json!({
                "id": user["id"],
                "username": user["username"],
                "global_name": user["global_name"],
                "avatar": user["avatar"],
            })
        };
        let guild = self.stores.guild(call.guild);
        let channel = guild.and_then(|guild| {
            guild
                .channels
                .iter()
                .find(|channel| channel.id == call.channel)
        });
        let nick = message["member"]["nick"]
            .as_str()
            .or_else(|| message["author"]["global_name"].as_str())
            .or_else(|| message["author"]["username"].as_str());
        let line = json!({
            "cmd": "VOICE_CHANNEL_MESSAGE",
            "channel_id": message["channel_id"],
            "channel_name": channel.map(|channel| channel.name.as_str()),
            "guild_name": guild.map(|guild| guild.name.as_str()),
            "message": {
                "id": message["id"],
                "type": message["type"],
                "guild_id": call.guild.to_string(),
                "content": message["content"],
                "nick": nick,
                "blocked": self.is_blocked(author) || self.stores.is_ignored(author),
                "author": person(&message["author"]),
                "mentions": message["mentions"].as_array().into_iter().flatten().map(person)
                    .collect::<Vec<_>>(),
            },
        });
        BRIDGE.with(|bridge| bridge.borrow().send(&line));
    }

    /// A message this client shows a desktop notification for.
    pub(in crate::ui) fn orbolay_on_message(
        &self,
        message: &Value,
        author: &User,
        title: &str,
        body: &str,
    ) {
        if !open() || super::passcode_lock::locked() {
            return;
        }
        let line = json!({
            "cmd": "MESSAGE_NOTIFICATION",
            "message": {
                "title": title,
                "body": body,
                "icon": picture(author),
                "guildId": message["guild_id"],
                "channelId": message["channel_id"],
                "messageId": message["id"],
            },
        });
        BRIDGE.with(|bridge| bridge.borrow().send(&line));
    }

    /// The connection opened or closed, or a button of the overlay was pressed.
    pub(in crate::ui) fn orbolay_fetched(
        &mut self,
        key: &str,
        body: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == OPEN_KEY {
            let now = *body == Value::Bool(true);
            BRIDGE.with(|bridge| bridge.borrow_mut().reset(now));
            if now {
                self.orbolay_ensure();
                self.show_toast("Connected to Orbolay", ToastIcon::Bookmark, cx);
            }
            return true;
        }
        if key != COMMAND_KEY {
            return false;
        }
        if !open() {
            return true;
        }
        match body["cmd"].as_str() {
            Some("TOGGLE_MUTE") => self.toggle_self_mute(cx),
            Some("TOGGLE_DEAF") => self.toggle_self_deaf(cx),
            Some("DISCONNECT") if self.call.is_some() => self.leave_voice(cx),
            Some("STOP_STREAM") if self.own_stream().is_some() => self.stream_stop(cx),
            Some("NAVIGATE") if !super::passcode_lock::locked() => {
                let id = |name: &str| {
                    let value = &body[name];
                    value
                        .as_str()
                        .and_then(|text| text.parse::<Id>().ok())
                        .or_else(|| value.as_u64())
                };
                if let (Some(channel), Some(message)) = (id("channel_id"), id("message_id")) {
                    self.jump_to_message_in(id("guild_id"), channel, message, true, None);
                    cx.notify();
                }
            }
            Some("SET_VOICE_CHANNEL_CHAT") => {
                let chat = body["enabled"] == true;
                BRIDGE.with(|bridge| bridge.borrow_mut().chat = chat);
            }
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_read_only_while_the_plugin_is_on() {
        let mut state = State::default();
        assert_eq!(port_in(&state), None);
        state.set_enabled(ID, true);
        assert_eq!(port_in(&state), Some(DEFAULT_PORT));
    }

    #[test]
    fn a_new_connection_starts_from_nothing_and_a_closed_one_takes_no_lines() {
        let (lines, mut out) = tokio::sync::mpsc::unbounded_channel();
        let mut bridge = Bridge {
            link: Some((DEFAULT_PORT, lines)),
            account: Some(1),
            chat: true,
            ..Bridge::default()
        };
        bridge.send(&json!({"cmd": "CHANNEL_LEFT"}));
        assert!(out.try_recv().is_err());
        bridge.reset(true);
        assert!(bridge.account.is_none() && !bridge.chat);
        bridge.send(&json!({"cmd": "CHANNEL_LEFT"}));
        assert_eq!(out.try_recv().unwrap(), "{\"cmd\":\"CHANNEL_LEFT\"}");
    }
}
