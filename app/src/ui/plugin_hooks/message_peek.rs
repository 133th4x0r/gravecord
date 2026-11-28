//! MessagePeek (Equicord `src/equicordplugins/messagePeek`, GPL-3.0-or-later): under each DM in the Direct Messages
//! list, the last message ("You: ...", "Name: ...", "sent a GIF", "2 images"), and its age at the row's right. An
//! activity shows instead when the last message is over an hour old. Not part of the pinned client.
//!
//! The last message is the newest one the app holds for the DM. The original also fetches the last message of the 25
//! newest DMs when it starts; plugin code sends nothing here, so a DM shows its preview once its messages are loaded.

use super::super::{Root, color};
use crate::plugins::State;
use dc_state::{Id, Message, PrivateChannel};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use serde_json::Value;

const ID: &str = "MessagePeek";
const ONE_HOUR_MS: u64 = 60 * 60 * 1000;
const SYSTEM_USER: Id = 643_945_264_868_098_049;

/// `formatRelativeTime`.
pub(super) fn relative(diff_ms: u64) -> String {
    let minutes = diff_ms / 60_000;
    let hours = diff_ms / 3_600_000;
    let days = diff_ms / 86_400_000;
    if days >= 365 {
        format!("{}y", days / 365)
    } else if days >= 30 {
        format!("{}mo", days / 30)
    } else if days > 0 {
        format!("{days}d")
    } else if hours > 0 {
        format!("{hours}h")
    } else {
        format!("{}m", minutes.max(1))
    }
}

/// `pluralize`: "1 image", "2 images".
fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

fn attachment_kind(content_type: Option<&str>) -> &'static str {
    match content_type.unwrap_or("") {
        "image/gif" => "GIF",
        kind if kind.starts_with("image/") => "image",
        kind if kind.starts_with("video/") => "video",
        _ => "file",
    }
}

/// `getMessageContent`: the text, a GIF link, a voice message, the attachments, or the sticker's name.
pub(super) fn content_of(message: &Message) -> Option<String> {
    if !message.content.is_empty() {
        let lower = message.content.to_lowercase();
        let gif = lower.split_whitespace().any(|word| {
            (word.starts_with("http://") || word.starts_with("https://"))
                && (word.ends_with(".gif")
                    || word.contains("tenor.com")
                    || word.contains("giphy.com")
                    || word.contains("klipy.com"))
        });
        if gif {
            return Some("sent a GIF".to_owned());
        }
        return Some(message.content.lines().next().unwrap_or("").to_owned());
    }
    if message.is_voice_message() {
        return Some("voice message".to_owned());
    }
    if !message.attachments.is_empty() {
        let kinds: Vec<&str> = message
            .attachments
            .iter()
            .map(|attachment| attachment_kind(attachment.content_type.as_deref()))
            .collect();
        return Some(if kinds.iter().all(|kind| *kind == kinds[0]) {
            plural(kinds.len(), kinds[0])
        } else {
            plural(kinds.len(), "file")
        });
    }
    message
        .sticker_items
        .first()
        .map(|(_, name, _)| name.clone())
}

fn hide_muted_in(state: &State) -> Option<bool> {
    state
        .is_on(ID)
        .then(|| state.value(ID, "hideMuted") == Value::Bool(true))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// What the plugin puts under a DM's name.
pub(in crate::ui) enum Peek {
    /// The row keeps its own line (the plugin is off, or it shows the activity).
    Keep,
    /// Nothing under the name.
    Empty,
    Line(AnyElement),
}

impl Root {
    fn last_message(&self, channel: Id) -> Option<&Message> {
        self.stores
            .messages
            .get(&channel)
            .and_then(|list| list.last())
    }

    fn peek_muted(&self, channel: Id) -> bool {
        self.stores
            .guild_settings
            .channel_muted(0, channel, chrono::Utc::now())
    }

    /// `getSubText`: the activity (when there is one and no message of the last hour), else the last message.
    pub(in crate::ui) fn message_peek(
        &self,
        channel: &PrivateChannel,
        has_activity: bool,
        text_color: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Peek {
        if crate::plugins::bypassed() {
            return Peek::Keep;
        }
        let Some(hide_muted) = crate::plugins::with(hide_muted_in) else {
            return Peek::Keep;
        };
        if hide_muted && self.peek_muted(channel.id) {
            return if has_activity {
                Peek::Keep
            } else {
                Peek::Empty
            };
        }
        let last = self.last_message(channel.id);
        let recent = last.is_some_and(|message| {
            now_ms().saturating_sub(dc_state::read_state::snowflake_ms(message.id)) <= ONE_HOUR_MS
        });
        if has_activity && !recent {
            return Peek::Keep;
        }
        // `textXs` at 12/16 and 500, the content through `parseInlineReply`: its emoji are Discord's pictures at the
        // global `.emoji` size (1.375em of 12px).
        let base = super::super::hsla(text_color);
        let line = |text: String| {
            vec![dc_markdown::Span {
                text,
                style: Default::default(),
                kind: dc_markdown::Kind::Text,
            }]
        };
        // `isSystemDM`.
        if channel.kind == 1 && channel.recipients.first() == Some(&SYSTEM_USER) {
            return self.peek_line(&line("Official Discord Message".to_owned()), base, cx);
        }
        let Some(message) = last else {
            return if channel.kind == 3 {
                self.peek_line(
                    &line(format!("{} Members", channel.recipients.len() + 1)),
                    base,
                    cx,
                )
            } else {
                Peek::Empty
            };
        };
        let Some(content) = content_of(message) else {
            return Peek::Empty;
        };
        let me = self.stores.current_user.as_ref().map(|user| user.id);
        let author = if me == Some(message.author.id) {
            "You".to_owned()
        } else {
            self.stores
                .friend_nickname(message.author.id)
                .map_or_else(|| message.author.display_name().to_owned(), str::to_owned)
        };
        // The author is text; the content is parsed only when it is the message's own text.
        let parsed = !message.content.is_empty() && content != "sent a GIF";
        if parsed {
            let mut spans = vec![dc_markdown::Span {
                text: format!("{author}: "),
                style: Default::default(),
                kind: dc_markdown::Kind::Text,
            }];
            spans.extend(dc_markdown::inline_reply(&content, false));
            return self.peek_line(&spans, base, cx);
        }
        self.peek_line(&line(format!("{author}: {content}")), base, cx)
    }

    /// The preview line: `textXs` (12/16, 500), cut with an ellipsis.
    fn peek_line(
        &self,
        spans: &[dc_markdown::Span],
        base: gpui::Hsla,
        cx: &mut gpui::Context<Self>,
    ) -> Peek {
        Peek::Line(
            div()
                .min_w(px(0.))
                .max_w_full()
                .overflow_hidden()
                .child(self.emoji_line(spans, (12., 500., 16.5), 16., base, cx))
                .into_any_element(),
        )
    }

    /// The `Timestamp` decorator: the last message's age, hidden under the pointer. `vc-message-peek-timestamp` puts it
    /// at the row's top right (8px in); the `timestamp-favorites` form (a pinned DM, or the favourites experiment)
    /// sits inline among the name's decorators instead. The inline form is also used while the row's right end holds
    /// something else (the call's running time, the blocked or ignored mark), which the absolute one would cover.
    pub(in crate::ui) fn message_peek_time(
        &self,
        channel: Id,
        hovered: bool,
        right_taken: bool,
    ) -> Option<(AnyElement, bool)> {
        if crate::plugins::bypassed() || hovered {
            return None;
        }
        let hide_muted = crate::plugins::with(hide_muted_in)?;
        if hide_muted && self.peek_muted(channel) {
            return None;
        }
        let message = self.last_message(channel)?;
        let age = now_ms().saturating_sub(dc_state::read_state::snowflake_ms(message.id));
        let pinned = self.stores.guild_settings.channel(0, channel).flags & 2048 != 0;
        let favorites = self
            .stores
            .experiments
            .legacy_bucket(FAVORITES_EXPERIMENT)
            .is_some_and(|bucket| bucket > 0);
        let inline = inline_time(pinned, favorites, right_taken);
        let text = div()
            .flex_none()
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(gpui::FontWeight(500.))
            .text_color(color("--text-default"))
            .child(relative(age));
        Some(if inline {
            // `decorator_zln_tS`: 4px after what comes before it.
            (text.ml(px(4.)).into_any_element(), true)
        } else {
            (
                text.absolute().top(px(8.)).right(px(8.)).into_any_element(),
                false,
            )
        })
    }
}

/// The experiment whose bucket puts the timestamp inline (`2026-01-favorites-server`).
const FAVORITES_EXPERIMENT: &str = "2026-01-favorites-server";

/// Whether the age sits among the name's decorators rather than at the row's top right.
pub(in crate::ui) fn inline_time(pinned: bool, favorites: bool, right_taken: bool) -> bool {
    pinned || favorites || right_taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_age_moves_inline_when_the_right_end_is_taken() {
        assert!(!inline_time(false, false, false));
        assert!(inline_time(true, false, false));
        assert!(inline_time(false, true, false));
        assert!(inline_time(false, false, true));
    }

    /// Plain text (a preview, a tooltip, a toast) splits at its unicode emoji, so each is drawn as Discord's picture;
    /// text without one stays plain.
    #[test]
    fn plain_text_splits_at_its_emoji() {
        let spans = crate::ui::emoji_spans("steplethal: \u{1f60e}!").unwrap();
        let parts: Vec<(&str, bool)> = spans
            .iter()
            .map(|span| (span.text.as_str(), span.kind == dc_markdown::Kind::Unicode))
            .collect();
        assert_eq!(
            parts,
            [("steplethal: ", false), ("\u{1f60e}", true), ("!", false)]
        );
        assert!(crate::ui::emoji_spans("You: https://github.com/x").is_none());
        assert_eq!(
            crate::ui::emoji_spans("\u{1f44d}\u{1f3fd}\u{2764}\u{fe0f}")
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn ages_read_as_the_original() {
        assert_eq!(relative(10_000), "1m");
        assert_eq!(relative(5 * 60_000), "5m");
        assert_eq!(relative(3 * 3_600_000), "3h");
        assert_eq!(relative(2 * 86_400_000), "2d");
        assert_eq!(relative(40 * 86_400_000), "1mo");
        assert_eq!(relative(400 * 86_400_000), "1y");
    }

    #[test]
    fn contents_read_as_the_original() {
        let mut message = Message::from_value(&serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "hi there\nsecond",
            "author": {"id": "3", "username": "a"}, "attachments": [], "embeds": [],
            "timestamp": "2026-11-18T00:00:00+00:00"
        }))
        .unwrap();
        assert_eq!(content_of(&message).as_deref(), Some("hi there"));
        message.content = "look https://tenor.com/view/x".to_owned();
        assert_eq!(content_of(&message).as_deref(), Some("sent a GIF"));
        message.content.clear();
        assert_eq!(content_of(&message), None);
        assert_eq!(plural(1, "image"), "1 image");
        assert_eq!(plural(3, "file"), "3 files");
        assert_eq!(attachment_kind(Some("image/gif")), "GIF");
        assert_eq!(attachment_kind(Some("video/mp4")), "video");
    }
}
