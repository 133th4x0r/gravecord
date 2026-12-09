//! The clip editor's rules, apart from any drawing: the crop range, the time of a pointer position, the clock text, the
//! ruler's notches and what an edit writes into the clip's document. Module 923904 (the editor's provider: initial
//! state, `setCropStart`, `setCropEnd`, `getEditedClip`), module 423699 (the timeline `e5`, the ruler `eY`, the clock
//! `e0`) and module 489496 (`Yy` writes the document, `VO` exports).
use dc_clips::ClipMetadata;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The crop range may not shrink below this many seconds: `setCropStart` clamps to `end - 1` and `setCropEnd` to
/// `start + 1` (module 923904). The handles' `aria-valuemax` text says 0.1, but the stored state never gets closer
/// than this.
pub(super) const MIN_GAP_S: f64 = 1.0;

/// `lodash.clamp`.
fn clamp(value: f64, lower: f64, upper: f64) -> f64 {
    value.max(lower).min(upper)
}

/// The editor's crop and playhead state, all in seconds (module 923904: `cropStart`, `cropEnd`, `duration`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct Crop {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
}

impl Crop {
    /// The initial state from a clip's `editMetadata`: `start` 0 and `end` 0 mean the whole clip. Returns the crop and
    /// the playhead. Module 923904 seeks to `initialCurrentTime` (the crop start of a cropped clip, the middle of an
    /// uncropped one) when the video's metadata loads, and the player (module 423699 `onLoadedData`) seeks to
    /// `cropStart` once its first picture has loaded, which comes after it; the playhead settles on the range's start.
    pub(super) fn initial(meta: &ClipMetadata, duration: f64) -> (Self, f64) {
        let edit = meta.edit_metadata.as_ref();
        let start = edit
            .and_then(|edit| edit.get("start"))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let end = edit
            .and_then(|edit| edit.get("end"))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let crop = Self {
            start,
            end: if end == 0. { duration } else { end },
            duration,
        };
        (crop, start)
    }

    /// `setCropStart`: clamped to `[0, end - 1]`. Returns the start that was set (the playhead goes there).
    pub(super) fn set_start(&mut self, seconds: f64) -> f64 {
        let upper = (self.end - MIN_GAP_S).max(0.);
        self.start = clamp(seconds, 0., upper);
        self.start
    }

    /// `setCropEnd`: clamped to `[start + 1, duration]`.
    pub(super) fn set_end(&mut self, seconds: f64) -> f64 {
        let lower = (self.start + MIN_GAP_S).min(self.duration);
        self.end = clamp(seconds, lower, self.duration);
        self.end
    }

    pub(super) fn length(&self) -> f64 {
        self.end - self.start
    }

    /// Whether the range is narrower than the clip (`isCropped`).
    #[cfg(test)]
    pub(super) fn is_cropped(&self) -> bool {
        self.start != 0. || self.end != self.duration
    }

    /// The playhead kept inside the range (`F`: `seek(clamp(n, cropStart, cropEnd))`).
    pub(super) fn keep_inside(&self, seconds: f64) -> f64 {
        clamp(seconds, self.start, self.end)
    }
}

/// The time under a pointer at `x` over a timeline from `left` of width `width`: `clamp(x, left, right) - left` as a
/// fraction of the duration (module 423699 `F`).
pub(super) fn time_at(x: f32, left: f32, width: f32, duration: f64) -> f64 {
    if width <= 0. {
        return 0.;
    }
    let along = (x.clamp(left, left + width) - left) / width;
    clamp(f64::from(along) * duration, 0., duration)
}

/// The share of the timeline's width a time is at, 0 to 1 (`left: ${start / duration * 100}%`).
pub(super) fn fraction(seconds: f64, duration: f64) -> f32 {
    if duration <= 0. {
        0.
    } else {
        (seconds / duration).clamp(0., 1.) as f32
    }
}

/// One arrow press or one nudge of a crop handle (`O` in module 423699): a thirtieth of the clip, a tenth of that with
/// Shift.
pub(super) fn key_step(duration: f64, shift: bool) -> f64 {
    let step = duration / 30.;
    if shift { step / 10. } else { step }
}

/// The clock's text, `mm:ss.cc` (module 423699 `e0`: rounded to hundredths, negatives and tiny values are zero).
pub(super) fn clock(seconds: f64) -> String {
    // Whole hundredths first: dividing a rounded float back down drops a hundredth (5.68 reads as 5.67).
    let total = (100. * seconds.max(0.)).round() as u64;
    let (minutes, secs, hundredths) = (total / 6000, total / 100 % 60, total % 100);
    format!("{minutes:02}:{secs:02}.{hundredths:02}")
}

/// The ruler under the clock (`eY`): the long notches with their labels and the short ones between them, each as a time
/// in seconds and a position in percent.
#[derive(Debug, PartialEq)]
pub(super) struct Notches {
    pub long: Vec<(f64, f64)>,
    pub short: Vec<f64>,
}

pub(super) fn notches(length: f64) -> Notches {
    if length <= 0. {
        return Notches {
            long: Vec::new(),
            short: Vec::new(),
        };
    }
    let rough = length / 6.;
    let step: f64 = if rough <= 1. {
        1.
    } else if rough <= 2. {
        2.
    } else if rough <= 5. {
        5.
    } else if rough <= 10. {
        10.
    } else if rough <= 15. {
        15.
    } else if rough <= 20. {
        20.
    } else if rough <= 30. {
        30.
    } else {
        10. * (rough / 10.).round()
    };
    let mut long = Vec::new();
    let mut time = 0.;
    while time <= length {
        long.push((time, time / length * 100.));
        time += step;
    }
    if long.last().is_none_or(|(time, _)| *time < length - 2.) {
        long.push((length, 100.));
    }
    let mut short = Vec::new();
    let sub = step / 5.;
    let mut time = sub;
    while time < length {
        if !long.iter().any(|(at, _)| (at - time).abs() < 0.01) {
            short.push(time / length * 100.);
        }
        time += sub;
    }
    Notches { long, short }
}

/// Extracts the user ID from a per-user voice track name (`"{userId}:voice"`).
pub(super) fn voice_track_user_id(name: &str) -> Option<&str> {
    let uid = name.strip_suffix(":voice")?;
    (!uid.is_empty() && uid != "0" && uid.bytes().all(|b| b.is_ascii_digit())).then_some(uid)
}

/// The document an edit stores: the title, the range, the three audio switches, per-user muted IDs
/// and the crop preset, in the clip's `editMetadata` (module 923904 `getEditedClip` and the unmount effect).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct Edit {
    pub name: Option<String>,
    pub crop: Crop,
    pub application_audio: bool,
    pub voice_audio: bool,
    pub soundboard_audio: bool,
    pub muted_users: BTreeSet<String>,
}

impl Edit {
    /// The initial edit of a clip: its stored title, range and switches (all on when there is no `editMetadata`).
    pub(super) fn of(meta: &ClipMetadata, duration: f64) -> (Self, f64) {
        let (crop, playhead) = Crop::initial(meta, duration);
        let flag = |name: &str| {
            meta.edit_metadata
                .as_ref()
                .and_then(|edit| edit.get(name))
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };
        let muted_users: BTreeSet<String> = meta
            .edit_metadata
            .as_ref()
            .and_then(|edit| edit.get("mutedUsers"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        (
            Self {
                name: meta.name.clone(),
                crop,
                application_audio: flag("applicationAudio"),
                voice_audio: flag("voiceAudio"),
                soundboard_audio: flag("soundboardAudio"),
                muted_users,
            },
            playhead,
        )
    }

    /// `editMetadata` as the official writes it (`start`, `end`, three audio flags, `crop: {preset}`,
    /// plus `mutedUsers` when individual voice participants are muted).
    pub(super) fn edit_metadata(&self, preset: &str) -> Value {
        let mut obj = json!({
            "start": self.crop.start,
            "end": self.crop.end,
            "applicationAudio": self.application_audio,
            "voiceAudio": self.voice_audio,
            "soundboardAudio": self.soundboard_audio,
            "crop": {"preset": preset},
        });
        if !self.muted_users.is_empty()
            && let Some(map) = obj.as_object_mut()
        {
            let muted: Vec<String> = self.muted_users.iter().cloned().collect();
            map.insert("mutedUsers".to_owned(), json!(muted));
        }
        obj
    }

    /// The clip's document with this edit in it; everything else is kept as it was. An empty title is no title.
    pub(super) fn apply(
        &self,
        meta: &ClipMetadata,
        preset: &str,
        thumbnail: Option<String>,
    ) -> ClipMetadata {
        let mut out = meta.clone();
        out.name = self.name.clone().filter(|name| !name.is_empty());
        out.edit_metadata = Some(self.edit_metadata(preset));
        if let Some(thumbnail) = thumbnail {
            out.thumbnail = thumbnail;
        }
        out
    }

    /// Whether an audio track with `name` (`"application"`, `"voice"`, `"{userId}:voice"`, `"soundboard"`)
    /// is kept for playback and export under the current switches.
    pub(super) fn keeps_track(&self, name: &str) -> bool {
        if let Some(uid) = voice_track_user_id(name) {
            return self.voice_audio && !self.muted_users.contains(uid);
        }
        match name {
            "application" => self.application_audio,
            "soundboard" => self.soundboard_audio,
            other if other.contains("voice") => self.voice_audio,
            _ => self.application_audio,
        }
    }

    /// The legacy static audio track list (used when track names have not been inspected yet).
    #[cfg(test)]
    pub(super) fn kept_tracks(&self) -> Vec<&'static str> {
        let mut kept = Vec::new();
        if self.application_audio {
            kept.push("application");
        }
        if self.voice_audio {
            kept.push("voice");
        }
        kept
    }

    /// Whether the edit differs from what the document already holds (so closing an untouched editor writes nothing).
    pub(super) fn differs_from(&self, meta: &ClipMetadata, preset: &str) -> bool {
        let stored = meta.name.clone().filter(|name| !name.is_empty());
        let wanted = self.name.clone().filter(|name| !name.is_empty());
        let edits_differ = match meta.edit_metadata.as_ref() {
            Some(held) => held != &self.edit_metadata(preset),
            // A clip that was never edited holds no `editMetadata`: the whole range with every track on is no change.
            None => {
                self.crop.start != 0.
                    || self.crop.end != self.crop.duration
                    || !(self.application_audio && self.voice_audio && self.soundboard_audio)
                    || !self.muted_users.is_empty()
            }
        };
        stored != wanted || edits_differ
    }
}

/// Evaluates who is actively speaking at `position_secs` inside `meta` (port of official module `376595`),
/// respecting the master `voice_audio` toggle and per-user `muted_users`.
pub(super) fn active_speakers_at(
    meta: &ClipMetadata,
    position_secs: f64,
    voice_audio: bool,
    muted_users: &BTreeSet<String>,
) -> Vec<String> {
    if !voice_audio || meta.timeline.is_empty() {
        return Vec::new();
    }
    let clip_end_ms = meta
        .decision
        .as_ref()
        .and_then(|d| d.get("timestamp"))
        .and_then(Value::as_u64)
        .unwrap_or(meta.created_at);
    let clip_start_ms = clip_end_ms.saturating_sub(meta.length);
    let playhead_ms =
        clip_start_ms.saturating_add((position_secs.max(0.0) * 1000.0).round() as u64);

    let mut active: Vec<String> = Vec::new();
    for entry in &meta.timeline {
        let Some(ts) = entry.get("timestamp").and_then(Value::as_u64) else {
            continue;
        };
        if ts > playhead_ms {
            continue;
        }
        let Some(signal) = entry.get("signal") else {
            continue;
        };
        if signal.get("type").and_then(Value::as_str) != Some("speaking") {
            continue;
        }
        let Some(uid) = signal
            .get("userId")
            .and_then(|v| v.as_str().map(str::to_owned).or_else(|| v.as_u64().map(|n| n.to_string())))
        else {
            continue;
        };
        let speaking = signal
            .get("speakingFlags")
            .and_then(Value::as_u64)
            .is_some_and(|flags| (flags & 1) != 0);
        if speaking {
            if !active.contains(&uid) {
                active.push(uid);
            }
        } else {
            active.retain(|id| id != &uid);
        }
    }
    active.retain(|uid| !muted_users.contains(uid));
    active
}

/// Builds the official Discord `ClipUploadMeta` (`title`, `application_id`, `clip_created_at`,
/// `clip_participant_ids`, `clip_events_timeline`) for sharing a clip (module `762555.lz`).
pub(super) fn build_clip_upload_meta(
    meta: &ClipMetadata,
    title: &str,
    start_ms: u64,
    end_ms: u64,
    voice_audio: bool,
    muted_users: &BTreeSet<String>,
) -> crate::net::ClipUploadMeta {
    let created_at_iso = chrono::DateTime::from_timestamp_millis(meta.created_at as i64)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default();
    let participant_ids: Vec<String> = meta
        .users
        .iter()
        .filter(|uid| !muted_users.contains(*uid))
        .take(100)
        .cloned()
        .collect();
    let clip_end_ms = meta
        .decision
        .as_ref()
        .and_then(|d| d.get("timestamp"))
        .and_then(Value::as_u64)
        .unwrap_or(meta.created_at);
    let clip_start_ms = clip_end_ms.saturating_sub(meta.length);
    let win_start = clip_start_ms.saturating_add(start_ms);
    let win_end = clip_start_ms.saturating_add(end_ms.max(start_ms));
    let mut events_timeline = Vec::new();
    for entry in &meta.timeline {
        let Some(ts) = entry.get("timestamp").and_then(Value::as_u64) else {
            continue;
        };
        if ts < win_start || ts > win_end {
            continue;
        }
        let signal = entry.get("signal");
        let sig_type = signal.and_then(|s| s.get("type")).and_then(Value::as_str);
        if sig_type == Some("speaking") {
            if !voice_audio {
                continue;
            }
            if let Some(uid) = signal.and_then(|s| s.get("userId")).and_then(Value::as_str)
                && muted_users.contains(uid)
            {
                continue;
            }
        }
        events_timeline.push(entry.clone());
    }
    crate::net::ClipUploadMeta {
        title: (!title.is_empty()).then(|| title.to_owned()),
        application_id: meta.application_id.clone(),
        created_at_iso: (!created_at_iso.is_empty()).then_some(created_at_iso),
        participant_ids,
        events_timeline: (!events_timeline.is_empty()).then_some(events_timeline),
    }
}

/// Badge text shown on auto-clipped cards in the gallery (`"Shouting"`, `"LOL"`, or `"Auto"`).
pub(super) fn auto_clip_badge(meta: &ClipMetadata) -> Option<&'static str> {
    if meta.clip_method != "auto" {
        return None;
    }
    match meta
        .decision
        .as_ref()
        .and_then(|d| d.get("signal"))
        .and_then(|s| s.get("type"))
        .and_then(Value::as_str)
    {
        Some("shouting") => Some("Shouting"),
        Some("laughter") => Some("LOL"),
        _ => Some("Auto"),
    }
}

/// Clickable audio event markers `(seconds, label)` for the editor timeline, deduplicated within 3% of clip length.
pub(super) fn audio_event_markers(meta: &ClipMetadata, duration_secs: f64) -> Vec<(f64, &'static str)> {
    if duration_secs <= 0.0 {
        return Vec::new();
    }
    let clip_end_ms = meta
        .decision
        .as_ref()
        .and_then(|d| d.get("timestamp"))
        .and_then(Value::as_u64)
        .unwrap_or(meta.created_at);
    let clip_start_ms = clip_end_ms.saturating_sub(meta.length);

    let mut raw: Vec<(f64, &'static str)> = Vec::new();
    if let Some(events) = meta.audio_events.as_ref() {
        for ev in events {
            let label = match ev.get("type").and_then(Value::as_str) {
                Some("shouting") => "Shouting",
                Some("laughter") => "LOL",
                _ => "Highlight",
            };
            let secs = if let Some(offset_ms) = ev.get("offsetMs").and_then(Value::as_u64) {
                offset_ms as f64 / 1000.0
            } else if let Some(ts) = ev.get("timestamp").and_then(Value::as_u64) {
                ts.saturating_sub(clip_start_ms) as f64 / 1000.0
            } else {
                continue;
            };
            if secs >= 0.0 && secs <= duration_secs {
                raw.push((secs, label));
            }
        }
    }
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let min_gap = duration_secs * 0.03;
    let mut deduped: Vec<(f64, &'static str)> = Vec::new();
    for marker in raw {
        if deduped
            .last()
            .is_none_or(|prev| marker.0 - prev.0 >= min_gap)
        {
            deduped.push(marker);
        }
    }
    deduped
}

/// The title of a clip (module 132319 `l`): its own name; else the description of the game event that made it; else
/// the activity's details; else `Clip from {time}` with the time as `Mon D, H:MM AM` (`YMk5qU`).
pub(super) fn title(meta: &ClipMetadata) -> String {
    use chrono::TimeZone;
    if let Some(name) = meta.name.as_deref().filter(|name| !name.is_empty()) {
        return name.to_owned();
    }
    let signal = meta
        .decision
        .as_ref()
        .and_then(|decision| decision.get("signal"));
    if signal
        .and_then(|signal| signal.get("type"))
        .and_then(Value::as_str)
        == Some("game_event")
        && let Some(text) = signal
            .and_then(|signal| signal.get("description"))
            .and_then(Value::as_str)
    {
        return text.to_owned();
    }
    if let Some(details) = meta
        .activity
        .as_ref()
        .and_then(|activity| activity.get("details"))
        .and_then(Value::as_str)
        .filter(|details| !details.is_empty())
    {
        return details.to_owned();
    }
    let when = chrono::Local
        .timestamp_millis_opt(meta.created_at as i64)
        .single()
        .map(|when| when.format("%b %-d, %-I:%M %p").to_string())
        .unwrap_or_default();
    format!("Clip from {when}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> ClipMetadata {
        ClipMetadata::new_manual("id".into(), 1_700_000_000_000, "Game".into(), vec![])
    }

    #[test]
    fn handles_keep_a_second_between_them_and_stay_inside_the_clip() {
        let mut crop = Crop {
            start: 0.,
            end: 20.,
            duration: 20.,
        };
        assert_eq!(crop.set_start(25.), 19.);
        assert_eq!(crop.set_start(-3.), 0.);
        assert_eq!(crop.set_end(-1.), 1.);
        assert_eq!(crop.set_end(99.), 20.);
        crop.set_start(5.);
        assert_eq!(crop.set_end(5.4), 6.);
        assert_eq!(crop.length(), 1.);
        assert!(crop.is_cropped());
        assert_eq!(crop.keep_inside(0.), 5.);
        assert_eq!(crop.keep_inside(9.), 6.);
    }

    #[test]
    fn a_pointer_maps_to_a_time_and_stops_at_the_ends() {
        assert_eq!(time_at(150., 100., 200., 60.), 15.);
        assert_eq!(time_at(0., 100., 200., 60.), 0.);
        assert_eq!(time_at(900., 100., 200., 60.), 60.);
        assert_eq!(time_at(5., 5., 0., 60.), 0.);
        assert!((fraction(15., 60.) - 0.25).abs() < 1e-6);
        assert_eq!(fraction(5., 0.), 0.);
    }

    #[test]
    fn arrow_steps_are_a_thirtieth_and_a_three_hundredth() {
        assert!((key_step(30., false) - 1.).abs() < 1e-9);
        assert!((key_step(30., true) - 0.1).abs() < 1e-9);
    }

    #[test]
    fn the_clock_reads_minutes_seconds_and_hundredths() {
        assert_eq!(clock(0.), "00:00.00");
        assert_eq!(clock(-4.), "00:00.00");
        assert_eq!(clock(5.678), "00:05.68");
        assert_eq!(clock(75.5), "01:15.50");
        assert_eq!(clock(0.004), "00:00.00");
    }

    #[test]
    fn the_ruler_picks_a_step_for_the_length() {
        let thirty = notches(30.);
        assert_eq!(thirty.long.first(), Some(&(0., 0.)));
        assert_eq!(thirty.long.get(1).map(|n| n.0), Some(5.));
        assert_eq!(thirty.long.last(), Some(&(30., 100.)));
        // Four short notches between two long ones.
        assert_eq!(
            thirty
                .short
                .iter()
                .filter(|p| **p > 0. && **p < 100. / 6.)
                .count(),
            4
        );
        let long = notches(120.);
        assert_eq!(long.long.get(1).map(|n| n.0), Some(20.));
        assert!(notches(0.).long.is_empty());
        // A length just past a step gets its own closing notch.
        let last = notches(33.).long.last().copied();
        assert_eq!(last, Some((33., 100.)));
    }

    #[test]
    fn a_clip_opens_at_the_start_of_its_range() {
        let (crop, playhead) = Crop::initial(&meta(), 40.);
        assert_eq!((crop.start, crop.end, playhead), (0., 40., 0.));
        let mut cropped = meta();
        cropped.edit_metadata = Some(json!({"start": 4.5, "end": 12.0}));
        let (crop, playhead) = Crop::initial(&cropped, 40.);
        assert_eq!((crop.start, crop.end, playhead), (4.5, 12., 4.5));
        // An end equal to the length with a zero start is the whole clip, which also opens at its start.
        let mut whole = meta();
        whole.edit_metadata = Some(json!({"start": 0.0, "end": 40.0}));
        assert_eq!(Crop::initial(&whole, 40.).1, 0.);
    }

    #[test]
    fn an_edit_is_written_as_the_official_document_and_nothing_else_changes() {
        let mut original = meta();
        original.thumbnail = "data:image/jpeg;base64,AAAA".into();
        original.length = 40_000;
        let (mut edit, _) = Edit::of(&original, 40.);
        assert!(!edit.differs_from(&original, "original") || original.edit_metadata.is_none());
        edit.name = Some("Ace".into());
        edit.crop.set_start(3.);
        edit.crop.set_end(11.5);
        edit.voice_audio = false;
        let written = edit.apply(&original, "original", None);
        assert_eq!(written.name.as_deref(), Some("Ace"));
        assert_eq!(written.thumbnail, original.thumbnail);
        assert_eq!(written.id, original.id);
        assert_eq!(
            written.edit_metadata,
            Some(json!({
                "start": 3.0, "end": 11.5, "applicationAudio": true, "voiceAudio": false,
                "soundboardAudio": true, "crop": {"preset": "original"}
            }))
        );
        // Written and read back, the edit is the same and an untouched reopen writes nothing.
        let text = written.to_json();
        let back = ClipMetadata::parse(text.as_bytes()).unwrap();
        let (again, playhead) = Edit::of(&back, 40.);
        assert_eq!(again, edit);
        assert_eq!(playhead, 3.);
        assert!(!again.differs_from(&back, "original"));
        assert_eq!(edit.kept_tracks(), vec!["application"]);
    }

    #[test]
    fn an_empty_title_clears_the_name() {
        let mut named = meta();
        named.name = Some("Old".into());
        let (mut edit, _) = Edit::of(&named, 10.);
        edit.name = Some(String::new());
        assert_eq!(edit.apply(&named, "original", None).name, None);
    }

    #[test]
    fn a_clip_without_a_name_is_titled_by_its_date() {
        assert!(title(&meta()).starts_with("Clip from "));
        let mut named = meta();
        named.name = Some("Ace".into());
        assert_eq!(title(&named), "Ace");
        let mut detailed = meta();
        detailed.activity = Some(json!({"details": "Round 3"}));
        assert_eq!(title(&detailed), "Round 3");
    }

    #[test]
    fn closing_a_clip_that_was_never_edited_writes_nothing() {
        let original = meta();
        let (mut edit, _) = Edit::of(&original, 12.);
        assert!(!edit.differs_from(&original, "original"));
        edit.crop.set_start(2.);
        assert!(edit.differs_from(&original, "original"));
        let (mut muted, _) = Edit::of(&original, 12.);
        muted.voice_audio = false;
        assert!(muted.differs_from(&original, "original"));
    }

    #[test]
    fn per_user_mute_filters_tracks_and_speaking_overlay() {
        let mut m = meta();
        m.length = 10_000;
        m.users = vec!["111".into(), "222".into()];
        m.decision = Some(json!({"signal": {"type": "manual"}, "timestamp": 20_000}));
        m.timeline = vec![
            json!({"timestamp": 11_000, "signal": {"type": "speaking", "userId": "111", "speakingFlags": 1}}),
            json!({"timestamp": 12_000, "signal": {"type": "speaking", "userId": "222", "speakingFlags": 1}}),
            json!({"timestamp": 15_000, "signal": {"type": "speaking", "userId": "111", "speakingFlags": 0}}),
        ];
        let (mut edit, _) = Edit::of(&m, 10.);
        assert!(edit.keeps_track("111:voice"));
        assert!(edit.keeps_track("222:voice"));
        assert_eq!(
            active_speakers_at(&m, 3.0, true, &edit.muted_users),
            vec!["111", "222"]
        );
        assert_eq!(
            active_speakers_at(&m, 6.0, true, &edit.muted_users),
            vec!["222"]
        );

        edit.muted_users.insert("222".into());
        assert!(!edit.keeps_track("222:voice"));
        assert!(edit.keeps_track("111:voice"));
        assert_eq!(
            active_speakers_at(&m, 3.0, true, &edit.muted_users),
            vec!["111"]
        );
        assert!(active_speakers_at(&m, 3.0, false, &edit.muted_users).is_empty());

        let upload = build_clip_upload_meta(&m, "Clutch", 0, 10_000, true, &edit.muted_users);
        assert_eq!(upload.title.as_deref(), Some("Clutch"));
        assert_eq!(upload.participant_ids, vec!["111"]);
        assert_eq!(upload.events_timeline.as_ref().map(Vec::len), Some(2));
    }

    #[test]
    fn audio_event_markers_dedup_within_three_percent() {
        let mut m = meta();
        m.length = 100_000;
        m.audio_events = Some(vec![
            json!({"type": "shouting", "offsetMs": 10_000}),
            json!({"type": "shouting", "offsetMs": 12_000}),
            json!({"type": "laughter", "offsetMs": 50_000}),
        ]);
        let markers = audio_event_markers(&m, 100.0);
        assert_eq!(markers, vec![(10.0, "Shouting"), (50.0, "LOL")]);
    }
}
