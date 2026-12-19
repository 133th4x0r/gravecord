//! Emoji in plain text, such as a channel's name: the official client draws the name as text (modules 47167 and
//! 166444, a channel mention's text in module 605275), and Chromium gives an emoji-presentation sequence (a character
//! Unicode shows as emoji, a base character followed by U+FE0F, a keycap) the system's colour emoji font even where the
//! text font has a plain glyph for its first character. DirectWrite's fallback picks a font by character and never
//! looks at the selector, so `⬆️` came out as the plain arrow of a symbol font. The runs made here give those
//! sequences the colour emoji family.

use gpui::{HighlightStyle, SharedString, StyledText, TextRun};
use std::ops::Range;

/// The system's colour emoji family.
#[cfg(windows)]
const FAMILY: Option<&str> = Some("Segoe UI Emoji");
#[cfg(not(windows))]
const FAMILY: Option<&str> = None;

/// The byte ranges of `text` drawn with the colour emoji font: the emoji of Discord's table (`emoji_prefix`, which
/// leaves a base character without U+FE0F to the text font) and any character followed by U+FE0F, a keycap's U+20E3
/// included.
pub(crate) fn ranges(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if text.is_ascii() {
        return found;
    }
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let length = dc_tokens::emoji_prefix(rest).or_else(|| {
            let first = rest.chars().next()?.len_utf8();
            let selected = rest[first..].strip_prefix('\u{fe0f}')?;
            let keycap = if selected.starts_with('\u{20e3}') {
                '\u{20e3}'.len_utf8()
            } else {
                0
            };
            Some(first + '\u{fe0f}'.len_utf8() + keycap)
        });
        match length {
            Some(length) => {
                found.push(at..at + length);
                at += length;
            }
            None => at += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    found
}

/// `run`, which covers all of `text`, cut so each of its emoji is a run of its own in the colour emoji family.
pub(crate) fn split_run(text: &str, run: TextRun) -> Vec<TextRun> {
    let Some(family) = FAMILY else {
        return vec![run];
    };
    let emoji = ranges(text);
    if emoji.is_empty() {
        return vec![run];
    }
    let mut runs = Vec::with_capacity(emoji.len() * 2 + 1);
    let mut at = 0;
    for range in emoji {
        if at < range.start {
            runs.push(TextRun {
                len: range.start - at,
                ..run.clone()
            });
        }
        let mut emoji_run = TextRun {
            len: range.len(),
            ..run.clone()
        };
        emoji_run.font.family = SharedString::new_static(family);
        runs.push(emoji_run);
        at = range.end;
    }
    if at < text.len() {
        runs.push(TextRun {
            len: text.len() - at,
            ..run
        });
    }
    runs
}

/// `text` as a text element in the inherited style, its emoji in the colour emoji family.
pub(crate) fn text(text: impl Into<SharedString>) -> StyledText {
    let text = text.into();
    let Some(family) = FAMILY else {
        return StyledText::new(text);
    };
    let emoji = ranges(&text);
    if emoji.is_empty() {
        return StyledText::new(text);
    }
    StyledText::new(text)
        .with_highlights(
            emoji
                .iter()
                .map(|range| (range.clone(), HighlightStyle::default())),
        )
        .with_font_family_overrides(
            emoji
                .into_iter()
                .map(|range| (range, SharedString::new_static(family))),
        )
}

#[cfg(test)]
mod tests {
    use super::{FAMILY, ranges, split_run};
    use gpui::{TextRun, font, hsla};

    #[test]
    fn a_base_character_takes_the_emoji_font_only_with_its_selector() {
        // The report's channel: U+2B06 U+FE0F, then the text.
        assert_eq!(ranges("\u{2b06}\u{fe0f}|ranking"), vec![0..6]);
        // Without the selector, or with the text one, the arrow is text.
        assert!(ranges("\u{2b06}|bare-arrow").is_empty());
        assert!(ranges("\u{2b06}\u{fe0e}|text").is_empty());
        // An emoji shown as emoji by default, and a keycap.
        assert_eq!(ranges("\u{1f4dd}|trivia"), vec![0..4]);
        assert_eq!(ranges("1\u{fe0f}\u{20e3}-keycap"), vec![0..7]);
        assert_eq!(ranges("a \u{2764}\u{fe0f} b"), vec![2..8]);
        assert!(ranges("general").is_empty());
        assert!(ranges("caf\u{e9}").is_empty());
    }

    #[test]
    fn a_run_is_cut_around_each_emoji() {
        let run = TextRun {
            len: 12,
            font: font("gg sans"),
            color: hsla(0., 0., 1., 1.),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = "x\u{2b06}\u{fe0f}|rank";
        let runs = split_run(text, run.clone());
        let Some(family) = FAMILY else {
            assert_eq!(runs, vec![run]);
            return;
        };
        let shape: Vec<(usize, &str)> = runs
            .iter()
            .map(|run| (run.len, run.font.family.as_ref()))
            .collect();
        assert_eq!(shape, vec![(1, "gg sans"), (6, family), (5, "gg sans")]);
        assert!(runs.iter().all(|one| one.color == run.color));
        assert_eq!(split_run("general", run.clone()), vec![run]);
    }
}
