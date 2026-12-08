//! AutoMod's incident notifications in the safety alerts channel (module 117096 `iC` around `ix`, its card `iE`):
//! a type 24 message whose embed is `auto_moderation_notification`, of any `notification_type` (`raid` when the
//! field is absent, then `mention_raid`, `activity_alerts_enabled` and `interaction_blocked`).
//!
//! The row (cozy) is the system line shell of module 888675 (`mainContainer_q-l2Gj`) with AutoMod's 40px avatar in the
//! gutter (`/assets/32336875baac6ac1.png`, the gif while hovered), "AutoMod" (`text-brand`, semibold), the SYSTEM tag,
//! "safety alert!" and the time, then the card (`embedCard_q-l2Gj`: `--background-base-lower`, 8px corners, 4px above
//! and 12px below; `cardContent_q-l2Gj` 12px in, 8px apart):
//!
//! - the header (`cardHeader_q-l2Gj`, 4px apart): the 12px chat warning (a join raid) or circled error (a DM raid) in
//!   `--text-feedback-critical` and "Unusual Join Activity Detected" / "Unusual DM Activity Detected"
//!   (`body-md/semibold`, `text-feedback-critical`);
//! - the subheader (`dotSeparatedRow_q-l2Gj`, 4px apart, `body-xs/medium`): "~N Joins Actioned", "~N DMs Detected",
//!   the dot (4px, `--background-mod-subtle`) and how long ago the raid began;
//! - "Activity began on {dateTime}. ..." (`body-md/normal`, `text-muted`);
//! - for a member holding any of `Sz` (`shouldShowIncidentActions` of module 585510), the footer
//!   (`cardFooter_q-l2Gj`: `--background-mod-normal`, 4px in): the brand shield and Actions (the text button of module
//!   123292, `primary`: `--text-brand`), which opens `moderation-raid-context` (module 495372) at the pointer, the dot,
//!   then the resolved reason (`Oj` of module 233444, Mark as resolved while none), which opens "What happened?"
//!   (module 580812).
//!
//! The other notification types keep the same shell: `mention_raid` ("Unusual Mention Activity Detected") says messages
//! are being restricted, `activity_alerts_enabled` ("Activity Alerts Enabled") explains what the alerts watch, and
//! `interaction_blocked` ("App interaction blocked in {server}") names the server. An unknown type falls back to the
//! embed's own title and description, so no notification is drawn blank.
//!
//! A rule alert (`auto_moderation_message`, the SEND_ALERT_MESSAGE action) is the other type 24 card (module 117096
//! `6829`, styles `bbJCi7`): the same row shell, but the row says "{has blocked|has flagged} a message in {channel}",
//! then a card (`--background-base-lower`, 8px corners) with the flagged author's avatar and name, the message itself
//! on `--message-automod-background-default` (clicking it jumps to the message), "Keyword: ..." and "Rule: ...", and a
//! footer (`--background-base-lowest`) with Actions, Jump to Surrounding and Report Issues.
//!
//! GAP: the compact layout (`compact_q-l2Gj`) is not drawn here; it keeps the ordinary message row.

use super::chat_notices::{Alert, AlertButton, Content, Then};
use super::modal::Tone;
use super::{Root, color, icon};
use dc_state::{Embed, Id, Message, message_kinds};
use gpui::{AnyElement, Context, FontWeight, IntoElement, SharedString, div, img, prelude::*, px};

const AVATAR: &str = "https://discord.com/assets/32336875baac6ac1.png";
const AVATAR_ANIMATED: &str = "https://discord.com/assets/d9bd8932f55dc4ba.gif";
/// Both, for the list's image requests.
pub(super) const AVATARS: [&str; 2] = [AVATAR, AVATAR_ANIMATED];

/// `RAID_TYPE` of the card (`it` of module 117096).
const DM_RAID: &str = "DM_RAID";

/// The reasons of module 580812 (`no` of module 615550) with their labels, in its order.
pub(super) const RESOLUTIONS: [(&str, &str); 4] = [
    ("LEGITIMATE_ACTIVITY", "yeaXw5"),
    ("DM_SPAM", "o++3B8"),
    ("JOIN_RAID", "UfHAwZ"),
    ("OTHER", "K3UWeR"),
];
pub(super) const RESOLUTION_OTHER: usize = 3;

/// The fields of the card (`Bk` of module 233444: the first embed's fields by `rawName`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RaidFields {
    pub notification_type: Option<String>,
    pub join_attempts: Option<i64>,
    pub raid_datetime: Option<chrono::DateTime<chrono::Utc>>,
    pub dms_sent: Option<i64>,
    pub raid_type: Option<String>,
    pub resolved_reason: Option<String>,
}

pub(super) fn raid_fields(message: &Message) -> RaidFields {
    // The incident notification's embed leads when a message carries more than one.
    let Some(embed) = message
        .embeds
        .iter()
        .find(|embed| embed.kind == "auto_moderation_notification")
        .or_else(|| {
            message
                .embeds
                .iter()
                .find(|embed| embed.kind == "auto_moderation_message")
        })
    else {
        return RaidFields::default();
    };
    let field = |name: &str| {
        embed
            .fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.value.clone())
    };
    RaidFields {
        notification_type: field("notification_type"),
        join_attempts: field("join_attempts").and_then(|value| value.parse().ok()),
        raid_datetime: field("raid_datetime")
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
            .map(|at| at.with_timezone(&chrono::Utc)),
        dms_sent: field("dms_sent").and_then(|value| value.parse().ok()),
        raid_type: field("raid_type"),
        resolved_reason: field("resolved_reason"),
    }
}

/// The notification types of `ix` of module 117096 (`it`/`de` of module 233444 read `notification_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AlertKind {
    Raid,
    MentionRaid,
    ActivityAlertsEnabled,
    InteractionBlocked,
    /// A type the pinned client does not know: its card falls back to the embed's own title and description.
    Other,
}

/// The card of an AutoMod incident notification, or `None` for a type 24 message that has none.
pub(super) fn alert_kind(message: &Message) -> Option<AlertKind> {
    if message.kind != message_kinds::AUTO_MODERATION_ACTION
        || !message
            .embeds
            .iter()
            .any(|embed| embed.kind == "auto_moderation_notification")
    {
        return None;
    }
    Some(match raid_fields(message).notification_type.as_deref() {
        None | Some("raid") => AlertKind::Raid,
        Some("mention_raid") => AlertKind::MentionRaid,
        Some("activity_alerts_enabled") => AlertKind::ActivityAlertsEnabled,
        Some("interaction_blocked") => AlertKind::InteractionBlocked,
        Some(_) => AlertKind::Other,
    })
}

/// The `auto_moderation_message` embed of a rule alert (the SEND_ALERT_MESSAGE action), unless the message is an
/// incident notification (those draw their own card).
fn rule_alert(message: &Message) -> Option<&Embed> {
    if message.kind != message_kinds::AUTO_MODERATION_ACTION
        || message
            .embeds
            .iter()
            .any(|embed| embed.kind == "auto_moderation_notification")
    {
        return None;
    }
    message
        .embeds
        .iter()
        .find(|embed| embed.kind == "auto_moderation_message")
}

/// `I.ER` of `ix`: a type 24 message that draws an alert card, either an incident notification or a rule alert.
pub(super) fn is_alert_card(message: &Message) -> bool {
    alert_kind(message).is_some() || rule_alert(message).is_some()
}

/// The avatar of the author of a rule alert's flagged message, for the list's image requests.
pub(super) fn rule_alert_avatar(message: &Message) -> Option<String> {
    rule_alert(message).and_then(|embed| embed.author_icon.clone())
}

/// The fields of a rule alert (`w` of module 233444: the first embed's fields by `rawName`), as the card reads them.
#[derive(Clone, Debug, Default, PartialEq)]
struct AlertFields {
    /// `channel_id`: the channel the flagged message was posted in.
    channel_id: Option<Id>,
    /// `flagged_message_id`: the message the alert names.
    flagged_message_id: Option<Id>,
    /// `keyword`: the word that caught the message, when a keyword rule did.
    keyword: Option<String>,
    /// `rule_name`: the rule that caught it.
    rule_name: Option<String>,
    /// `decision_outcome`: `blocked` when the rule blocked the message rather than flagging it.
    decision_outcome: Option<String>,
}

fn alert_message_fields(message: &Message) -> AlertFields {
    // The rule alert's own embed leads; a message that carries the fields on another embed still fills the card.
    let embeds: Vec<&Embed> = rule_alert(message)
        .into_iter()
        .chain(message.embeds.iter())
        .collect();
    let field = |name: &str| {
        embeds
            .iter()
            .flat_map(|embed| embed.fields.iter())
            .find(|field| field.name == name)
            .map(|field| field.value.clone())
    };
    AlertFields {
        channel_id: field("channel_id").and_then(|value| value.parse().ok()),
        flagged_message_id: field("flagged_message_id").and_then(|value| value.parse().ok()),
        keyword: field("keyword"),
        rule_name: field("rule_name"),
        decision_outcome: field("decision_outcome"),
    }
}

/// `Oj` of module 233444: the footer's second button.
pub(super) fn resolved_label(reason: Option<&str>) -> &'static str {
    match reason {
        None => dc_intl::t("Gh3A0O"),
        Some("LEGITIMATE_ACTIVITY") => dc_intl::t("riQ+HH"),
        Some("DM_SPAM") => dc_intl::t("j5V0ij"),
        Some("JOIN_RAID") => dc_intl::t("qhaRbG"),
        Some(_) => dc_intl::t("GPg6JM"),
    }
}

/// `W_` of module 615550: the reason the false alarm report sends for the chosen ones.
pub(super) fn resolution_reason(chosen: &[usize]) -> &'static str {
    for (index, (kind, _)) in RESOLUTIONS.iter().enumerate().take(3) {
        if chosen.contains(&index) {
            return kind;
        }
    }
    "OTHER"
}

/// Module 580812 on the dialog of module 189213: "What happened?", its subtitle, the checkbox group of
/// `RESOLUTIONS` with the Other text box, Cancel and Mark as resolved.
pub(super) fn resolve_alert(guild: Id, message: Id) -> Alert {
    Alert {
        id: "raid-resolve",
        title: dc_intl::t("1zmw/H").to_owned(),
        subtitle: Some(vec![(dc_intl::t("nF79oO").to_owned(), false)]),
        content: Some(Content::RaidResolve { chosen: Vec::new() }),
        buttons: vec![
            AlertButton {
                id: "raid-resolve-cancel",
                label: dc_intl::t("ETE/oC").to_owned(),
                tone: Tone::Secondary,
                then: Then::Close,
            },
            AlertButton {
                id: "raid-resolve-submit",
                label: dc_intl::t("Gh3A0O").to_owned(),
                tone: Tone::Primary,
                then: Then::ResolveRaid { guild, message },
            },
        ],
    }
}

/// `A` of module 859706: `POST /guilds/{id}/auto-moderation/false-alarm` with the alert and the reason.
pub(super) fn false_alarm_request(guild: Id, message: Id, reason: &str) -> crate::net::Request {
    crate::net::Request::Rest {
        key: None,
        method: reqwest::Method::POST,
        route: format!("/guilds/{guild}/auto-moderation/false-alarm"),
        body: Some(serde_json::json!({
            "alert_message_id": message.to_string(),
            "reason": reason,
        })),
    }
}

/// `kZ` of module 233444 (used by `485304.js`): whether an AutoMod alert message has already been
/// marked completed (`alert_actions_execution.actions` contains `"1"`, `SET_COMPLETED = 1`).
pub(super) fn alert_is_completed(message: &Message) -> bool {
    let Some(raw) = message.embeds.first().and_then(|embed| {
        embed
            .fields
            .iter()
            .find(|f| f.name == "alert_actions_execution")
            .map(|f| f.value.as_str())
    }) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    parsed
        .get("actions")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|map| map.contains_key("1"))
}

/// Module 794267 (`845625.G.SUBMIT_FEEDBACK = 4`): report an AutoMod alert as a false positive.
pub(super) const ALERT_ACTION_SUBMIT_FEEDBACK: u8 = 4;

/// `E5` of module 179832 (used by `485304.js`): `POST /guilds/{guildId}/auto-moderation/alert-action`
/// with `alert_action_type = 1` (`SET_COMPLETED`) or `2` (`UNSET_COMPLETED`).
pub(super) fn alert_action_request(
    guild: Id,
    channel: Id,
    message: Id,
    currently_completed: bool,
) -> crate::net::Request {
    let action_type: u8 = if currently_completed { 2 } else { 1 };
    crate::net::Request::Rest {
        key: Some(format!("automod-alert-action:{message}")),
        method: reqwest::Method::POST,
        route: format!("/guilds/{guild}/auto-moderation/alert-action"),
        body: Some(serde_json::json!({
            "message_id": message.to_string(),
            "channel_id": channel.to_string(),
            "alert_action_type": action_type,
        })),
    }
}

/// Module 794267 (`179832.E5(messageId, channel, 4)`): `POST /guilds/{guildId}/auto-moderation/alert-action`
/// with `alert_action_type = 4` (`SUBMIT_FEEDBACK`).
pub(super) fn submit_feedback_request(guild: Id, channel: Id, message: Id) -> crate::net::Request {
    crate::net::Request::Rest {
        key: Some(format!("automod-feedback:{message}")),
        method: reqwest::Method::POST,
        route: format!("/guilds/{guild}/auto-moderation/alert-action"),
        body: Some(serde_json::json!({
            "message_id": message.to_string(),
            "channel_id": channel.to_string(),
            "alert_action_type": ALERT_ACTION_SUBMIT_FEEDBACK,
        })),
    }
}

/// Module 794267 (`449585.w2` / `189213.a`): "Did we get it wrong?" AutoMod false-positive feedback
/// confirmation dialog (`7bdzNo`, `Lbpk6m`, Cancel `ETE/oC`, Yes `p89ACt`).
pub(super) fn feedback_alert(guild: Id, channel: Id, message: Id) -> Alert {
    Alert {
        id: "automod-feedback",
        title: dc_intl::t("7bdzNo").to_owned(),
        subtitle: Some(vec![(dc_intl::t("Lbpk6m").to_owned(), false)]),
        content: None,
        buttons: vec![
            AlertButton {
                id: "automod-feedback-cancel",
                label: dc_intl::t("ETE/oC").to_owned(),
                tone: Tone::Secondary,
                then: Then::Close,
            },
            AlertButton {
                id: "automod-feedback-confirm",
                label: dc_intl::t("p89ACt").to_owned(),
                tone: Tone::Primary,
                then: Then::SubmitAutomodFeedback {
                    guild,
                    channel,
                    message,
                },
            },
        ],
    }
}

/// `fromNow` of moment (its `en` relative time words and default thresholds: 45 s, 45 min, 22 h, 26 d, 11 months).
fn from_now(at: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) -> String {
    let seconds = (now - at).num_seconds().max(0);
    let minutes = (seconds as f64 / 60.).round() as i64;
    let hours = (seconds as f64 / 3600.).round() as i64;
    let days = (seconds as f64 / 86_400.).round() as i64;
    match seconds {
        0..45 => "a few seconds ago".to_owned(),
        45..90 => "a minute ago".to_owned(),
        _ if minutes < 45 => format!("{minutes} minutes ago"),
        _ if minutes < 90 => "an hour ago".to_owned(),
        _ if hours < 22 => format!("{hours} hours ago"),
        _ if hours < 36 => "a day ago".to_owned(),
        _ if days < 26 => format!("{days} days ago"),
        _ if days < 46 => "a month ago".to_owned(),
        _ if days < 320 => format!("{} months ago", (days as f64 / 30.4).round() as i64),
        _ if days < 548 => "a year ago".to_owned(),
        _ => format!("{} years ago", (days as f64 / 365.).round() as i64),
    }
}

fn dot() -> gpui::Div {
    div()
        .size(px(4.))
        .flex_none()
        .rounded_full()
        .bg(color("--background-mod-subtle"))
}

impl Root {
    /// `shouldShowIncidentActions` of module 585510: any of `Sz` in the server.
    pub(super) fn incident_actions_shown(&self, guild: Id) -> bool {
        self.stores
            .guild(guild)
            .zip(self.stores.me())
            .is_some_and(|(known, me)| {
                dc_state::permissions::guild_permissions(known, me)
                    & super::channel_settings_pages::INCIDENT_ACTIONS
                    != 0
            })
    }

    /// The line of `iC` for an incident notification card, for the system row.
    fn automod_notification_line(
        &self,
        message: &Message,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fields = raid_fields(message);
        let kind = alert_kind(message).unwrap_or(AlertKind::Other);
        let raid = kind == AlertKind::Raid;
        let guild = self.guild_of_channel(message.channel_id);
        let guild_name = guild
            .and_then(|guild| self.stores.guild(guild))
            .map(|known| known.name.clone());
        let id = message.id;
        let dm_raid = raid && fields.raid_type.as_deref() == Some(DM_RAID);
        let embed = message
            .embeds
            .iter()
            .find(|embed| embed.kind == "auto_moderation_notification");
        let title: String = match kind {
            AlertKind::Raid if dm_raid => dc_intl::t("8+lHUb").to_owned(),
            AlertKind::Raid => dc_intl::t("xMwcwV").to_owned(),
            AlertKind::MentionRaid => dc_intl::t("C2uIXE").to_owned(),
            AlertKind::ActivityAlertsEnabled => dc_intl::t("lVLiFp").to_owned(),
            AlertKind::InteractionBlocked => dc_intl::format(
                "AkqI0g",
                &[(
                    "guildName",
                    guild_name.as_deref().unwrap_or_default().into(),
                )],
            ),
            // An unknown type keeps the embed's own title, so it is never drawn blank.
            AlertKind::Other => embed
                .and_then(|embed| embed.title.clone())
                .unwrap_or_else(|| dc_intl::t("xMwcwV").to_owned()),
        };
        let mut subheader = div().flex().flex_row().items_center().gap(px(4.));
        let small = |text: String| {
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight(500.))
                .text_color(color("--text-default"))
                .child(text)
        };
        let mut subheader_has = false;
        if raid && let Some(count) = fields.join_attempts {
            subheader = subheader.child(small(dc_intl::format(
                "4ylIiu",
                &[("joinCount", count.into())],
            )));
            subheader_has = true;
        }
        if raid && let Some(count) = fields.dms_sent {
            subheader = subheader.child(small(dc_intl::format(
                "5C8Mh3",
                &[("dmsSent", count.into())],
            )));
            subheader_has = true;
        }
        if let Some(at) = fields.raid_datetime {
            if subheader_has {
                subheader = subheader.child(dot());
            }
            subheader = subheader.child(small(from_now(at, chrono::Utc::now())));
        }
        let muted = |text: String| {
            div()
                .text_size(px(16.))
                .line_height(px(20.))
                .text_color(color("--text-muted"))
                .child(text)
        };
        let content = match kind {
            AlertKind::Raid => fields.raid_datetime.map(|at| {
                // `toLocaleString(currentLocale, yc)` with `yc` of module 903093: `{month: "numeric", day: "numeric",
                // hour: "numeric", minute: "2-digit"}`, in en-US "11/19, 2:51 AM".
                let local = at.with_timezone(&chrono::Local);
                let date_time = local.format("%-m/%-d, %-I:%M %p").to_string();
                muted(dc_intl::format(
                    "4QIIZl",
                    &[("dateTime", date_time.as_str().into())],
                ))
            }),
            // A mention raid says what the restrictions are; it has no join or DM counts.
            AlertKind::MentionRaid => Some(muted(dc_intl::t("SWIWEV").to_owned())),
            AlertKind::ActivityAlertsEnabled => Some(muted(dc_intl::t("QV/8u5").to_owned())),
            AlertKind::InteractionBlocked => None,
            AlertKind::Other => embed
                .and_then(|embed| embed.description.clone())
                .map(muted),
        };
        let text_button = |key: &'static str, label: &'static str| {
            div()
                .id(SharedString::from(format!("{key}-{id}")))
                .cursor_pointer()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight(500.))
                .text_color(color("--text-brand"))
                .hover(|style| style.underline())
                .child(label)
        };
        let channel_id = message.channel_id;
        let can_manage_messages = guild.is_some_and(|g| {
            self.stores
                .guild(g)
                .zip(self.stores.me())
                .is_some_and(|(known, me)| {
                    dc_state::permissions::guild_permissions(known, me)
                        & dc_state::permissions::MANAGE_MESSAGES
                        != 0
                })
        });
        let footer = guild
            .filter(|_| matches!(kind, AlertKind::Raid | AlertKind::MentionRaid))
            .filter(|guild| self.incident_actions_shown(*guild))
            .map(|guild| {
                div()
                    .p(px(4.))
                    .bg(color("--background-mod-normal"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        div()
                            .p(px(8.))
                            .flex()
                            .items_center()
                            .child(div().mr(px(4.)).child(icon(
                                "guild_menu_privacy",
                                12.,
                                "--brand-500",
                            )))
                            .child(
                                text_button("automod-raid-actions", dc_intl::t("DEoVWZ")).on_click(
                                    cx.listener(move |this, click: &gpui::ClickEvent, _, cx| {
                                        this.open_context_menu(
                                            super::context_menu::Target::RaidAlert(guild),
                                            click.position(),
                                            cx,
                                        );
                                    }),
                                ),
                            ),
                    )
                    .child(dot())
                    .child(
                        div().p(px(8.)).flex().child(
                            text_button(
                                "automod-raid-resolve",
                                resolved_label(fields.resolved_reason.as_deref()),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_raid_resolve(guild, id, window, cx);
                                },
                            )),
                        ),
                    )
                    .when(can_manage_messages, |row| {
                        row.child(dot()).child(div().p(px(8.)).flex().child(
                            text_button("automod-raid-feedback", dc_intl::t("7bdzNo")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.open_automod_feedback(guild, channel_id, id, cx);
                                }),
                            ),
                        ))
                    })
            });
        let card = div()
            .mt(px(4.))
            .mb(px(12.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(color("--background-base-lower"))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(icon(
                                        if dm_raid {
                                            "inbox_overdue"
                                        } else {
                                            "mod_info_chat_warning"
                                        },
                                        12.,
                                        "--text-feedback-critical",
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .line_height(px(20.))
                                            .font_weight(FontWeight(600.))
                                            .text_color(color("--text-feedback-critical"))
                                            .child(title),
                                    ),
                            )
                            .child(subheader),
                    )
                    .children(content),
            )
            .children(footer);
        self.automod_alert_row(
            message,
            Some(div().child(dc_intl::t("ufawcw")).into_any_element()),
            card.into_any_element(),
            cx,
        )
    }

    /// The line of `iC` for any AutoMod alert message: an incident notification, or a rule alert's flagged message.
    pub(super) fn automod_alert_line(
        &self,
        message: &Message,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if rule_alert(message).is_some() {
            self.automod_message_line(message, cx)
        } else {
            self.automod_notification_line(message, cx)
        }
    }

    /// The row shell of module 888675 (`mainContainer_q-l2Gj`): AutoMod's 40px avatar in the gutter, "AutoMod", the
    /// OFFICIAL tag, the text after it ("safety alert!" for a notification), the time, then the card.
    fn automod_alert_row(
        &self,
        message: &Message,
        trailing: Option<AnyElement>,
        card: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = message.id;
        let hover_key = format!("automod-avatar:{id}");
        let animated = self.avatar_hovered(&hover_key) && !super::motion::reduced();
        let avatar = self
            .images
            .get(if animated { AVATAR_ANIMATED } else { AVATAR })
            .or_else(|| self.images.get(AVATAR))
            .cloned();
        let local = message.timestamp.with_timezone(&chrono::Local);
        let time = super::header_time(local, chrono::Local::now());
        let alert_msg_id = message.id;
        let alert_channel = message.channel_id;
        let alert_guild = self.guild.unwrap_or(0);
        let alert_author = message.author.id;
        div()
            .relative()
            .pl(px(72.))
            .pr(px(48.))
            .py(px(2.))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    if alert_guild != 0 {
                        cx.stop_propagation();
                        this.open_context_menu(
                            super::context_menu::Target::ModerationUser {
                                user: alert_author,
                                guild: alert_guild,
                                channel: Some(alert_channel),
                                alert_id: Some(alert_msg_id),
                                show_transfer_ownership: true,
                            },
                            ev.position,
                            cx,
                        );
                    }
                }),
            )
            .child(
                div()
                    .id(SharedString::from(hover_key.clone()))
                    .on_hover(self.avatar_hover(hover_key, cx))
                    .absolute()
                    .left(px(16.))
                    .top(px(2.))
                    .size(px(40.))
                    .rounded_full()
                    .overflow_hidden()
                    .children(avatar.map(|avatar| img(avatar).size(px(40.)))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .child(
                                div()
                                    .mr(px(4.))
                                    .font_weight(FontWeight(600.))
                                    .text_color(color("--text-brand"))
                                    .child(dc_intl::t("hG1StD")),
                            )
                            .child(div().mr(px(2.)).mt(px(2.)).child(self.app_tag_px(
                                super::message_header::AppTag::Official,
                                format!("automod-tag-{id}"),
                                cx,
                            )))
                            .children(trailing.map(|trailing| {
                                div()
                                    .ml(px(2.))
                                    .text_color(color("--text-strong"))
                                    .child(trailing)
                            }))
                            .child(
                                div()
                                    .ml(px(8.))
                                    .text_size(px(12.))
                                    .line_height(px(22.))
                                    .text_color(color("--text-muted"))
                                    .child(time),
                            ),
                    )
                    .child(card),
            )
            .into_any_element()
    }

    /// A rule alert's card (module 117096 `6829`, styles `bbJCi7`/`CKGXbh`/`k0hQNw`): the author whose message AutoMod
    /// caught, the message itself on the AutoMod background (clicking it jumps to the message), the keyword and rule
    /// that caught it, and the moderation actions.
    fn automod_message_line(&self, message: &Message, cx: &mut Context<Self>) -> AnyElement {
        let Some(embed) = rule_alert(message) else {
            return div().into_any_element();
        };
        let fields = alert_message_fields(message);
        let id = message.id;
        let guild = self.guild_of_channel(message.channel_id);
        // The alert is sent as the member whose message it names, so the card's header is the message's author. An
        // alert sent by the system account instead names them in the embed's author.
        let author = message.author.clone();
        let (name, avatar_key) = if author.system {
            match (embed.author.clone(), embed.author_icon.clone()) {
                (Some(name), icon) => (name, icon),
                (None, _) => (author.display_name().to_owned(), None),
            }
        } else {
            (
                self.guild_display_name_in(guild, &author),
                Some(self.guild_avatar_source_in(&author, guild).0),
            )
        };
        let avatar = avatar_key.and_then(|key| self.images.get(&key).cloned());
        let content = embed.description.clone().unwrap_or_default();
        // `Jump to Surrounding` needs the flagged message; the channel is the embed's, or the alert's own when the
        // embed names none (the sentence still says `unknown-channel`, as the official client does).
        let jump = fields
            .flagged_message_id
            .map(|flagged| (fields.channel_id.unwrap_or(message.channel_id), flagged));
        let link = |key: &'static str, label: &'static str| {
            div()
                .id(SharedString::from(format!("{key}-{id}")))
                .flex_none()
                .cursor_pointer()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight(500.))
                .text_color(color("--brand-500"))
                .underline()
                .hover(|style| style.underline())
                .child(label)
        };
        let footer = guild
            .filter(|guild| self.incident_actions_shown(*guild))
            .map(|guild| {
                let channel = message.channel_id;
                let author_id = author.id;
                let mut row = div()
                    .px(px(16.))
                    .py(px(6.))
                    .bg(color("--background-base-lowest"))
                    .rounded_b(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .child(icon("guild_menu_privacy", 16., "--brand-500")),
                    )
                    .child(
                        div().py(px(4.)).flex().child(
                            link("automod-alert-actions", dc_intl::t("DEoVWZ")).on_click(
                                cx.listener(move |this, click: &gpui::ClickEvent, _, cx| {
                                    this.open_context_menu(
                                        super::context_menu::Target::ModerationUser {
                                            user: author_id,
                                            guild,
                                            channel: Some(channel),
                                            alert_id: Some(id),
                                            show_transfer_ownership: true,
                                        },
                                        click.position(),
                                        cx,
                                    );
                                }),
                            ),
                        ),
                    );
                if let Some((target, flagged)) = jump {
                    row = row.child(dot()).child(
                        div().py(px(4.)).flex().child(
                            link("automod-alert-surrounding", dc_intl::t("jtkj06")).on_click(
                                cx.listener(move |this, _, _, _| {
                                    this.jump_to_message_id(flagged, target, true, None);
                                }),
                            ),
                        ),
                    );
                }
                row.child(dot()).child(
                    div().py(px(4.)).flex().child(
                        link("automod-alert-report", dc_intl::t("94JbM3")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.open_automod_feedback(guild, channel, id, cx);
                            }),
                        ),
                    ),
                )
            });
        let mut subheader = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight(500.))
            .text_color(color("--text-muted"));
        let mut subheader_has = false;
        if let Some(keyword) = &fields.keyword {
            subheader = subheader.child(dc_intl::format(
                "SYIUTR",
                &[("keyword", keyword.as_str().into())],
            ));
            subheader_has = true;
        }
        if let Some(rule) = &fields.rule_name {
            if subheader_has {
                subheader = subheader.child(dot());
            }
            subheader = subheader.child(dc_intl::format(
                "ZoOyKB",
                &[("ruleName", rule.as_str().into())],
            ));
        }
        let content_box = div()
            .rounded(px(4.))
            .bg(color("--message-automod-background-default"))
            .px(px(4.))
            .py(px(1.))
            .text_size(px(16.))
            .line_height(px(22.))
            .text_color(color("--text-default"))
            .child(content);
        let content_box = match jump {
            Some((target, flagged)) => content_box
                .id(SharedString::from(format!("automod-flagged-{id}")))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, _| {
                    this.jump_to_message_id(flagged, target, true, None);
                }))
                .into_any_element(),
            None => content_box.into_any_element(),
        };
        let card = div()
            .mt(px(4.))
            .mb(px(12.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(color("--background-base-lower"))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(12.))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .size(px(32.))
                            .flex_none()
                            .rounded_full()
                            .overflow_hidden()
                            .children(avatar.map(|avatar| img(avatar).size(px(32.)))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight(600.))
                                    .text_color(color("--text-default"))
                                    .child(name),
                            )
                            .child(content_box)
                            .child(subheader),
                    ),
            )
            .children(footer);
        let sentence = self.automod_alert_sentence(&fields);
        self.automod_alert_row(message, Some(sentence), card.into_any_element(), cx)
    }

    /// `P` of module 233444 with the alert's channel: "{...} has blocked a message in {channel}" when the decision
    /// blocked it, "has flagged a message in {channel}" otherwise; the channel name is bold and muted. The name is
    /// `unknown-channel` when the channel is not loaded.
    fn automod_alert_sentence(&self, fields: &AlertFields) -> AnyElement {
        let blocked = fields.decision_outcome.as_deref() == Some("blocked");
        let channel = fields.channel_id.and_then(|channel| {
            self.stores.guilds.iter().find_map(|known| {
                known
                    .channels
                    .iter()
                    .find(|known| known.id == channel)
                    .map(|known| known.name.clone())
            })
        });
        let channel = channel.unwrap_or_else(|| dc_intl::t("J90oLW").to_owned());
        let mut row = div().flex().flex_row().items_center().flex_wrap();
        for (text, tag) in dc_intl::format_runs(
            if blocked { "lOIOSK" } else { "IZg0VQ" },
            &[("channelHook", dc_intl::Arg::from(channel))],
        ) {
            row = row.child(
                div()
                    .when(tag.as_deref() == Some("channelHook"), |this| {
                        this.font_weight(FontWeight(600.))
                            .text_color(color("--text-strong"))
                    })
                    .child(text),
            );
        }
        row.into_any_element()
    }
    /// The resolved button of the card: module 580812 with its Other text box.
    pub(super) fn open_raid_resolve(
        &mut self,
        guild: Id,
        message: Id,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            // `.textArea_uI0xjn` keeps `line-height: normal`: 21px for gg sans at 16px.
            let mut style = super::editor_style();
            style.line_height = 21.;
            let mut input = crate::editor::Editor::new(style, cx);
            input.set_keeps_text(true);
            input.set_placeholder(dc_intl::t("PAM+JR").to_owned());
            input
        });
        self.chat_extra.lockdown_other = Some(input);
        self.chat_extra.alert = Some(resolve_alert(guild, message));
        cx.notify();
    }

    /// Module 794267: open the "Did we get it wrong?" false-positive feedback confirmation dialog.
    pub(super) fn open_automod_feedback(
        &mut self,
        guild: Id,
        channel: Id,
        message: Id,
        cx: &mut Context<Self>,
    ) {
        self.chat_extra.alert = Some(feedback_alert(guild, channel, message));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resolution_reason_follows_the_first_chosen_kind() {
        assert_eq!(resolution_reason(&[]), "OTHER");
        assert_eq!(resolution_reason(&[3]), "OTHER");
        assert_eq!(resolution_reason(&[2, 1]), "DM_SPAM");
        assert_eq!(resolution_reason(&[0, 2]), "LEGITIMATE_ACTIVITY");
        assert_eq!(resolved_label(None), "Mark as resolved");
    }

    #[test]
    fn from_now_reads_like_moment() {
        let now = chrono::Utc::now();
        assert_eq!(from_now(now, now), "a few seconds ago");
        assert_eq!(
            from_now(now - chrono::Duration::minutes(10), now),
            "10 minutes ago"
        );
        assert_eq!(
            from_now(now - chrono::Duration::hours(3), now),
            "3 hours ago"
        );
    }

    #[test]
    fn the_resolve_dialog_strings_are_the_official_ones() {
        let alert = resolve_alert(1, 2);
        assert_eq!(alert.title, "What happened?");
        let labels: Vec<&str> = alert.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Cancel", "Mark as resolved"]);
        assert_eq!(
            dc_intl::t(RESOLUTIONS[0].1),
            "Increased activity from normal members. No action needed."
        );
    }

    fn incident(notification_type: Option<&str>) -> Message {
        let fields = notification_type
            .map(|kind| {
                serde_json::json!([{"name": "notification_type", "value": kind, "inline": false}])
            })
            .unwrap_or_else(|| serde_json::json!([]));
        Message::from_value(&serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "AutoMod" },
            "timestamp": "2026-12-05T14:03:00.000Z",
            "content": "",
            "type": 24,
            "embeds": [{ "type": "auto_moderation_notification", "fields": fields }]
        }))
        .unwrap()
    }

    #[test]
    fn every_incident_notification_type_gets_its_card() {
        assert_eq!(alert_kind(&incident(None)), Some(AlertKind::Raid));
        assert_eq!(alert_kind(&incident(Some("raid"))), Some(AlertKind::Raid));
        assert_eq!(
            alert_kind(&incident(Some("mention_raid"))),
            Some(AlertKind::MentionRaid)
        );
        assert_eq!(
            alert_kind(&incident(Some("activity_alerts_enabled"))),
            Some(AlertKind::ActivityAlertsEnabled)
        );
        assert_eq!(
            alert_kind(&incident(Some("interaction_blocked"))),
            Some(AlertKind::InteractionBlocked)
        );
        assert_eq!(
            alert_kind(&incident(Some("something_new"))),
            Some(AlertKind::Other)
        );
        assert!(is_alert_card(&incident(Some("mention_raid"))));
    }

    fn rule_alert_message(fields: serde_json::Value) -> Message {
        Message::from_value(&serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "AutoMod" },
            "timestamp": "2026-12-05T14:03:00.000Z",
            "content": "",
            "type": 24,
            "embeds": [{
                "type": "auto_moderation_message",
                "description": "the flagged message",
                "author": { "name": "ada", "proxy_icon_url": "https://cdn.example/ada.png" },
                "fields": fields,
            }]
        }))
        .unwrap()
    }

    #[test]
    fn a_rule_alert_draws_its_own_card_and_is_not_an_incident_notification() {
        let alert = rule_alert_message(serde_json::json!([
            { "name": "channel_id", "value": "42" },
            { "name": "flagged_message_id", "value": "43" },
        ]));
        assert_eq!(alert_kind(&alert), None);
        assert!(is_alert_card(&alert));
        assert_eq!(
            rule_alert_avatar(&alert).as_deref(),
            Some("https://cdn.example/ada.png")
        );
        let fields = alert_message_fields(&alert);
        assert_eq!(fields.channel_id, Some(42));
        assert_eq!(fields.flagged_message_id, Some(43));
        // Without the ids the card still draws; only the jump and the channel line need them.
        let bare = rule_alert_message(serde_json::json!([]));
        assert_eq!(alert_message_fields(&bare), AlertFields::default());
        // Fields carried by another embed of the same message still fill the card.
        let split = Message::from_value(&serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "AutoMod" },
            "timestamp": "2026-12-05T14:03:00.000Z",
            "content": "",
            "type": 24,
            "embeds": [
                { "type": "auto_moderation_message", "fields": [] },
                {
                    "type": "rich",
                    "fields": [
                        { "name": "channel_id", "value": "42" },
                        { "name": "flagged_message_id", "value": "43" }
                    ]
                }
            ]
        }))
        .unwrap();
        assert_eq!(alert_message_fields(&split).channel_id, Some(42));
        assert_eq!(alert_message_fields(&split).flagged_message_id, Some(43));
        // A notification embed wins over a rule alert embed: that message draws the incident card.
        let both = Message::from_value(&serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "AutoMod" },
            "timestamp": "2026-12-05T14:03:00.000Z",
            "content": "",
            "type": 24,
            "embeds": [
                { "type": "auto_moderation_message", "fields": [] },
                { "type": "auto_moderation_notification", "fields": [] }
            ]
        }))
        .unwrap();
        assert!(rule_alert(&both).is_none());
        assert_eq!(alert_kind(&both), Some(AlertKind::Raid));
    }

    #[test]
    fn automod_alert_completed_and_action_request_follow_485304() {
        let base = Message::from_value(&serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "automod" },
            "timestamp": "2026-11-21T00:00:00.000Z",
            "content": "",
            "embeds": []
        }))
        .unwrap();
        assert!(!alert_is_completed(&base));
        let done = Message::from_value(&serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "automod" },
            "timestamp": "2026-11-21T00:00:00.000Z",
            "content": "",
            "embeds": [{
                "type": "auto_moderation_notification",
                "fields": [{
                    "name": "alert_actions_execution",
                    "value": "{\"actions\":{\"1\":{\"completed_at\":\"2026-11-21T00:00:00Z\"}}}"
                }]
            }]
        }))
        .unwrap();
        assert!(alert_is_completed(&done));
        let crate::net::Request::Rest { route, body, .. } = alert_action_request(10, 20, 30, true)
        else {
            panic!("expected REST request");
        };
        assert_eq!(route, "/guilds/10/auto-moderation/alert-action");
        assert_eq!(body.unwrap()["alert_action_type"], 2);
        let crate::net::Request::Rest { body, .. } = alert_action_request(10, 20, 30, false) else {
            panic!("expected REST request");
        };
        assert_eq!(body.unwrap()["alert_action_type"], 1);

        // Module 794267: AutoMod false-positive feedback modal & REST action type 4.
        let alert = feedback_alert(10, 20, 30);
        assert_eq!(alert.title, "Did we get it wrong?");
        assert_eq!(alert.buttons.len(), 2);
        assert_eq!(alert.buttons[0].label, "Cancel");
        assert_eq!(alert.buttons[1].label, "Yes");
        let crate::net::Request::Rest { route, body, .. } = submit_feedback_request(10, 20, 30)
        else {
            panic!("expected REST request");
        };
        assert_eq!(route, "/guilds/10/auto-moderation/alert-action");
        let payload = body.unwrap();
        assert_eq!(payload["alert_action_type"], 4);
        assert_eq!(payload["message_id"], "30");
        assert_eq!(payload["channel_id"], "20");
    }
}
