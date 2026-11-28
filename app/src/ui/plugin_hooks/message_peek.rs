//! MessagePeek (Equicord `src/equicordplugins/messagePeek`, GPL-3.0-or-later): under each DM in the Direct Messages
//! list, the last message ("You: ...", "Name: ...", "sent a GIF", "2 images") with its trailing type icon, and its age
//! at the row's right. An activity shows instead when the last message is over an hour old. Not part of the pinned
//! client.
//!
//! The last message is the newest one the app holds for the DM. The original also fetches the last message of the 25
//! newest DMs when it starts; plugin code sends nothing here, so a DM shows its preview once its messages are loaded.

use super::super::{Root, color, icon};
use crate::plugins::State;
use dc_state::{Id, Message, PrivateChannel, User};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

const ID: &str = "MessagePeek";
const ONE_HOUR_MS: u64 = 60 * 60 * 1000;
const SYSTEM_USER: Id = 643_945_264_868_098_049;

/// `/https?:\/\/(\S+\.gif|tenor\.com|giphy\.com|klipy\.com)/i` from `getMessageContent`.
fn gif_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)https?://(\S+\.gif|tenor\.com|giphy\.com|klipy\.com)")
            .expect("valid GIF URL regex")
    })
}

/// `IconType` of the original plugin: the 12px icon drawn after the preview text (`Icons`, `ActivityClasses.icon`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PeekIcon {
    Image,
    File,
    Voice,
    Sticker,
    Gif,
    Video,
}

impl PeekIcon {
    fn asset(self) -> &'static str {
        match self {
            Self::Image => "search_has_image",
            Self::File => "attachment_link",
            Self::Voice => "cp_mic",
            Self::Sticker => "sticker_small",
            Self::Gif => "boost_perk_gif",
            Self::Video => "search_has_video",
        }
    }
}

/// What `getMessageContent` produces: either markdown content parsed through `Parser.parseInlineReply`, or a plain
/// label with its trailing icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PeekContent {
    Markdown(String),
    Label { text: String, icon: PeekIcon },
}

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

/// `pluralize`: "1 image", "2 images", "2 GIFs".
fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

fn attachment_kind(content_type: Option<&str>) -> (PeekIcon, &'static str) {
    match content_type.unwrap_or("") {
        "image/gif" => (PeekIcon::Gif, "GIF"),
        kind if kind.starts_with("image/") => (PeekIcon::Image, "image"),
        kind if kind.starts_with("video/") => (PeekIcon::Video, "video"),
        _ => (PeekIcon::File, "file"),
    }
}

/// `getMessageContent`: the text, a GIF link, a voice message, the attachments, or the sticker's name.
pub(super) fn content_of(message: &Message) -> Option<PeekContent> {
    if !message.content.is_empty() {
        if gif_url_regex().is_match(&message.content) {
            return Some(PeekContent::Label {
                text: "sent a GIF".to_owned(),
                icon: PeekIcon::Gif,
            });
        }
        return Some(PeekContent::Markdown(message.content.clone()));
    }
    if message.is_voice_message() {
        return Some(PeekContent::Label {
            text: "voice message".to_owned(),
            icon: PeekIcon::Voice,
        });
    }
    if !message.attachments.is_empty() {
        let kinds: Vec<(PeekIcon, &str)> = message
            .attachments
            .iter()
            .map(|attachment| attachment_kind(attachment.content_type.as_deref()))
            .collect();
        let (first_icon, first_label) = kinds[0];
        return Some(if kinds.iter().all(|(kind, _)| *kind == first_icon) {
            PeekContent::Label {
                text: plural(kinds.len(), first_label),
                icon: first_icon,
            }
        } else {
            PeekContent::Label {
                text: plural(kinds.len(), "file"),
                icon: PeekIcon::File,
            }
        });
    }
    message
        .sticker_items
        .first()
        .map(|(_, name, _)| PeekContent::Label {
            text: name.clone(),
            icon: PeekIcon::Sticker,
        })
}

/// Builds the preview's markdown spans: `"{author}: "` as plain text, followed by `parseInlineReply` under
/// `white-space: nowrap` when `content` is the message's own text.
pub(super) fn preview_spans(author: &str, content: &PeekContent) -> Vec<dc_markdown::Span> {
    match content {
        PeekContent::Markdown(raw) => {
            let mut spans = vec![dc_markdown::Span {
                text: format!("{author}: "),
                style: Default::default(),
                kind: dc_markdown::Kind::Text,
            }];
            let mut parsed = dc_markdown::inline_reply_nowrap(raw, false);
            // Under CSS `white-space: nowrap`, a leading newline collapses into the space after `"{author}: "`.
            if let Some(first) = parsed.first_mut()
                && first.kind == dc_markdown::Kind::Text
                && first.style == Default::default()
                && raw.starts_with(['\n', '\r'])
                && first.text.starts_with(' ')
            {
                first.text.remove(0);
            }
            spans.extend(parsed);
            spans
        }
        PeekContent::Label { text, .. } => vec![dc_markdown::Span {
            text: format!("{author}: {text}"),
            style: Default::default(),
            kind: dc_markdown::Kind::Text,
        }],
    }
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

    /// `getSubText`: the activity (when there is one and no message of the last hour), else the last message
    /// (paired with BetterActivities' icons when that plugin is also enabled).
    pub(in crate::ui) fn message_peek(
        &self,
        channel: &PrivateChannel,
        recipient: Option<&User>,
        has_activity: bool,
        hovered: bool,
        text_color: &'static str,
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
        let activity_icons = recipient.and_then(|user| {
            self.better_activities_status(user, None, "dm-peek", text_color, cx)
                .0
        });
        // `textXs` at 12/16 and 500, the content through `parseInlineReply`: its emoji are Discord's pictures at the
        // global `.emoji` size (1.375em of 12px).
        let base = super::super::hsla(text_color);
        let plain_spans = |text: String| {
            vec![dc_markdown::Span {
                text,
                style: Default::default(),
                kind: dc_markdown::Kind::Text,
            }]
        };
        // `isSystemDM`.
        if channel.kind == 1 && channel.recipients.first() == Some(&SYSTEM_USER) {
            return self.peek_row(
                &plain_spans("Official Discord Message".to_owned()),
                None,
                activity_icons,
                hovered,
                text_color,
                base,
                cx,
            );
        }
        let Some(message) = last else {
            return if channel.kind == 3 {
                self.peek_row(
                    &plain_spans(format!("{} Members", channel.recipients.len() + 1)),
                    None,
                    activity_icons,
                    hovered,
                    text_color,
                    base,
                    cx,
                )
            } else if let Some(icons) = activity_icons {
                Peek::Line(icons)
            } else {
                Peek::Empty
            };
        };
        let Some(content) = content_of(message) else {
            return if let Some(icons) = activity_icons {
                Peek::Line(icons)
            } else {
                Peek::Empty
            };
        };
        let me = self.stores.current_user.as_ref().map(|user| user.id);
        let author = if me == Some(message.author.id) {
            "You".to_owned()
        } else {
            self.stores
                .friend_nickname(message.author.id)
                .map_or_else(|| message.author.display_name().to_owned(), str::to_owned)
        };
        let trailing_icon = match &content {
            PeekContent::Markdown(_) => None,
            PeekContent::Label { icon, .. } => Some(*icon),
        };
        let spans = preview_spans(&author, &content);
        self.peek_row(
            &spans,
            trailing_icon,
            activity_icons,
            hovered,
            text_color,
            base,
            cx,
        )
    }

    /// The preview row: `textXs` (12/16, 500) cut with an ellipsis, optional 12px type icon (`vc-message-peek-icon`,
    /// `--white` while the DM row is hovered), and optional BetterActivities icons (`vc-message-peek-activity-row`).
    #[allow(clippy::too_many_arguments)]
    fn peek_row(
        &self,
        spans: &[dc_markdown::Span],
        trailing_icon: Option<PeekIcon>,
        activity_icons: Option<AnyElement>,
        hovered: bool,
        text_color: &'static str,
        base: gpui::Hsla,
        cx: &mut gpui::Context<Self>,
    ) -> Peek {
        let line = self.peek_inline(spans, base, cx);
        let mut preview = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w(px(0.))
            .max_w_full()
            .child(
                div()
                    .min_w(px(0.))
                    .max_w_full()
                    .overflow_hidden()
                    .child(line),
            );
        if let Some(kind) = trailing_icon {
            // `style.css`: `[class*="interactive__"]:hover .vc-message-peek-icon svg path { fill: var(--white) !important; }`
            let tint = if hovered { "--white" } else { text_color };
            preview = preview.child(div().flex_none().flex().mt(px(0.8)).child(icon(
                kind.asset(),
                12.,
                tint,
            )));
        }
        let element = match activity_icons {
            Some(icons) => div()
                .flex()
                .items_center()
                .gap(px(4.))
                .min_w(px(0.))
                .max_w_full()
                .child(preview)
                .child(icons)
                .into_any_element(),
            None => preview.into_any_element(),
        };
        Peek::Line(element)
    }

    /// Renders the preview spans at 12/16 (500) with 16.5px emoji, keeping `Anchor`'s hover underline on links and
    /// matching Discord's nested `<a target="_blank">` inside `PrivateChannel`'s `<Link>` click rules.
    fn peek_inline(
        &self,
        spans: &[dc_markdown::Span],
        base: gpui::Hsla,
        cx: &mut gpui::Context<Self>,
    ) -> crate::inline::Inline {
        let mut element = self.emoji_line(spans, (12., 500., 16.5), 16., base, cx);
        let links: Vec<Option<(String, String)>> = spans
            .iter()
            .map(|span| match &span.kind {
                dc_markdown::Kind::Link(url) | dc_markdown::Kind::AttachmentLink(url) => {
                    Some((url.clone(), span.text.clone()))
                }
                _ => None,
            })
            .collect();
        if links.iter().any(Option::is_some) {
            let click_links = links.clone();
            let root = self.weak.clone();
            element = element.on_piece_click(move |piece, _, cx| {
                if let Some(Some((url, label))) = click_links.get(piece).cloned() {
                    let handled = root
                        .update(cx, |this, cx| {
                            this.follow_link_from_dm_preview(&url, &label, cx)
                        })
                        .unwrap_or(false);
                    if handled {
                        cx.stop_propagation();
                    }
                }
            });
            let marks: Vec<bool> = links.iter().map(Option::is_some).collect();
            let root = self.weak.clone();
            element = element.on_link_aux_click(marks, move |piece, _, cx| {
                if let Some(Some((url, label))) = links.get(piece).cloned() {
                    let _ = root.update(cx, |this, cx| this.follow_link(&url, &label, cx));
                    cx.stop_propagation();
                }
            });
        }
        element
    }

    /// The `Timestamp` decorator: the last message's age, hidden under the pointer. `vc-message-peek-timestamp` puts it
    /// at the row's top right (8px in, `--white` while selected); the `timestamp-favorites` form (a pinned DM, or the
    /// favourites experiment) sits inline among the name's decorators instead. The inline form is also used while the
    /// row's right end holds something else (the call's running time, the blocked or ignored mark), which the absolute
    /// one would cover.
    pub(in crate::ui) fn message_peek_time(
        &self,
        channel: Id,
        hovered: bool,
        selected: bool,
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
        // `style.css`: `[class*="interactiveSelected__"] .vc-message-peek-timestamp { color: var(--white); }`
        let tint = if !inline && selected {
            "--white"
        } else {
            "--text-default"
        };
        let text = div()
            .flex_none()
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(gpui::FontWeight(500.))
            .text_color(color(tint))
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

    fn msg(json: serde_json::Value) -> Message {
        Message::from_value(&json).unwrap()
    }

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
    fn gif_regex_matches_the_original() {
        let mut message = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "https://cdn.example.com/cat.gif?width=100",
            "author": {"id": "3", "username": "a"}, "attachments": [], "embeds": [],
            "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(
            content_of(&message),
            Some(PeekContent::Label {
                text: "sent a GIF".to_owned(),
                icon: PeekIcon::Gif
            })
        );
        message.content = "<https://tenor.com/view/hi-123>".to_owned();
        assert_eq!(
            content_of(&message),
            Some(PeekContent::Label {
                text: "sent a GIF".to_owned(),
                icon: PeekIcon::Gif
            })
        );
        message.content = "https://KLIPY.COM/gifs/1".to_owned();
        assert_eq!(
            content_of(&message),
            Some(PeekContent::Label {
                text: "sent a GIF".to_owned(),
                icon: PeekIcon::Gif
            })
        );
        // Path containing "tenor.com" or non-.gif subdomain does not match the original's regex.
        message.content = "https://example.com/tenor.com".to_owned();
        assert_eq!(
            content_of(&message),
            Some(PeekContent::Markdown(
                "https://example.com/tenor.com".to_owned()
            ))
        );
    }

    #[test]
    fn contents_and_icons_match_the_original() {
        // Multiline text stays intact for `inline_reply_nowrap`.
        let text = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "hi there\nsecond",
            "author": {"id": "3", "username": "a"}, "attachments": [], "embeds": [],
            "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(
            content_of(&text),
            Some(PeekContent::Markdown("hi there\nsecond".to_owned()))
        );
        let spans = preview_spans("Alice", &content_of(&text).unwrap());
        let rendered: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(rendered, "Alice: hi there second");

        // Leading newline collapses into the space after `author: `.
        let lead_nl = PeekContent::Markdown("\nhello".to_owned());
        let lead_rendered: String = preview_spans("You", &lead_nl)
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(lead_rendered, "You: hello");

        // Voice message.
        let voice = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "flags": 8192, "content": "",
            "author": {"id": "3", "username": "a"}, "attachments": [], "embeds": [],
            "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(
            content_of(&voice),
            Some(PeekContent::Label {
                text: "voice message".to_owned(),
                icon: PeekIcon::Voice
            })
        );

        // Attachments: same type vs mixed.
        let two_images = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "",
            "author": {"id": "3", "username": "a"},
            "attachments": [
                {"id": "10", "filename": "a.png", "content_type": "image/png", "size": 1, "url": "https://x/a.png"},
                {"id": "11", "filename": "b.jpg", "content_type": "image/jpeg", "size": 1, "url": "https://x/b.jpg"}
            ],
            "embeds": [], "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(
            content_of(&two_images),
            Some(PeekContent::Label {
                text: "2 images".to_owned(),
                icon: PeekIcon::Image
            })
        );
        let mixed = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "",
            "author": {"id": "3", "username": "a"},
            "attachments": [
                {"id": "10", "filename": "a.png", "content_type": "image/png", "size": 1, "url": "https://x/a.png"},
                {"id": "11", "filename": "b.mp4", "content_type": "video/mp4", "size": 1, "url": "https://x/b.mp4"}
            ],
            "embeds": [], "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(
            content_of(&mixed),
            Some(PeekContent::Label {
                text: "2 files".to_owned(),
                icon: PeekIcon::File
            })
        );

        // Sticker.
        let sticker = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "",
            "author": {"id": "3", "username": "a"}, "attachments": [], "embeds": [],
            "sticker_items": [{"id": "77", "name": "Wumpus Wave", "format_type": 1}],
            "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(
            content_of(&sticker),
            Some(PeekContent::Label {
                text: "Wumpus Wave".to_owned(),
                icon: PeekIcon::Sticker
            })
        );

        // Embeds-only message renders nothing (`return null` in `getMessageContent`).
        let embed_only = msg(serde_json::json!({
            "id": "1", "channel_id": "2", "type": 0, "content": "",
            "author": {"id": "3", "username": "a"}, "attachments": [],
            "embeds": [{"title": "Card"}],
            "timestamp": "2026-11-18T00:00:00+00:00"
        }));
        assert_eq!(content_of(&embed_only), None);

        assert_eq!(plural(1, "image"), "1 image");
        assert_eq!(plural(3, "file"), "3 files");
        assert_eq!(plural(2, "GIF"), "2 GIFs");
        assert_eq!(attachment_kind(Some("image/gif")), (PeekIcon::Gif, "GIF"));
        assert_eq!(
            attachment_kind(Some("video/mp4")),
            (PeekIcon::Video, "video")
        );
    }
}
