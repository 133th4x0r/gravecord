//! Messages of the catalog with bold words and links in them. The words around them come in another order in other
//! languages, so the text is taken whole and what is styled is found by its tag.

use super::*;
use std::ops::Range;

/// The message's paragraphs (its `$p` tags), each as plain text.
pub(super) fn paragraphs(key: &str, values: &dc_intl::Args<'_>) -> Vec<String> {
    dc_intl::paragraph_runs(key, values)
        .into_iter()
        .map(|runs| runs.into_iter().map(|(text, _)| text).collect())
        .collect()
}

/// The texts of the message's runs tagged `tag`, in their order: links drawn as elements of their own.
pub(super) fn tagged_texts(key: &str, tag: &str) -> Vec<String> {
    dc_intl::format_runs(key, &[])
        .into_iter()
        .filter(|(_, run)| run.as_deref() == Some(tag))
        .map(|(text, _)| text)
        .collect()
}

/// A line break inside a message is white space, as it is in a page.
fn unbroken(text: String) -> String {
    if text.contains('\n') {
        text.replace('\n', " ")
    } else {
        text
    }
}

fn semibold() -> gpui::HighlightStyle {
    gpui::HighlightStyle {
        font_weight: Some(FontWeight(600.)),
        ..Default::default()
    }
}

/// The color of a link in a text.
pub(super) fn link_style() -> gpui::HighlightStyle {
    gpui::HighlightStyle {
        color: Some(color("--text-link").into()),
        ..Default::default()
    }
}

/// The message in three parts, the middle one its first run tagged `tag` (`$link`, `$b`, a hook's name), for a run
/// that is an element of its own.
pub(super) fn split_message(
    key: &str,
    values: &dc_intl::Args<'_>,
    tag: &str,
) -> (String, String, String) {
    let mut parts = (String::new(), String::new(), String::new());
    for (part, run) in dc_intl::format_runs(key, values) {
        let part = unbroken(part);
        let tagged = run.as_deref() == Some(tag);
        if !parts.2.is_empty() || (!tagged && !parts.1.is_empty()) {
            parts.2.push_str(&part);
        } else if tagged {
            parts.1.push_str(&part);
        } else {
            parts.0.push_str(&part);
        }
    }
    parts
}

/// Where a run is in the message's text, and its tag.
type TaggedRange = (Range<usize>, Box<str>);

/// The message's text and where its tagged runs are, with the tag of each.
fn tagged_ranges(key: &str, values: &dc_intl::Args<'_>) -> (String, Vec<TaggedRange>) {
    let mut text = String::new();
    let mut ranges = Vec::new();
    for (part, tag) in dc_intl::format_runs(key, values) {
        let part = unbroken(part);
        let start = text.len();
        text.push_str(&part);
        if let Some(tag) = tag.filter(|_| !part.is_empty()) {
            ranges.push((start..text.len(), tag));
        }
    }
    (text, ranges)
}

/// The message as one text, its runs tagged `tag` in `style`.
pub(super) fn styled_message(
    key: &str,
    values: &dc_intl::Args<'_>,
    tag: &str,
    style: gpui::HighlightStyle,
) -> gpui::StyledText {
    let (text, ranges) = tagged_ranges(key, values);
    gpui::StyledText::new(text).with_highlights(
        ranges
            .into_iter()
            .filter(|(_, run)| **run == *tag)
            .map(|(range, _)| (range, style)),
    )
}

/// The message as one text with its `$b` words in semibold.
pub(super) fn bold_message(key: &str, values: &dc_intl::Args<'_>) -> gpui::StyledText {
    styled_message(key, values, "$b", semibold())
}

/// The message as one text whose links are pressed: `press` gets the link's address (the value `values` gives it) or,
/// for a hook, its name.
pub(super) fn linked_message(
    id: impl Into<gpui::ElementId>,
    key: &str,
    values: &dc_intl::Args<'_>,
    press: impl Fn(&str, &mut Window, &mut gpui::App) + 'static,
) -> gpui::InteractiveText {
    let mut text = String::new();
    let mut looks = Vec::new();
    let mut links = Vec::new();
    let mut targets = Vec::new();
    for (part, tag, address) in dc_intl::link_runs(key, values) {
        let part = unbroken(part);
        let start = text.len();
        text.push_str(&part);
        let range = start..text.len();
        match tag.as_deref() {
            None => {}
            Some("$b") => looks.push((range, semibold())),
            Some(tag) => {
                looks.push((range.clone(), link_style()));
                links.push(range);
                targets.push(address.unwrap_or_else(|| tag.to_owned()));
            }
        }
    }
    gpui::InteractiveText::new(id, gpui::StyledText::new(text).with_highlights(looks)).on_click(
        links,
        move |index, window, cx| {
            if let Some(target) = targets.get(index) {
                press(target, window, cx);
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_splits_around_its_link() {
        assert_eq!(
            split_message("Pv8u2u", &[], "$link"),
            (
                "You haven't completed any Quests yet! ".to_owned(),
                "See all Quests".to_owned(),
                String::new()
            )
        );
        assert_eq!(
            split_message("H/RUY1", &[], "inviteHelpHook").1,
            "Learn more"
        );
    }

    #[test]
    fn tagged_runs_are_found_in_the_text() {
        let (text, ranges) = tagged_ranges("MFwcqO", &[("name", "Night crew".into())]);
        assert_eq!(text, "Welcome to the beginning of the Night crew group.");
        assert_eq!(ranges.len(), 1);
        assert_eq!(&text[ranges[0].0.clone()], "Night crew");
        assert_eq!(&*ranges[0].1, "$b");
    }
}
