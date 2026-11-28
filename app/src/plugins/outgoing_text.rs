//! Text rewrites of plugins that change a message as it is sent (Vencord's `onBeforeMessageSend` and
//! `onBeforeMessageEdit` listeners) or a code block as it is drawn. Not part of the pinned client.
//!
//! - Unindent (Vencord `src/plugins/unindent`): `unindent` drops the indentation every line of a code block shares
//!   (a tab counts as four spaces); `unindent_message` does it to each fenced block of a message being sent or edited,
//!   leaving its first line (the fence and language) and a closing fence on a line of its own as they are.
//! - WriteUpperCase (Equicord `src/equicordplugins/writeUpperCase`): each sentence of a message being sent starts with
//!   a capital, unless it starts with one of the blocked words.
//! - SendTimestamps (Vencord `src/plugins/sendTimestamps`): with `replaceMessageContents`, a time in backticks
//!   (`` `17:59` ``, `` `3:51 PM` ``) in a message being sent becomes a `<t:unix:t>` stamp of that time today, or
//!   tomorrow when it has passed.

/// `unindent(str)`.
pub(crate) fn unindent(text: &str) -> String {
    let text = text.replace('\t', "    ");
    // `/^ *(?=\S)/gm`: the leading spaces of every line with something after them.
    let min = text
        .split('\n')
        .filter_map(|line| {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            line[spaces..]
                .chars()
                .next()
                .filter(|ch| !ch.is_whitespace())
                .map(|_| spaces)
        })
        .min()
        .unwrap_or(0);
    if min == 0 {
        return text;
    }
    // `/^ {min}/gm`: exactly `min` spaces at the start of each line that has them.
    text.split('\n')
        .map(|line| {
            if line.len() >= min && line.as_bytes()[..min].iter().all(|byte| *byte == b' ') {
                &line[min..]
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `unindentMsg`: every ```` ```...``` ```` run (the shortest one, across lines) of more than one line is unindented
/// below its first line.
pub(crate) fn unindent_message(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("```") {
        let after = &rest[start + 3..];
        let Some(end) = after.find("```") else {
            break;
        };
        out.push_str(&rest[..start]);
        let block = &rest[start..start + 3 + end + 3];
        out.push_str(&unindent_block(block));
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    out
}

fn unindent_block(block: &str) -> String {
    let mut lines: Vec<&str> = block.split('\n').collect();
    if lines.len() < 2 {
        return block.to_owned();
    }
    let suffix = if lines.last() == Some(&"```") {
        lines.pop().unwrap_or_default()
    } else {
        ""
    };
    format!(
        "{}\n{}\n{suffix}",
        lines[0],
        unindent(&lines[1..].join("\n"))
    )
}

/// WriteUpperCase's `presendObject`: `content.split(/(?<=[.!?]+['")\]]*)(\s+)/)`, each sentence (the even pieces)
/// capitalised unless it starts (ignoring case) with a word of `blockedWords` split at ", ".
pub(crate) fn write_upper_case(content: &str, blocked: &str) -> String {
    let blocked: Vec<String> = blocked.split(", ").map(str::to_lowercase).collect();
    let mut out = String::with_capacity(content.len());
    for (index, piece) in sentences(content).into_iter().enumerate() {
        if index % 2 == 1 {
            out.push_str(piece);
            continue;
        }
        let lower = piece.to_lowercase();
        if blocked.iter().any(|word| lower.starts_with(word.as_str())) {
            out.push_str(piece);
            continue;
        }
        let mut chars = piece.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// The split of [`write_upper_case`]: sentences and the whitespace runs between them, alternating.
fn sentences(content: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut from = 0;
    let mut index = 0;
    while index < content.len() {
        let ch = content[index..].chars().next().unwrap_or(' ');
        if ch.is_whitespace() && ends_sentence(&content[from..index]) && index > from {
            let mut end = index;
            while end < content.len() {
                let next = content[end..].chars().next().unwrap_or('x');
                if !next.is_whitespace() {
                    break;
                }
                end += next.len_utf8();
            }
            pieces.push(&content[from..index]);
            pieces.push(&content[index..end]);
            from = end;
            index = end;
            continue;
        }
        index += ch.len_utf8();
    }
    pieces.push(&content[from..]);
    pieces
}

/// `(?<=[.!?]+['")\]]*)`: the text ends in sentence punctuation, then any closing quotes or brackets.
fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(['\'', '"', ')', ']']);
    trimmed.ends_with(['.', '!', '?'])
}

/// SendTimestamps' `` /`\d{1,2}:\d{2} ?(?:AM|PM)?`/gi `` replaced by `parseTime`, with `now` the local time.
pub(crate) fn send_timestamps(content: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find('`') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match time_span(after) {
            Some(len) => {
                let inner = &after[..len];
                out.push_str(&parse_time(inner, now).unwrap_or_else(|| format!("`{inner}`")));
                rest = &after[len + 1..];
            }
            None => {
                out.push('`');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The length of `H:MM`, `HH:MM`, with an optional space and AM or PM, when a backtick closes it right after.
fn time_span(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if !(1..=2).contains(&digits) || bytes.get(digits) != Some(&b':') {
        return None;
    }
    let mut at = digits + 1;
    if !(bytes.len() >= at + 2 && bytes[at].is_ascii_digit() && bytes[at + 1].is_ascii_digit()) {
        return None;
    }
    at += 2;
    if bytes.get(at) == Some(&b'`') {
        return Some(at);
    }
    if bytes.get(at) == Some(&b' ') {
        at += 1;
    }
    let meridiem = text.get(at..at + 2).map(str::to_ascii_uppercase);
    if matches!(meridiem.as_deref(), Some("AM" | "PM")) && bytes.get(at + 2) == Some(&b'`') {
        return Some(at + 2);
    }
    // ` ?` with no AM or PM after it: `12:00 ` is not a time.
    None
}

/// `parseTime`: today at the time (tomorrow once it has passed) as `<t:unix:t>`, or `None` for a time the date parser
/// refuses.
fn parse_time(inner: &str, now: chrono::DateTime<chrono::Local>) -> Option<String> {
    use chrono::{Duration, NaiveTime, TimeZone};
    let (hour, rest) = inner.split_once(':')?;
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = rest.get(..2)?.parse().ok()?;
    let meridiem = rest[2..].trim().to_ascii_uppercase();
    let hour = match meridiem.as_str() {
        "AM" | "PM" if hour > 12 => return None,
        "AM" => hour % 12,
        "PM" => hour % 12 + 12,
        _ => hour,
    };
    if minute > 59 || hour > 24 || (hour == 24 && minute > 0) {
        return None;
    }
    let day = now.date_naive() + Duration::days(i64::from(hour == 24));
    let time = NaiveTime::from_hms_opt(hour % 24, minute, 0)?;
    let mut at = chrono::Local
        .from_local_datetime(&day.and_time(time))
        .earliest()?;
    if now > at {
        at = chrono::Local
            .from_local_datetime(&(day + Duration::days(1)).and_time(time))
            .earliest()?;
    }
    Some(format!("<t:{}:t>", at.timestamp()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_lose_their_shared_indent() {
        assert_eq!(unindent("    a\n      b\n    c"), "a\n  b\nc");
        assert_eq!(unindent("\ta\n\t\tb"), "a\n    b");
        assert_eq!(unindent("a\n  b"), "a\n  b");
        // Blank lines do not count, and keep what they have when it is shorter.
        assert_eq!(unindent("    a\n\n    b"), "a\n\nb");
        let message = "look:\n```rs\n    fn a() {}\n        b\n```\nand `x`";
        assert_eq!(
            unindent_message(message),
            "look:\n```rs\nfn a() {}\n    b\n```\nand `x`"
        );
        assert_eq!(unindent_message("```  one line```"), "```  one line```");
    }

    #[test]
    fn sentences_start_with_a_capital() {
        let blocked = "http, https, ok";
        assert_eq!(
            write_upper_case("hello there. how are you? fine!  great", blocked),
            "Hello there. How are you? Fine!  Great"
        );
        assert_eq!(
            write_upper_case("see this. https://x.y ok then. \"quoted.\" next", blocked),
            "See this. https://x.y ok then. \"quoted.\" Next"
        );
        assert_eq!(write_upper_case("ok. i see", blocked), "ok. I see");
        assert_eq!(write_upper_case("e.g. this", blocked), "E.g. This");
        assert_eq!(write_upper_case("", blocked), "");
    }

    #[test]
    fn backticked_times_become_stamps_of_their_next_occurrence() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 11, 28, 10, 0, 0)
            .unwrap();
        let at = |day, hour, minute| {
            chrono::Local
                .with_ymd_and_hms(2026, 11, day, hour, minute, 0)
                .unwrap()
                .timestamp()
        };
        assert_eq!(
            send_timestamps("meet at `17:59`, ok?", now),
            format!("meet at <t:{}:t>, ok?", at(28, 17, 59))
        );
        // Passed today: tomorrow.
        assert_eq!(
            send_timestamps("`3:51`", now),
            format!("<t:{}:t>", at(29, 3, 51))
        );
        assert_eq!(
            send_timestamps("`0:13PM`", now),
            format!("<t:{}:t>", at(28, 12, 13))
        );
        assert_eq!(
            send_timestamps("`12:00 am`", now),
            format!("<t:{}:t>", at(29, 0, 0))
        );
        assert_eq!(
            send_timestamps("`24:00`", now),
            format!("<t:{}:t>", at(29, 0, 0))
        );
        // Not times: left as written.
        for text in [
            "`25:00`",
            "`12:60`",
            "`1:2`",
            "`12:00 `",
            "`code` and `x`",
            "`13:00 PM`",
        ] {
            assert_eq!(send_timestamps(text, now), text, "{text}");
        }
    }
}
