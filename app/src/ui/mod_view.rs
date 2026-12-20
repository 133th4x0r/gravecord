//! "Open in Mod View": the moderator sidebar beside the chat (module 956972, `guildSidebar_z_gUBg`, 480 wide).
//!
//! The official client opens `modViewPanel: INFO` in the guild sidebar (module 121127 `Open in Mod View`): the member
//! card (avatar, names, close, the Message / Kick / Ban / Timeout / Copy ID row, DOM `design/dom/menus2/
//! mod-view-self-darker-cozy.json`), then the "Mod View" card with its refresh button and Esc key and a scroller of
//! panel sections: Server Activity (`tp`), Mod Permissions (`tm`), Roles (`ta`) and Account (`te`).
//!
//! Server Activity counts come from the guild search with `author_id` (`/guilds/{id}/messages/search`, the
//! `tabs` request of module 956972 `eZ`, read here as the three GETs the search panel already uses) and the Audit
//! Log count from `/guilds/{id}/audit-logs?limit=50&target_id={user}` (`el`).

use super::{Root, avatar_source, color, icon, permission_spec};
use crate::net::Request;
use dc_state::{Id, permissions};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba,
    StatefulInteractiveElement, Styled, div, img, linear_color_stop, linear_gradient,
    prelude::FluentBuilder, px,
};

/// The key prefix of the panel's fetches: `modview:{guild}:{user}:{what}`.
pub(super) const KEY_PREFIX: &str = "modview:";

/// The panel's state: the member it shows.
pub(super) struct ModView {
    pub guild: Id,
    pub user: Id,
    /// The section scroller (`innerContainer_4sPjw-`) and its thin scrollbar.
    pub scroll: gpui::ScrollHandle,
}

/// Which moderation tabs of the member card take a click.
struct Gates {
    kick: bool,
    ban: bool,
    moderate: bool,
}

/// The permissions the panel lists (`tT`: `tg.dR`, `Q.nfo` and the rest the module adds). The module orders them by
/// the guild permission spec; the titles come from it.
const LISTED: [u64; 15] = [
    permissions::ADMINISTRATOR,
    permissions::KICK_MEMBERS,
    permissions::BAN_MEMBERS,
    permissions::MANAGE_GUILD,
    permissions::MANAGE_CHANNELS,
    permissions::MANAGE_ROLES,
    permissions::MANAGE_MESSAGES,
    permissions::MANAGE_THREADS,
    permissions::MANAGE_GUILD_EXPRESSIONS,
    permissions::CREATE_GUILD_EXPRESSIONS,
    1 << 33, // MANAGE_EVENTS
    1 << 44, // CREATE_EVENTS
    permissions::MODERATE_MEMBERS,
    1 << 17, // MENTION_EVERYONE
    permissions::MANAGE_WEBHOOKS,
];

/// The elevated ones (`tu.Eo(flag, Q.nfo)`): the chips with the shield. Read from the DOM's `elevatedPermission`
/// chips of the capture: Manage Channels, Manage Roles, Manage Server, Kick, Ban, Timeout, Manage Messages, Manage
/// Threads and Posts, Administrator.
const ELEVATED: [u64; 9] = [
    permissions::MANAGE_CHANNELS,
    permissions::MANAGE_ROLES,
    permissions::MANAGE_GUILD,
    permissions::KICK_MEMBERS,
    permissions::BAN_MEMBERS,
    permissions::MODERATE_MEMBERS,
    permissions::MANAGE_MESSAGES,
    permissions::MANAGE_THREADS,
    permissions::ADMINISTRATOR,
];

/// The count `All (n)` shows for an Administrator or the owner: every key of `Permissions` (53 in the capture).
const ALL_COUNT: usize = 53;

/// A member's guild permissions (`cc` over their roles): the owner and Administrators have everything.
fn member_permissions(guild: &dc_state::Guild, user: Id, roles: &[Id]) -> u64 {
    if guild.owner_id == Some(user) {
        return permissions::ALL;
    }
    let mut total = guild.role_permissions.get(&guild.id).copied().unwrap_or(0);
    for role in roles {
        total |= guild.role_permissions.get(role).copied().unwrap_or(0);
    }
    if total & permissions::ADMINISTRATOR != 0 {
        return permissions::ALL;
    }
    total
}

/// The titles of the listed permissions a member holds, in the order of the guild spec.
fn chip_titles(total: u64) -> Vec<(&'static str, bool)> {
    let mut out = Vec::new();
    for section in permission_spec::GUILD {
        for permission in section.permissions {
            if LISTED.contains(&permission.flag) && total & permission.flag != 0 {
                out.push((permission.title, ELEVATED.contains(&permission.flag)));
            }
        }
    }
    out
}

/// `Intl.NumberFormat` for the counts.
fn count_text(value: i64) -> String {
    let digits = value.max(0).to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The dates of the Account section (`toLocaleDateString` with `month: short, day: numeric, year: numeric`).
fn short_date(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|date| date.format("%b %-d, %Y").to_string())
        .unwrap_or_default()
}

/// `hL(t, JOINED_AT)` of module 157347 over module 469881: how long ago, "just now" under a minute (a moment still
/// ahead counts as under a minute too), then minutes, hours, days, months of 30 days and years of 360.
fn signal_age(seconds: i64) -> String {
    if seconds < 60 {
        dc_intl::t!("FsBhl/").to_owned()
    } else if seconds < 3_600 {
        dc_intl::t!("4d1mgT", count = seconds / 60)
    } else if seconds < 86_400 {
        dc_intl::t!("2wkczD", count = seconds / 3_600)
    } else if seconds < 2_592_000 {
        dc_intl::t!("ocdS+f", count = seconds / 86_400)
    } else if seconds < 31_104_000 {
        dc_intl::t!("az14+h", count = seconds / 2_592_000)
    } else {
        dc_intl::t!("5Gk1ns", count = seconds / 31_104_000)
    }
}

/// The countdown of module 576470 with `showUnits` and `stopAtOneSec` (`Tf` of module 5377): days (left out at none),
/// hours, minutes and seconds, two digits each with its unit; one second once less than 1.2 seconds are left.
fn timeout_left(now_ms: i64, deadline_ms: i64) -> String {
    let mut parts = [0i64, 0, 0, 1];
    if now_ms + 1_200 <= deadline_ms {
        let mut left = deadline_ms - now_ms;
        for (part, unit) in parts.iter_mut().zip([86_400_000, 3_600_000, 60_000, 1_000]) {
            *part = left / unit;
            left -= *part * unit;
        }
    }
    let units = [
        dc_intl::t!("QJyuxY"),
        dc_intl::t!("1LyF1h"),
        dc_intl::t!("n7dksO"),
        dc_intl::t!("6m/6nM"),
    ];
    let skip = usize::from(parts[0] == 0);
    parts[skip..]
        .iter()
        .zip(&units[skip..])
        .map(|(value, unit)| format!("{value:02}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The panel's tones, sampled from the capture (the user's profile theme tints the official panel).
const FRAME_TOP: (u8, u8, u8) = (37, 40, 98);
const FRAME_BOTTOM: (u8, u8, u8) = (82, 84, 100);
const CARD: (u8, u8, u8) = (21, 25, 45);
const ACTIONS: (u8, u8, u8) = (30, 33, 52);
const HEADER: (u8, u8, u8) = (15, 20, 34);
const ITEM: (u8, u8, u8) = (13, 17, 30);
/// The scroller behind the section cards, and the 1px line between the rows of a card.
const SCROLLER: (u8, u8, u8) = (26, 31, 50);
const LINE: (u8, u8, u8) = (19, 21, 35);

fn tone((r, g, b): (u8, u8, u8)) -> Rgba {
    gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
}

/// The status of the member card's 48px avatar (`memberAvatar_ebzPvR`, the 57px mask): a 12px dot at its corner in a
/// 16px hole of the card's colour; the dnd bar, the offline hole and the idle bite are cut in the same colour.
fn card_status_dot(status: &str) -> impl IntoElement {
    let tint = match status {
        "dnd" => "--red-new-46",
        "idle" => "--yellow-new-30",
        "invisible" | "offline" => "--neutral-34",
        _ => "--green-new-38",
    };
    let cut = tone(CARD);
    div()
        .absolute()
        .right(px(-2.))
        .bottom(px(-2.))
        .size(px(16.))
        .rounded_full()
        .bg(cut)
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .size(px(12.))
                .rounded_full()
                .bg(color(tint))
                .flex()
                .items_center()
                .justify_center()
                .when(status == "dnd", |dot| {
                    dot.child(div().w(px(7.2)).h(px(2.4)).rounded(px(1.2)).bg(cut))
                })
                .when(matches!(status, "offline" | "invisible"), |dot| {
                    dot.child(div().size(px(6.)).rounded_full().bg(cut))
                })
                .when(status == "idle", |dot| {
                    dot.child(
                        div()
                            .absolute()
                            .left(px(-1.5))
                            .top(px(-1.5))
                            .size(px(9.))
                            .rounded_full()
                            .bg(cut),
                    )
                }),
        )
}

/// The words and icon of a join source (`v` of module 589935 over `getEnhancedMember`, mapped by module 11541 `h`):
/// `None` when the source is unknown (no type, or type 0).
fn join_label(entry: &serde_json::Value) -> Option<(String, Option<&'static str>)> {
    let kind = entry["join_source_type"].as_u64()?;
    let code = entry["source_invite_code"].as_str();
    let label = match kind {
        1 => dc_intl::t("HumZAi").to_owned(),
        // An integration of a known type has its own label (`v8`); its icon is the platform's picture.
        2 => {
            return Some(match entry["integration_type"].as_str() {
                Some("twitch") => (dc_intl::t("AVGAkw").to_owned(), None),
                Some("youtube") => (dc_intl::t("PHSAsn").to_owned(), None),
                Some(_) => (dc_intl::t("gmCUFw").to_owned(), None),
                None => (
                    dc_intl::t("gmCUFw").to_owned(),
                    super::server_members::join_type_icon(kind),
                ),
            });
        }
        3 => dc_intl::t("Ql/e9Y").to_owned(),
        4 => dc_intl::t("Op8B3O").to_owned(),
        5 | 6 => code.unwrap_or_default().to_owned(),
        7 => match code {
            Some(code) => dc_intl::format("VHLp+u", &[("code", code.into())]),
            None => dc_intl::t("vdu7oS").to_owned(),
        },
        8 => dc_intl::t("9/ZreX").to_owned(),
        _ => return None,
    };
    Some((label, super::server_members::join_type_icon(kind)))
}

/// The permissions that give access to Mod View (module 402655 `M`): any one of them is enough.
pub(super) const ACCESS: u64 = permissions::ADMINISTRATOR
    | permissions::MANAGE_GUILD
    | permissions::BAN_MEMBERS
    | permissions::KICK_MEMBERS
    | permissions::MODERATE_MEMBERS
    | permissions::MANAGE_ROLES
    | permissions::MANAGE_NICKNAMES;

/// Module 985925 `q`: `hasAny(computePermissions(me, guild), M)`.
pub(super) fn has_access(guild_permissions: u64) -> bool {
    guild_permissions & ACCESS != 0
}

impl Root {
    /// Whether the account may open Mod View in the server: the gate of "Open in Mod View" (module 121127 `P`).
    pub(super) fn can_open_mod_view(&self, guild: Id) -> bool {
        let (Some(me), Some(guild)) = (self.stores.me(), self.stores.guild(guild)) else {
            return false;
        };
        // Not in the pinned client: ShowHiddenThings' showModView (`plugin_hooks/show_hidden_things.rs`).
        if super::plugin_hooks::show_hidden_mod_view() {
            return true;
        }
        has_access(permissions::guild_permissions(guild, me))
    }

    /// `Open in Mod View`: the panel replaces the member list and starts its fetches.
    pub(super) fn open_mod_view(&mut self, guild: Id, user: Id, cx: &mut Context<Self>) {
        self.mod_view = Some(ModView {
            guild,
            user,
            scroll: gpui::ScrollHandle::new(),
        });
        self.request_mod_view(guild, user);
        cx.notify();
    }

    /// The panel's Esc key (module 956972 `t5`: a global keybind while it is open): Mod View closes.
    pub(super) fn mod_view_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mod_view.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    /// What the action tabs may do to the person (`nO`): kick (module 351001 `L7`) and ban (`EZ`, never a bot) need
    /// the permission and roles above theirs (`canManageUser`, which also refuses the owner and ourselves); timeout
    /// (module 838111 `b`) needs Timeout Members over someone who is not an Administrator.
    fn mod_view_gates(&self, guild: Id, user: Id, bot: bool) -> Gates {
        let me = self
            .stores
            .current_user
            .as_ref()
            .is_some_and(|current| current.id == user);
        let manage = |bit: u64| {
            !me && self.my_permission(guild, None, bit) && self.outranks(guild, user)
        };
        Gates {
            kick: manage(permissions::KICK_MEMBERS),
            ban: !bot && manage(permissions::BAN_MEMBERS),
            moderate: manage(permissions::MODERATE_MEMBERS) && !self.member_is_admin(guild, user),
        }
    }

    /// Capture only: `modview open` opens the panel on the first other member of the open server (a member entry is
    /// made for the first other known person when the server has none); `modview seed` answers its fetches with demo
    /// bodies, after the real answers came.
    #[cfg(feature = "capture")]
    pub(crate) fn script_mod_view(
        &mut self,
        words: &[&str],
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> String {
        let Some(guild) = self.guild else {
            return "modview: open a server first".to_owned();
        };
        match words {
            ["open"] => {
                let me = self.stores.current_user.as_ref().map(|me| me.id);
                let member = self
                    .stores
                    .members
                    .of(guild)
                    .iter()
                    .map(|member| member.user.id)
                    .find(|id| Some(*id) != me);
                let user = match member {
                    Some(user) => user,
                    None => {
                        let Some(user) = self
                            .stores
                            .users
                            .keys()
                            .copied()
                            .filter(|id| Some(*id) != me)
                            .min()
                        else {
                            return "modview: no other person known".to_owned();
                        };
                        let name = self
                            .stores
                            .users
                            .get(&user)
                            .map(|known| known.username.clone())
                            .unwrap_or_default();
                        self.stores.dispatch(
                            "GUILD_MEMBERS_CHUNK",
                            &serde_json::json!({
                                "guild_id": guild.to_string(),
                                "members": [{
                                    "user": {"id": user.to_string(), "username": name},
                                    "roles": [],
                                    "joined_at": "2025-03-14T12:00:00+00:00"
                                }]
                            }),
                        );
                        user
                    }
                };
                self.open_mod_view(guild, user, cx);
                format!("modview: opened for {user} in {guild}")
            }
            ["seed"] => {
                let Some(open) = self.mod_view.as_ref() else {
                    return "modview: not open".to_owned();
                };
                let prefix = format!("{KEY_PREFIX}{}:{}:", open.guild, open.user);
                for (what, total) in [("messages", 1234), ("links", 56), ("media", 7)] {
                    self.fetched.insert(
                        format!("{prefix}{what}"),
                        serde_json::json!({"total_results": total, "messages": []}),
                    );
                }
                self.fetched.insert(
                    format!("{prefix}audit"),
                    serde_json::json!({"audit_log_entries": [
                        {"id": "1300000000000000000", "action_type": 24, "target_id": open.user.to_string(),
                         "user_id": "1", "changes": [{"key": "communication_disabled_until",
                         "new_value": "2030-01-01T00:00:00+00:00"}], "reason": "spam"}
                    ]}),
                );
                // Joined through an invite of the account's.
                let me = self.stores.current_user.as_ref().map(|me| me.id.to_string());
                self.fetched.insert(
                    format!("{prefix}supplemental"),
                    serde_json::json!({"ok": true, "status": 200, "body": [{
                        "user_id": open.user.to_string(),
                        "source_invite_code": "gravecord",
                        "join_source_type": 5,
                        "inviter_id": me
                    }]}),
                );
                cx.notify();
                "modview: seeded".to_owned()
            }
            _ => "modview: usage `modview open|seed`".to_owned(),
        }
    }

    /// The refresh button's work (`m`): the member, the search counts and the audit log again.
    fn request_mod_view(&mut self, guild: Id, user: Id) {
        let base =
            format!("/guilds/{guild}/messages/search?author_id={user}&limit=1&include_nsfw=true");
        let routes = [
            ("messages", base.clone()),
            ("links", format!("{base}&has=link")),
            ("media", format!("{base}&has=image&has=video&has=sound")),
            (
                "audit",
                format!("/guilds/{guild}/audit-logs?limit=50&target_id={user}"),
            ),
        ];
        for (what, route) in routes {
            let _ = self.requests.send(Request::Fetch {
                key: format!("{KEY_PREFIX}{guild}:{user}:{what}"),
                route,
            });
        }
        // Module 11541 `vk`: the member's join source, inviter and integration.
        let _ = self.requests.send(Request::Rest {
            key: Some(format!("{KEY_PREFIX}{guild}:{user}:supplemental")),
            method: reqwest::Method::POST,
            route: format!("/guilds/{guild}/members/supplemental"),
            body: Some(serde_json::json!({"user_ids": [user.to_string()]})),
        });
    }

    /// The member's entry of the supplemental answer (`getEnhancedMember`).
    fn mod_view_supplemental(&self, guild: Id, user: Id) -> Option<&serde_json::Value> {
        let user = user.to_string();
        self.fetched
            .get(&format!("{KEY_PREFIX}{guild}:{user}:supplemental"))?["body"]
            .as_array()?
            .iter()
            .find(|entry| entry["user_id"].as_str() == Some(user.as_str()))
    }

    /// The answer of one fetch: kept for the panel.
    pub(super) fn mod_view_fetched(
        &mut self,
        key: &str,
        body: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        self.fetched.insert(key.to_owned(), body);
        // `W` of module 589935: the inviter's member is asked for by id (`requestMembersById`).
        if let Some((guild, user)) = key
            .strip_prefix(KEY_PREFIX)
            .and_then(|rest| rest.strip_suffix(":supplemental"))
            .and_then(|rest| rest.split_once(':'))
            .and_then(|(guild, user)| guild.parse::<Id>().ok().zip(user.parse::<Id>().ok()))
            && let Some(inviter) = self
                .mod_view_supplemental(guild, user)
                .and_then(|entry| entry["inviter_id"].as_str()?.parse::<Id>().ok())
            && self
                .requested
                .insert(format!("{KEY_PREFIX}inviter:{guild}:{inviter}"))
        {
            let _ = self.requests.send(Request::GuildMembers {
                guilds: vec![guild],
                query: String::new(),
                limit: 0,
                user_ids: vec![inviter],
            });
        }
        cx.notify();
    }

    /// The Join Method row's value (module 589935 `W` with `showJoinMethodContextAsFooter`): "Unknown" until the
    /// supplemental answer names a source, then the source's pill (`inviteContainer_wTuOih`: 12px icon and label)
    /// with who invited the member under it (`inviterFooter_wTuOih`: "Invited by", or "Added by Bot" for a bot
    /// invite, then their 16px avatar and name); the inviter opens Mod View on them. Streamer Mode's Hide Invite Links
    /// shows "Hidden" for an invite, a vanity URL and a code of manual verification.
    fn mod_view_join_method(&self, guild: Id, user: Id, cx: &mut Context<Self>) -> AnyElement {
        let muted = |key: &'static str| {
            div()
                .text_size(px(14.))
                .line_height(px(18.))
                .font_weight(FontWeight(500.))
                .text_color(color("--text-muted"))
                .child(dc_intl::t(key).to_owned())
                .into_any_element()
        };
        let Some(entry) = self.mod_view_supplemental(guild, user) else {
            return muted("yobFdm");
        };
        let kind = entry["join_source_type"].as_u64();
        let coded = entry["source_invite_code"].is_string();
        if (matches!(kind, Some(5 | 6)) || kind == Some(7) && coded)
            && self.streamer_hides_invites()
        {
            return muted("4upToT");
        }
        let Some((label, glyph)) = join_label(entry) else {
            return muted("yobFdm");
        };
        let pill = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(4.))
            .rounded(px(4.))
            .bg(color("--background-mod-subtle"))
            .cursor_pointer()
            .children(glyph.map(|name| {
                // `robot_wTuOih`: the bot's icon is in the link colour.
                icon(
                    name,
                    12.,
                    if kind == Some(1) {
                        "--text-link"
                    } else {
                        "--text-default"
                    },
                )
            }))
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .font_weight(FontWeight(500.))
                    .text_color(color("--text-default"))
                    .child(label),
            );
        let inviter = entry["inviter_id"]
            .as_str()
            .and_then(|id| id.parse::<Id>().ok())
            .and_then(|id| self.stores.users.get(&id).cloned());
        let footer = inviter.map(|inviter| {
            let inviter_id = inviter.id;
            let name = self.guild_display_name_in(Some(guild), &inviter);
            let tint = self
                .stores
                .guild(guild)
                .zip(self.stores.members.get(guild, inviter_id))
                .and_then(|(known, member)| known.role_color(&member.roles))
                .map_or_else(|| color("--text-default"), gpui::rgb);
            let picture = self.images.get(&avatar_source(&inviter).0).cloned();
            let small = |text: String| {
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(FontWeight(500.))
                    .child(text)
            };
            div()
                .mt(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(color("--text-default"))
                .child(small(
                    dc_intl::t(if kind == Some(1) { "2ByN2n" } else { "azhY2u" }).to_owned(),
                ))
                .child(
                    div()
                        .id("mod-view-inviter")
                        .debug_selector(|| "mod-view-inviter".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .rounded_full()
                                .children(picture.map(|image| img(image).size(px(16.)).rounded_full())),
                        )
                        .child(small(name).text_color(tint))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_mod_view(guild, inviter_id, cx);
                        })),
                )
        });
        // `footerAlignment_wTuOih`: the pill and the footer line up on the right.
        div()
            .flex()
            .flex_col()
            .items_end()
            .child(pill)
            .children(footer)
            .into_any_element()
    }

    /// The count of one activity row: `-1` while it loads, as the module keeps it.
    fn mod_view_count(&self, open: &ModView, what: &str) -> i64 {
        let key = format!("{KEY_PREFIX}{}:{}:{what}", open.guild, open.user);
        let Some(body) = self.fetched.get(&key) else {
            return -1;
        };
        if body["fetch_failed"] == true {
            return 0;
        }
        if what == "audit" {
            return body["audit_log_entries"]
                .as_array()
                .map_or(0, |entries| entries.len() as i64);
        }
        body["total_results"].as_i64().unwrap_or(0)
    }

    /// One `modInfoItem` row: a 16px icon, the name and the value or a chevron.
    fn mod_view_item(
        &self,
        icon_view: AnyElement,
        name: &str,
        value: AnyElement,
        weight: f32,
        chevron: bool,
        edge: u8,
    ) -> AnyElement {
        // `edge` bit 1: first row of its group, bit 2: last. The group's 8px corners are drawn by its end rows, because
        // an overflow clip here is a plain rectangle.
        let (first, last) = (edge & 1 != 0, edge & 2 != 0);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(12.))
            .bg(tone(ITEM))
            .when(first, |row| row.rounded_t(px(8.)))
            .when(last, |row| row.rounded_b(px(8.)))
            .when(!last, |row| row.mb(px(1.)))
            .child(icon_view)
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .font_weight(FontWeight(weight))
                    .text_color(color("--text-default"))
                    .child(name.to_owned()),
            )
            .child(value)
            .when(chevron, |row| {
                row.child(icon("menu_caret_right", 16., "--interactive-icon-default"))
            })
            .into_any_element()
    }

    /// A section's 20px label above its rounded group (`panelSection`, 8px between).
    fn mod_view_section(label: &str, body: AnyElement) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .child(
                // `label_VhFsFg`, `body-md/medium`: 16px in a 20px line (117.75px for "Mod Permissions").
                div()
                    .h(px(20.))
                    .text_size(px(16.))
                    .line_height(px(20.))
                    .font_weight(FontWeight(500.))
                    .text_color(color("--text-strong"))
                    .child(label.to_owned()),
            )
            .child(
                // `modInfoItemContainer_M3Y1qv`: 8px radius, the rows 1px apart.
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(tone(LINE))
                    .child(body),
            )
            .into_any_element()
    }

    /// The panel itself, beside the chat in place of the member list.
    pub(super) fn mod_view_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.mod_view.as_ref()?;
        let (guild_id, user_id) = (open.guild, open.user);
        let guild = self.stores.guild(guild_id)?;
        let user = self
            .stores
            .users
            .get(&user_id)
            .cloned()
            .or_else(|| {
                self.stores
                    .current_user
                    .clone()
                    .filter(|current| current.id == user_id)
            })
            .unwrap_or_default();
        let member = self.stores.members.get(guild_id, user_id);
        let roles: Vec<Id> = member
            .map(|member| member.roles.clone())
            .unwrap_or_default();
        let total = member_permissions(guild, user_id, &roles);
        let chips = chip_titles(total);
        let all = if total == permissions::ALL {
            ALL_COUNT
        } else {
            total.count_ones() as usize
        };
        let avatar = self.images.get(&avatar_source(&user).0).cloned();
        let presence = if self
            .stores
            .current_user
            .as_ref()
            .is_some_and(|me| me.id == user_id)
        {
            self.stores.status.clone()
        } else {
            self.stores
                .known_status(user_id)
                .cloned()
                .unwrap_or_else(|| "offline".to_owned())
        };
        // `modInfoItemIcon_M3Y1qv`: 16px; the Server Join Date row shows the server's icon (`guildIcon_4sPjw-`,
        // `iconSizeSmol`: 16px, its acronym at 8px when it has no picture).
        let glyph =
            |name: &'static str| icon(name, 16., "--interactive-icon-default").into_any_element();
        let guild_glyph = match self.images.get(&format!("guild:{guild_id}")).cloned() {
            Some(picture) => img(picture).size(px(16.)).rounded_full().into_any_element(),
            None => div()
                .size(px(16.))
                .flex_none()
                .rounded_full()
                .bg(tone(ITEM))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(8.))
                .line_height(px(10.))
                .font_weight(FontWeight(500.))
                .text_color(color("--text-strong"))
                .child(guild.acronym())
                .into_any_element(),
        };

        // The member card: names on the left, the close button on the right.
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(72.))
            .px(px(8.))
            .pt(px(12.))
            .pb(px(12.))
            .bg(tone(CARD))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        // `memberAvatar_ebzPvR`: 48px, the status in a 12px dot at its corner (the 57px mask).
                        div()
                            .relative()
                            .size(px(48.))
                            .flex_none()
                            .children(avatar.map(|image| img(image).size(px(48.)).rounded_full()))
                            .child(card_status_dot(&presence)),
                    )
                    .child(
                        // `memberNameAndTagContainer_ebzPvR`: its top is the avatar's (names at y 52 and 76).
                        div()
                            .self_start()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(24.))
                                    .text_size(px(20.))
                                    .line_height(px(24.))
                                    .font_weight(FontWeight(500.))
                                    .text_color(color("--text-strong"))
                                    .child(user.display_name().to_owned()),
                            )
                            .child(
                                div()
                                    .h(px(20.))
                                    .text_size(px(16.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight(500.))
                                    .text_color(color("--text-strong"))
                                    .child(user.username.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .id("mod-view-close")
                    .debug_selector(|| "mod-view-close".into())
                    .p(px(4.))
                    .cursor_pointer()
                    .child(icon("mod_close", 24., "--text-strong"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mod_view = None;
                        cx.notify();
                    })),
            );

        // Message, Kick, Ban, Timeout, Copy ID (`nO`): tabs with 1px between (`bottomRowAction`). Kick and Timeout
        // show only for a member of the server; a tab without its permission over the person is dimmed
        // (`bottomRowActionDisabled`) and takes no click. Kick, Ban and Timeout open the confirmations the member's
        // context menu opens.
        let me = self
            .stores
            .current_user
            .as_ref()
            .is_some_and(|current| current.id == user_id);
        let gates = self.mod_view_gates(guild_id, user_id, user.bot);
        let timed_out_now = self.is_in_timeout(guild_id, user_id);
        let tab = |id: &'static str, glyph: &'static str, enabled: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .flex_1()
                .h(px(48.))
                .flex()
                .items_center()
                .justify_center()
                // The disabled ones sit on the grey wash of `innerBottomRowAction` with a half-faded icon; Copy ID is
                // plain on the card's colour with the white icon (menus2/mod-view-self: 112/115/127 and 246).
                .bg(tone(if enabled { CARD } else { ACTIONS }))
                .when(enabled, |tab| {
                    tab.cursor_pointer()
                        .hover(|style| style.bg(color("--interactive-background-selected")))
                })
                .child(div().when(!enabled, |glyph| glyph.opacity(0.6)).child(icon(
                    glyph,
                    24.,
                    if enabled {
                        "--text-strong"
                    } else {
                        "--interactive-icon-default"
                    },
                )))
        };
        let actions = div()
            .flex()
            .gap(px(1.))
            .mt(px(1.))
            .child(
                tab("mod-view-message", "mod_tab_message", !me).when(!me, |tab| {
                    tab.on_click(cx.listener(move |this, _, _, cx| {
                        this.mod_view = None;
                        this.open_dm_with(user_id, cx);
                    }))
                }),
            )
            .when(member.is_some(), |row| {
                row.child(
                    tab("mod-view-kick", "mod_tab_kick", gates.kick).when(gates.kick, |tab| {
                        tab.on_click(cx.listener(move |this, _, window, cx| {
                            this.open_member_action(
                                super::member_actions::Kind::Kick,
                                guild_id,
                                user_id,
                                window,
                                cx,
                            );
                        }))
                    }),
                )
            })
            .child(
                tab("mod-view-ban", "mod_tab_ban", gates.ban).when(gates.ban, |tab| {
                    tab.on_click(cx.listener(move |this, _, window, cx| {
                        this.open_member_action(
                            super::member_actions::Kind::Ban,
                            guild_id,
                            user_id,
                            window,
                            cx,
                        );
                    }))
                }),
            )
            .when(member.is_some(), |row| {
                row.child(
                    tab("mod-view-timeout", "mod_tab_timeout", gates.moderate).when(
                        gates.moderate,
                        |tab| {
                            tab.on_click(cx.listener(move |this, _, window, cx| {
                                if timed_out_now {
                                    this.open_remove_timeout(guild_id, user_id, window, cx);
                                } else {
                                    this.open_member_action(
                                        super::member_actions::Kind::Timeout,
                                        guild_id,
                                        user_id,
                                        window,
                                        cx,
                                    );
                                }
                            }))
                        },
                    ),
                )
            })
            .child(
                tab("mod-view-copy-id", "mod_tab_copy_id", true).on_click(cx.listener(
                    move |_, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(user_id.to_string()));
                    },
                )),
            );
        let card = div()
            .flex()
            .flex_col()
            .flex_none()
            .rounded(px(8.))
            .overflow_hidden()
            .child(top)
            .child(actions);

        // Server Activity.
        let number = |value: i64| {
            if value < 0 {
                div().into_any_element()
            } else {
                div()
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .font_weight(FontWeight(600.))
                    .text_color(color("--interactive-text-default"))
                    .child(count_text(value))
                    .into_any_element()
            }
        };
        let audit = self.mod_view_count(open, "audit");
        let activity = Self::mod_view_section(
            "Server Activity",
            div()
                .flex()
                .flex_col()
                .child(self.mod_view_item(
                    glyph("mod_info_messages"),
                    "Messages",
                    number(self.mod_view_count(open, "messages")),
                    600.,
                    false,
                    1,
                ))
                .child(self.mod_view_item(
                    glyph("mod_info_links"),
                    "Links",
                    number(self.mod_view_count(open, "links")),
                    600.,
                    false,
                    0,
                ))
                .child(self.mod_view_item(
                    glyph("mod_info_media"),
                    "Media",
                    number(self.mod_view_count(open, "media")),
                    600.,
                    false,
                    0,
                ))
                .child(self.mod_view_item(
                    glyph("role_shield"),
                    "Audit Log",
                    number(audit),
                    600.,
                    audit > 0,
                    2,
                ))
                .into_any_element(),
        );

        // Mod Permissions: the title row with `All (n)`, then the chips in a group.
        let chip_list = if chips.is_empty() {
            div()
                .text_size(px(14.))
                .text_color(color("--text-feedback-positive"))
                .child("No Mod Permissions")
                .into_any_element()
        } else {
            let mut wrap = div().flex().flex_wrap().gap(px(8.)).w_full();
            for (title, elevated) in chips {
                wrap = wrap.child(
                    div()
                        .h(px(24.))
                        .px(px(4.))
                        .gap(px(4.))
                        .flex()
                        .items_center()
                        .rounded(px(4.))
                        // `elevatedPermission_whSvVg`: 0.2 of the grey with the shield, 0.12 without.
                        .bg(gpui::rgba(if elevated { 0x97979f33 } else { 0x97979f1f }))
                        .when(elevated, |chip| {
                            chip.child(icon("mod_chip_shield", 16., "--text-brand"))
                        })
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .font_weight(FontWeight(500.))
                                .text_color(color("--interactive-text-default"))
                                .child(title),
                        ),
                );
            }
            wrap.into_any_element()
        };
        let permissions_section = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(20.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(20.))
                            .font_weight(FontWeight(500.))
                            .text_color(color("--text-strong"))
                            .child("Mod Permissions"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            // `viewAllPermissions_whSvVg`: `body-sm/medium`, 14px.
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(FontWeight(500.))
                            .text_color(color("--interactive-text-default"))
                            .child(format!("All ({all})"))
                            .child(icon("menu_caret_right", 16., "--interactive-icon-default")),
                    ),
            )
            .child(
                div()
                    .rounded(px(8.))
                    .bg(tone(ITEM))
                    .p(px(12.))
                    .child(chip_list),
            );

        // Roles: the highest role's chip first, the rest after it (`ta`).
        // 26px tall: the golden card is 50px with 12px padding.
        let mut role_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .min_h(px(26.))
            .gap(px(4.));
        let mut held: Vec<Id> = roles
            .iter()
            .copied()
            .filter(|id| *id != guild_id && guild.roles.contains_key(id))
            .collect();
        held.sort_by_key(|id| {
            std::cmp::Reverse(guild.role_info.get(id).map_or(0, |info| info.position))
        });
        for (index, id) in held.iter().enumerate() {
            let info = guild.role_info.get(id).copied().unwrap_or_default();
            let tint = if info.color == 0 {
                color("--primary-300")
            } else {
                gpui::rgb(info.color)
            };
            role_row = role_row.child(
                div()
                    .h(px(22.))
                    .px(px(4.))
                    .gap(px(4.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(gpui::rgba(
                        (info.color << 8) | if index == 0 { 0x99 } else { 0x33 },
                    ))
                    .bg(gpui::rgba((info.color << 8) | 0x27))
                    .child(div().size(px(12.)).rounded_full().bg(tint))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .font_weight(FontWeight(500.))
                            .text_color(color("--text-default"))
                            .child(guild.roles.get(id).cloned().unwrap_or_default()),
                    ),
            );
        }
        if self.my_permission(guild_id, None, permissions::MANAGE_ROLES) {
            role_row = role_row.child(div().id("mod-view-add-role").cursor_pointer().child(icon(
                "mod_add_role",
                20.,
                "--interactive-icon-default",
            )));
        }
        let roles_section = Self::mod_view_section(
            "Roles",
            div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(tone(ITEM))
                .child(role_row)
                .into_any_element(),
        );

        // Account (`te`): verification, Discord and server join dates, the join method.
        let mark = div()
            .child(icon("checkmark_large", 16., "--status-positive"))
            .into_any_element();
        let text = |value: String| {
            div()
                .text_size(px(14.))
                .line_height(px(18.))
                .font_weight(FontWeight(500.))
                .text_color(color("--text-default"))
                .child(value)
                .into_any_element()
        };
        let created = (user_id >> 22) as i64 + 1_420_070_400_000;
        let joined = member
            .and_then(|member| member.joined_at.as_deref())
            .and_then(|joined| chrono::DateTime::parse_from_rfc3339(joined).ok())
            .map(|time| time.timestamp_millis())
            .map(short_date)
            .unwrap_or_default();
        let account = Self::mod_view_section(
            "Account",
            div()
                .flex()
                .flex_col()
                .child(self.mod_view_item(
                    glyph("mod_info_verified"),
                    "Passed Verification Level",
                    mark,
                    500.,
                    false,
                    1,
                ))
                .child(self.mod_view_item(
                    glyph("sb_discord"),
                    "Discord Join Date",
                    text(short_date(created)),
                    500.,
                    false,
                    0,
                ))
                .child(self.mod_view_item(
                    guild_glyph,
                    "Server Join Date",
                    text(joined),
                    500.,
                    false,
                    0,
                ))
                .child(self.mod_view_item(
                    glyph("mod_info_join_method"),
                    "Join Method",
                    self.mod_view_join_method(guild_id, user_id, cx),
                    500.,
                    false,
                    2,
                ))
                .into_any_element(),
        );

        // Signals (`tM` of module 956972): Unusual DM Activity (`unusualDMActivityUntil`, how long ago) and Timed Out
        // (the timeout's countdown), shown when either applies.
        let now = chrono::Utc::now().timestamp_millis();
        let at = |value: Option<&str>| {
            value
                .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|time| time.timestamp_millis())
        };
        let unusual = at(member.and_then(|member| member.unusual_dm_activity_until.as_deref()));
        let timed_out = at(member.and_then(|member| member.timeout_until.as_deref()))
            .filter(|until| *until > now);
        let strong_text = |value: String| {
            div()
                .text_size(px(14.))
                .line_height(px(18.))
                .font_weight(FontWeight(600.))
                .text_color(color("--text-default"))
                .child(value)
                .into_any_element()
        };
        let signals = (unusual.is_some() || timed_out.is_some()).then(|| {
            let mut rows = Vec::new();
            if let Some(since) = unusual {
                rows.push((
                    "mod_info_chat_warning",
                    dc_intl::t!("ZRnON3"),
                    signal_age((now - since).div_euclid(1_000)),
                ));
            }
            if let Some(until) = timed_out {
                rows.push((
                    "mod_info_clock_warning",
                    dc_intl::t!("TJ8/tE"),
                    timeout_left(now, until),
                ));
            }
            let count = rows.len();
            let list = rows.into_iter().enumerate().fold(
                div().flex().flex_col(),
                |list, (index, (glyph_name, name, value))| {
                    let edge = u8::from(index == 0) | (u8::from(index + 1 == count) << 1);
                    list.child(self.mod_view_item(
                        glyph(glyph_name),
                        name,
                        strong_text(value),
                        600.,
                        false,
                        edge,
                    ))
                },
            );
            Self::mod_view_section(dc_intl::t!("7V3759"), list.into_any_element())
        });

        // The "Mod View" card: its 48px header with the refresh button and the Esc key, then the scroller.
        let refresh = move |this: &mut Self, cx: &mut Context<Self>| {
            this.request_mod_view(guild_id, user_id);
            cx.notify();
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(48.))
            .px(px(16.))
            .bg(tone(HEADER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(
                        "mod_header_mod_view",
                        16.,
                        "--interactive-icon-default",
                    ))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--text-strong"))
                            .child("Mod View"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("mod-view-refresh")
                            .debug_selector(|| "mod-view-refresh".into())
                            .cursor_pointer()
                            .child(icon("mod_refresh", 16., "--interactive-icon-default"))
                            .on_click(cx.listener(move |this, _, _, cx| refresh(this, cx))),
                    )
                    .child(
                        div()
                            .id("mod-view-esc")
                            .px(px(7.))
                            .h(px(23.))
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .bg(gpui::rgba(0x97979f33))
                            .text_size(px(12.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--text-strong"))
                            .cursor_pointer()
                            .child("ESC")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mod_view = None;
                                cx.notify();
                            })),
                    ),
            );
        let scroll = open.scroll.clone();
        let body = div()
            .id("mod-view-scroll")
            .track_scroll(&scroll)
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(20.))
            // `innerContainer_4sPjw-`: 16px left, 16px right plus the 8px scrollbar gutter, 12px above.
            .pl(px(16.))
            .pr(px(24.))
            .pt(px(12.))
            .pb(px(12.))
            .bg(tone(SCROLLER))
            .children(signals)
            .child(activity)
            .child(permissions_section)
            .child(roles_section)
            .child(account);
        let sections = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .rounded(px(8.))
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .child(body)
                    .child(super::menu::menu_scrollbar(scroll.clone())),
            );

        Some(
            div()
                .flex_none()
                .w(px(480.))
                .h_full()
                .pl(px(8.))
                .child(
                    div()
                        .size_full()
                        .rounded_tl(px(8.))
                        .p(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(tone(FRAME_TOP), 0.),
                            linear_color_stop(tone(FRAME_BOTTOM), 1.),
                        ))
                        .child(card)
                        .child(sections),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_view_needs_one_moderation_permission() {
        assert!(!has_access(0));
        assert!(!has_access(
            permissions::SEND_MESSAGES | permissions::VIEW_CHANNEL | permissions::MANAGE_CHANNELS
        ));
        for bit in [
            permissions::ADMINISTRATOR,
            permissions::MANAGE_GUILD,
            permissions::BAN_MEMBERS,
            permissions::KICK_MEMBERS,
            permissions::MODERATE_MEMBERS,
            permissions::MANAGE_ROLES,
            permissions::MANAGE_NICKNAMES,
        ] {
            assert!(has_access(bit | permissions::SEND_MESSAGES));
        }
    }

    #[test]
    fn signals_read_as_the_official_relative_time_and_countdown() {
        assert_eq!(signal_age(-500), "just now");
        assert_eq!(signal_age(59), "just now");
        assert_eq!(signal_age(60), "1 min ago");
        assert_eq!(signal_age(7_300), "2 hrs ago");
        assert_eq!(signal_age(3 * 86_400), "3 days ago");
        assert_eq!(signal_age(2_592_000), "1 month ago");
        assert_eq!(signal_age(31_104_000 * 2), "2 years ago");
        let hour = 3_600_000;
        assert_eq!(
            timeout_left(0, 2 * hour + 3 * 60_000 + 4_000),
            "02h 03m 04s"
        );
        assert_eq!(timeout_left(0, 26 * hour), "01d 02h 00m 00s");
        assert_eq!(timeout_left(0, 1_000), "00h 00m 01s");
    }

    #[test]
    fn counts_group_thousands() {
        assert_eq!(count_text(0), "0");
        assert_eq!(count_text(1234567), "1,234,567");
    }

    #[test]
    fn an_administrator_lists_all_fifteen_in_spec_order() {
        let titles = chip_titles(permissions::ALL);
        let names: Vec<&str> = titles.iter().map(|(title, _)| *title).collect();
        assert_eq!(names.first(), Some(&"Manage Channels"));
        assert_eq!(names.last(), Some(&"Administrator"));
        assert_eq!(titles.iter().filter(|(_, elevated)| *elevated).count(), 9);
    }

    #[test]
    fn nothing_granted_lists_nothing() {
        assert!(chip_titles(0).is_empty());
    }

    #[test]
    fn join_sources_read_as_module_589935() {
        let label = |entry: serde_json::Value| join_label(&entry);
        assert_eq!(
            label(serde_json::json!({"join_source_type": 5, "source_invite_code": "abc123"})),
            Some(("abc123".to_owned(), Some("member_invite_link")))
        );
        assert_eq!(
            label(serde_json::json!({"join_source_type": 1})),
            Some(("Bot Invite".to_owned(), Some("oauth_entry_robot")))
        );
        assert_eq!(
            label(serde_json::json!({"join_source_type": 7, "source_invite_code": "ab"})).map(|(text, _)| text),
            Some("Manual Verification (ab)".to_owned())
        );
        assert_eq!(
            label(serde_json::json!({"join_source_type": 2, "integration_type": "twitch"})),
            Some(("Twitch (Integration)".to_owned(), None))
        );
        assert_eq!(label(serde_json::json!({"join_source_type": 0})), None);
        assert_eq!(label(serde_json::json!({"user_id": "7"})), None);
    }
}

#[cfg(all(test, feature = "capture"))]
mod window_tests {
    use super::*;
    use crate::net::{RequestQueue, request_channel};
    use gpui::{
        Entity, KeyDownEvent, Keystroke, PlatformInput, TestAppContext, VisualTestContext,
    };
    use serde_json::json;

    const GUILD: Id = 1000;
    const CHANNEL: Id = 2000;
    const MEMBER: Id = 7;
    /// The member's role, below ours.
    const MEMBER_ROLE: Id = 3000;
    /// Our role.
    const MOD_ROLE: Id = 3001;

    fn run(test: fn(&mut TestAppContext)) {
        std::thread::Builder::new()
            .stack_size(128 << 20)
            .spawn(move || {
                let mut app = TestAppContext::single();
                test(&mut app);
                app.run_until_parked();
                app.update(|cx| cx.quit());
                app.run_until_parked();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn drain(queue: &mut RequestQueue) -> Vec<Request> {
        std::iter::from_fn(|| queue.try_recv()).collect()
    }

    /// A 1280x720 window on a server where our role holds `granted`, Mod View open on member 7 and the requests of
    /// opening it drained.
    fn setup(
        app: &mut TestAppContext,
        granted: u64,
    ) -> (Entity<Root>, RequestQueue, &mut VisualTestContext) {
        crate::ui::motion::reset_for_tests();
        crate::ui::motion::set_window_active(true);
        crate::ui::motion::freeze(Some(1000.));
        crate::ui::motion::begin_frame(true);
        let (requests, mut queue) = request_channel();
        let (updates, _) = tokio::sync::mpsc::unbounded_channel();
        let (root, cx) = app.add_window_view(|_, cx| Root::new(requests, updates, cx));
        cx.simulate_resize(gpui::size(px(1280.), px(720.)));
        root.update(cx, |root, cx| {
            root.setting_choices
                .insert("sync_reduced_motion", crate::ui::settings::Choice::On(false));
            root.setting_choices
                .insert("reduced_motion", crate::ui::settings::Choice::On(true));
            root.stores.dispatch(
                "READY",
                &json!({
                    "user": {"id": "1", "username": "grace"},
                    "guilds": [{
                        "id": GUILD.to_string(),
                        "properties": {"id": GUILD.to_string(), "name": "Fixture", "owner_id": "99"},
                        "roles": [
                            {"id": GUILD.to_string(), "name": "@everyone", "permissions": "1024", "position": 0},
                            {"id": MEMBER_ROLE.to_string(), "name": "Members", "permissions": "0", "position": 1},
                            {"id": MOD_ROLE.to_string(), "name": "Mods", "permissions": granted.to_string(), "position": 2}
                        ],
                        "channels": [{"id": CHANNEL.to_string(), "type": 0, "name": "general", "position": 0}]
                    }],
                    "merged_members": [[{"user_id": "1", "roles": [MOD_ROLE.to_string()]}]],
                    "private_channels": []
                }),
            );
            root.stores.dispatch(
                "GUILD_MEMBERS_CHUNK",
                &json!({
                    "guild_id": GUILD.to_string(),
                    "members": [{
                        "user": {"id": MEMBER.to_string(), "username": "ada"},
                        "roles": [MEMBER_ROLE.to_string()],
                        "joined_at": "2025-03-14T12:00:00+00:00"
                    }]
                }),
            );
            root.guild = Some(GUILD);
            root.channel = Some(CHANNEL);
            root.open_mod_view(GUILD, MEMBER, cx);
        });
        cx.run_until_parked();
        root.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        drain(&mut queue);
        (root, queue, cx)
    }

    fn press(cx: &mut VisualTestContext, stroke: &'static str) {
        let keystroke = Keystroke::parse(stroke).unwrap();
        cx.update(|window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }

    #[test]
    fn a_click_on_the_close_button_reaches_it() {
        run(|app| {
            let (root, _queue, cx) = setup(app, permissions::KICK_MEMBERS);
            click(cx, "mod-view-close");
            assert!(root.read_with(cx, |root, _| root.mod_view.is_none()));
        });
    }

    /// A Rest request of the queue as (method, route).
    fn rests(queue: &mut RequestQueue) -> Vec<(String, String)> {
        drain(queue)
            .into_iter()
            .filter_map(|request| match request {
                Request::Rest { method, route, .. } => Some((method.to_string(), route)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn kick_ban_and_timeout_open_the_confirmations_and_send_nothing_before_them() {
        run(|app| {
            let granted = permissions::KICK_MEMBERS
                | permissions::BAN_MEMBERS
                | permissions::MODERATE_MEMBERS;
            let (root, mut queue, cx) = setup(app, granted);
            for (selector, kind) in [
                ("mod-view-kick", super::super::member_actions::Kind::Kick),
                ("mod-view-ban", super::super::member_actions::Kind::Ban),
                ("mod-view-timeout", super::super::member_actions::Kind::Timeout),
            ] {
                click(cx, selector);
                let open = root.read_with(cx, |root, _| {
                    root.member_action.as_ref().map(|dialog| dialog.target())
                });
                assert_eq!(open, Some((kind, GUILD, MEMBER)), "{selector}");
                assert!(rests(&mut queue).is_empty(), "{selector} sent before confirming");
                root.update(cx, |root, cx| {
                    root.member_action = None;
                    cx.notify();
                });
                cx.run_until_parked();
            }
        });
    }

    #[test]
    fn a_tab_without_its_permission_takes_no_click() {
        run(|app| {
            let (root, mut queue, cx) = setup(app, permissions::KICK_MEMBERS);
            click(cx, "mod-view-ban");
            click(cx, "mod-view-timeout");
            assert!(root.read_with(cx, |root, _| root.member_action.is_none()));
            click(cx, "mod-view-kick");
            assert!(root.read_with(cx, |root, _| root.member_action.is_some()));
            assert!(rests(&mut queue).is_empty());
        });
    }

    #[test]
    fn message_closes_the_panel_and_opens_the_conversation() {
        run(|app| {
            let (root, mut queue, cx) = setup(app, permissions::KICK_MEMBERS);
            click(cx, "mod-view-message");
            assert!(root.read_with(cx, |root, _| root.mod_view.is_none()));
            let opened = drain(&mut queue).into_iter().any(|request| {
                matches!(request, Request::Rest { route, body: Some(body), .. }
                    if route == "/users/@me/channels" && body["recipients"] == json!([MEMBER.to_string()]))
            });
            assert!(opened);
        });
    }

    #[test]
    fn join_method_asks_for_the_supplemental_member_and_the_inviter_opens_mod_view() {
        run(|app| {
            let (root, mut queue, cx) = setup(app, permissions::KICK_MEMBERS);
            click(cx, "mod-view-refresh");
            let asked = drain(&mut queue).into_iter().any(|request| {
                matches!(request, Request::Rest { method, route, body: Some(body), .. }
                    if method == reqwest::Method::POST
                        && route == format!("/guilds/{GUILD}/members/supplemental")
                        && body == json!({"user_ids": [MEMBER.to_string()]}))
            });
            assert!(asked);
            root.update(cx, |root, cx| {
                root.mod_view_fetched(
                    &format!("{KEY_PREFIX}{GUILD}:{MEMBER}:supplemental"),
                    json!({"ok": true, "status": 200, "body": [{
                        "user_id": MEMBER.to_string(),
                        "source_invite_code": "abc123",
                        "join_source_type": 5,
                        "inviter_id": "8"
                    }]}),
                    cx,
                );
            });
            cx.run_until_parked();
            let inviter_asked = drain(&mut queue).into_iter().any(|request| {
                matches!(request, Request::GuildMembers { user_ids, .. } if user_ids == vec![8])
            });
            assert!(inviter_asked);
            root.update(cx, |root, cx| {
                root.stores.dispatch(
                    "GUILD_MEMBERS_CHUNK",
                    &json!({"guild_id": GUILD.to_string(), "members": [
                        {"user": {"id": "8", "username": "lin"}, "roles": []}
                    ]}),
                );
                cx.notify();
            });
            // The Account section is under the fold at 720px.
            root.update(cx, |root, cx| {
                if let Some(open) = root.mod_view.as_ref() {
                    open.scroll.scroll_to_bottom();
                }
                cx.notify();
            });
            cx.run_until_parked();
            root.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            click(cx, "mod-view-inviter");
            assert_eq!(
                root.read_with(cx, |root, _| root.mod_view.as_ref().map(|open| open.user)),
                Some(8)
            );
        });
    }

    #[test]
    fn the_esc_key_closes_mod_view() {
        run(|app| {
            let (root, _queue, cx) = setup(app, permissions::KICK_MEMBERS);
            press(cx, "escape");
            assert!(root.read_with(cx, |root, _| root.mod_view.is_none()));
        });
    }
}
