//! Design tokens of the pinned build, resolved per theme by `tools/dump-tokens.mjs`.

mod emoji;
mod generated;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Darker,
    Midnight,
}

impl Theme {
    fn table(self) -> &'static [(&'static str, u32)] {
        match self {
            Self::Dark => generated::DARK,
            Self::Light => generated::LIGHT,
            Self::Darker => generated::DARKER,
            Self::Midnight => generated::MIDNIGHT,
        }
    }

    /// Whether the palette has a token of this name (`color` falls back to transparent for one it has not).
    pub fn has(self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// `0xRRGGBBAA` of a token, if the palette has it.
    pub fn get(self, name: &str) -> Option<u32> {
        let table = self.table();
        let index = table.binary_search_by(|(key, _)| (*key).cmp(name)).ok()?;
        Some(table[index].1)
    }

    /// `0xRRGGBBAA` of a token. Unknown names are a programming error: they come from code, not from data, so a
    /// debug build stops on one. A release build warns once per name and draws it transparent, as CSS draws a
    /// background or border whose `var()` does not resolve, instead of taking the client down.
    pub fn color(self, name: &str) -> u32 {
        self.get(name).unwrap_or_else(|| {
            debug_assert!(false, "unknown design token {name}");
            unknown(name)
        })
    }
}

/// What an unknown token resolves to outside debug builds.
pub const UNKNOWN_TOKEN: u32 = 0x0000_0000;

/// The colour of an unknown token, warned about the first time the name is asked for.
fn unknown(name: &str) -> u32 {
    if first_unknown(name) {
        tracing::warn!(token = name, "unknown design token, drawn transparent");
    }
    UNKNOWN_TOKEN
}

fn first_unknown(name: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static WARNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    WARNED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(name.to_owned())
}

pub mod emoji_data;

/// A unicode emoji by any of its names (`nameToEmoji`).
pub fn emoji_by_name(name: &str) -> Option<&'static emoji_data::Emoji> {
    let index = emoji_data::NAMES
        .binary_search_by(|(known, _)| (*known).cmp(name))
        .ok()?;
    emoji_data::EMOJIS.get(usize::from(emoji_data::NAMES[index].1))
}

/// The asset file of a unicode emoji. Variation selectors are not part of the file names.
pub fn emoji_file(text: &str) -> Option<&'static str> {
    let codepoints: Vec<String> = text
        .chars()
        .filter(|character| *character != '\u{fe0f}')
        .map(|character| format!("{:x}", character as u32))
        .collect();
    let key = codepoints.join("-");
    let index = emoji::EMOJI_FILES
        .binary_search_by(|(known, _)| (*known).cmp(key.as_str()))
        .ok()?;
    Some(emoji::EMOJI_FILES[index].1)
}

/// Whether `character` can begin an emoji of the table: the leading code points of `emoji::EMOJI_FILES` (checked
/// by a test) fall in these ranges.
fn may_begin_emoji(character: char) -> bool {
    matches!(
        u32::from(character),
        0xA9 | 0xAE | 0x203C..=0x3299 | 0xE50A | 0x1F000..=0x1FAFF
    )
}

/// The longest emoji at the start of `text`, with its length in bytes, a trailing variation selector included.
pub fn emoji_prefix(text: &str) -> Option<usize> {
    let first = text.chars().next()?;
    if first.is_ascii() && !matches!(first, '#' | '*' | '0'..='9') {
        return None;
    }
    // Every emoji of the table begins in one of these: anything else (accented letters, CJK, Hangul) is text, without
    // the lookups below.
    if !first.is_ascii() && !may_begin_emoji(first) {
        return None;
    }
    let mut best = None;
    for (index, character) in text.char_indices().take(12) {
        let end = index + character.len_utf8();
        if emoji_file(&text[..end]).is_some() {
            best = Some(end);
        }
    }
    best.filter(|_| !first.is_ascii())
}

#[cfg(test)]
mod tests {
    use super::{Theme, UNKNOWN_TOKEN, emoji_file, emoji_prefix, first_unknown, unknown};

    /// The release path of `color` for a name no palette has: transparent, and warned about only the first time.
    #[test]
    fn an_unknown_token_falls_back_to_transparent_and_warns_once() {
        assert_eq!(Theme::Dark.get("--bg-brand"), None);
        assert_eq!(unknown("--bg-brand"), UNKNOWN_TOKEN);
        assert_eq!(unknown("--bg-brand"), UNKNOWN_TOKEN);
        assert!(!first_unknown("--bg-brand"));
        assert!(first_unknown("--border-faint-test-only"));
        assert!(!first_unknown("--border-faint-test-only"));
    }

    #[test]
    fn get_and_color_agree_on_a_known_token() {
        let value = Theme::Light.get("--text-default").unwrap();
        assert_eq!(Theme::Light.color("--text-default"), value);
    }

    #[test]
    fn emoji_names_resolve() {
        assert!(
            super::emoji_data::NAMES
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0)
        );
        assert_eq!(
            super::emoji_by_name("joy").map(|emoji| emoji.surrogates),
            Some("\u{1f602}")
        );
        assert_eq!(
            super::emoji_by_name("+1").map(|emoji| emoji.names[0]),
            Some("thumbsup")
        );
        assert!(super::emoji_by_name("not_an_emoji").is_none());
    }

    #[test]
    fn every_emoji_begins_where_the_quick_check_looks() {
        for (key, _) in super::emoji::EMOJI_FILES {
            let first = u32::from_str_radix(key.split('-').next().unwrap(), 16).unwrap();
            let first = char::from_u32(first).unwrap();
            assert!(first.is_ascii() || super::may_begin_emoji(first), "{key}");
        }
        assert_eq!(emoji_prefix("\u{4e2d}\u{6587}"), None);
        assert_eq!(emoji_prefix("\u{e9}t\u{e9}"), None);
    }

    #[test]
    fn emoji_prefix_takes_the_longest_sequence() {
        assert_eq!(emoji_prefix("\u{1f600} hi"), Some(4));
        assert_eq!(emoji_prefix("\u{2764}\u{fe0f}x"), Some(6));
        assert_eq!(emoji_prefix("plain"), None);
        assert_eq!(emoji_prefix("\u{e7}\u{131}\u{11f}"), None);
    }

    #[test]
    fn emoji_map_to_the_captured_assets() {
        assert_eq!(emoji_file("\u{1f44d}"), Some("a4faf6864a96a042.svg"));
        assert_eq!(emoji_file("\u{1f525}"), Some("a7bd71d6389d0dfe.svg"));
        assert_eq!(emoji_file("not an emoji"), None);
    }

    #[test]
    fn variation_selectors_are_ignored() {
        assert_eq!(emoji_file("\u{2764}\u{fe0f}"), emoji_file("\u{2764}"));
    }

    #[test]
    fn values_match_the_captured_dom() {
        assert_eq!(Theme::Darker.color("--background-base-lowest"), 0x121214ff);
        assert_eq!(Theme::Darker.color("--background-base-lower"), 0x1a1a1eff);
        assert_eq!(Theme::Darker.color("--text-default"), 0xefeff1ff);
    }

    #[test]
    fn themes_differ() {
        let name = "--background-base-lowest";
        assert_ne!(Theme::Light.color(name), Theme::Darker.color(name));
    }

    /// Debug builds stop on an unknown token; release builds fall back (`an_unknown_token_falls_back_...`).
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "unknown design token")]
    fn unknown_token_panics() {
        Theme::Dark.color("--nope");
    }
}
