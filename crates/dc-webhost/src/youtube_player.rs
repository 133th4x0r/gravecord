//! The messages of YouTube's embedded player: what its own iframe API script (`www-widgetapi.js`) posts to the frame
//! and reads back, without that script. A message to the player is a JSON text; so is every answer.
//!
//! The player answers nothing until it heard `listening`, so that is posted until the first answer
//! ([`Command::Listen`]). From then on it reports by itself: `initialDelivery` once, `infoDelivery` for everything that
//! changes (the time about twice a second), `apiInfoDelivery` for the captions, and the events subscribed to
//! ([`EVENTS`]).

use serde_json::{Value, json};

/// The sites a player can come from: the second is where a refused embed is taken to
/// ([`crate::YoutubeEmbedPolicy::fix_blocked_embeds`]). Messages from anywhere else are not read.
pub const ORIGINS: [&str; 2] = [
    "https://www.youtube.com",
    "https://www.youtube-nocookie.com",
];

/// The events to subscribe to once the player answered.
pub const EVENTS: [&str; 6] = [
    "onReady",
    "onStateChange",
    "onAdStateChange",
    "onError",
    "onApiChange",
    "onAutoplayBlocked",
];

/// A caption track the player offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Its name in the player's list ("English", "English (auto-generated)").
    pub name: String,
    /// The track as the player described it, which is also how it is chosen.
    pub track: Value,
}

/// What one `infoDelivery` or `initialDelivery` says; a field it leaves out has not changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// The state of the video, not of an advertisement before it.
    pub state: Option<i64>,
    /// The time of what plays: during an advertisement, the advertisement's.
    pub position: Option<f64>,
    /// The length of the video, also while an advertisement plays.
    pub duration: Option<f64>,
    /// The length of what plays.
    pub playing_duration: Option<f64>,
    /// The share of what plays that is loaded, 0 to 1.
    pub loaded: Option<f64>,
    pub rate: Option<f64>,
    pub rates: Option<Vec<f64>>,
    /// The volume the player stands at, 0 to 100, and whether it is muted.
    pub volume: Option<f64>,
    pub muted: Option<bool>,
    pub live: Option<bool>,
}

/// What a message of the player says.
#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// The player's page asks to be listened to again.
    Asks,
    Ready,
    Info(Box<Info>),
    /// -1 unstarted, 0 over, 1 playing, 2 paused, 3 loading, 5 cued.
    State(i64),
    /// The same for an advertisement.
    AdState(i64),
    /// The caption tracks of what plays: none while an advertisement does.
    Captions(Vec<Track>),
    /// The browser did not let the video start by itself.
    AutoplayBlocked,
    /// 2, 5, 100, 101, 150 or 153: it cannot play here.
    Error(i64),
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn info(info: &Value) -> Info {
    let progress = &info["progressState"];
    Info {
        state: info["playerState"].as_i64(),
        position: number(&info["currentTime"]),
        duration: number(&info["duration"]),
        playing_duration: number(&progress["duration"]),
        loaded: number(&info["videoLoadedFraction"]),
        rate: number(&info["playbackRate"]),
        rates: info["availablePlaybackRates"]
            .as_array()
            .map(|rates| rates.iter().filter_map(number).collect()),
        volume: number(&info["volume"]),
        muted: info["muted"].as_bool(),
        live: info["videoData"]["isLive"].as_bool(),
    }
}

fn tracks(list: &Value) -> Vec<Track> {
    let Some(list) = list.as_array() else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|track| {
            let name = track["displayName"]
                .as_str()
                .or_else(|| track["languageName"].as_str())
                .or_else(|| track["languageCode"].as_str())?;
            track["languageCode"].as_str()?;
            Some(Track {
                name: name.to_owned(),
                track: track.clone(),
            })
        })
        .collect()
}

/// The site `origin` is, when it is one of the player's.
pub fn site(origin: &str) -> Option<&'static str> {
    ORIGINS.into_iter().find(|known| *known == origin)
}

/// What `data`, posted from `origin`, says. `None` for anything that is not the player's.
pub fn report(origin: &str, data: &Value) -> Option<Report> {
    site(origin)?;
    let parsed;
    let message = match data {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).ok()?;
            &parsed
        }
        other => other,
    };
    let said = &message["info"];
    Some(match message["event"].as_str()? {
        "readyToListen" => Report::Asks,
        "onReady" => Report::Ready,
        "initialDelivery" | "infoDelivery" => Report::Info(Box::new(info(said))),
        "apiInfoDelivery" => Report::Captions(tracks(&said["captions"]["tracklist"])),
        "onStateChange" => Report::State(said.as_i64()?),
        "onAdStateChange" => Report::AdState(said.as_i64()?),
        "onAutoplayBlocked" => Report::AutoplayBlocked,
        "onError" => Report::Error(
            said.as_i64()
                .or_else(|| said.as_str()?.parse().ok())
                .or_else(|| said["errorCode"].as_i64())?,
        ),
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Listen,
    Subscribe(&'static str),
    Play,
    Pause,
    /// To a second of the video, loading from there when it has to.
    Seek(f64),
    /// 0 to 100.
    Volume(u32),
    Mute,
    Unmute,
    Rate(f64),
    /// Shows a track, or none.
    Captions(Option<Value>),
}

impl Command {
    /// The message, as [`crate::WebHost::post`] takes it.
    pub fn message(&self) -> Value {
        let call = |func: &str, args: Value| json!({"event": "command", "func": func, "args": args});
        let mut message = match self {
            Command::Listen => json!({"event": "listening"}),
            Command::Subscribe(event) => call("addEventListener", json!([event])),
            Command::Play => call("playVideo", json!([])),
            Command::Pause => call("pauseVideo", json!([])),
            Command::Seek(to) => call("seekTo", json!([to, true])),
            Command::Volume(volume) => call("setVolume", json!([volume])),
            Command::Mute => call("mute", json!([])),
            Command::Unmute => call("unMute", json!([])),
            Command::Rate(rate) => call("setPlaybackRate", json!([rate])),
            Command::Captions(track) => call(
                "setOption",
                json!(["captions", "track", track.clone().unwrap_or(json!({}))]),
            ),
        };
        message["id"] = json!(1);
        message["channel"] = json!("widget");
        Value::String(message.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = ORIGINS[0];

    fn said(message: Value) -> Option<Report> {
        report(SITE, &Value::String(message.to_string()))
    }

    #[test]
    fn only_the_players_sites_are_heard() {
        let state = json!({"event": "onStateChange", "info": 1});
        let text = Value::String(state.to_string());
        for origin in ORIGINS {
            assert_eq!(report(origin, &text), Some(Report::State(1)));
            // A message that is not packed into a text reads the same.
            assert_eq!(report(origin, &state), Some(Report::State(1)));
        }
        for origin in [
            "",
            "null",
            "https://youtube.com",
            "http://www.youtube.com",
            "https://www.youtube.com.example.com",
            "https://discord.com",
        ] {
            assert_eq!(report(origin, &text), None, "{origin}");
        }
    }

    #[test]
    fn a_delivery_carries_only_what_changed() {
        // Recorded from a player in the middle of a video.
        let Some(Report::Info(info)) = said(json!({"event": "infoDelivery", "info": {
            "currentTime": 60.25, "videoLoadedFraction": 0.375, "playbackRate": 1.5,
            "progressState": {"allowSeeking": true, "current": 60.25, "duration": 213.061, "loaded": 80.0}
        }, "channel": "widget", "id": 1})) else {
            panic!("not read");
        };
        assert_eq!(
            *info,
            Info {
                position: Some(60.25),
                playing_duration: Some(213.061),
                loaded: Some(0.375),
                rate: Some(1.5),
                ..Info::default()
            }
        );
        // The share loaded is `null` right after a jump.
        let Some(Report::Info(info)) = said(json!({"event": "infoDelivery", "info": {
            "playerState": 3, "duration": 213.061, "videoLoadedFraction": null,
            "videoData": {"isLive": false}
        }})) else {
            panic!("not read");
        };
        assert_eq!(info.loaded, None);
        assert_eq!((info.state, info.live), (Some(3), Some(false)));
    }

    #[test]
    fn the_first_delivery_tells_the_speeds_and_the_volume() {
        let Some(Report::Info(info)) = said(json!({"event": "initialDelivery", "info": {
            "apiInterface": ["playVideo"], "muted": true, "volume": 100, "playerState": -1,
            "availablePlaybackRates": [0.25, 0.5, 1, 1.5, 2], "currentTime": 0, "duration": 0
        }})) else {
            panic!("not read");
        };
        assert_eq!(info.rates, Some(vec![0.25, 0.5, 1., 1.5, 2.]));
        assert_eq!((info.muted, info.volume), (Some(true), Some(100.)));
    }

    #[test]
    fn captions_keep_the_track_they_are_chosen_by() {
        let german = json!({"languageCode": "de-DE", "displayName": "German (Germany)", "kind": "", "vss_id": ".de-DE"});
        let Some(Report::Captions(tracks)) = said(json!({"event": "apiInfoDelivery", "info": {
            "namespaces": ["captions"],
            "captions": {"tracklist": [german, {"displayName": "no language"}]}
        }})) else {
            panic!("not read");
        };
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].name, "German (Germany)");
        assert_eq!(tracks[0].track, german);
        let none = json!({"event": "apiInfoDelivery", "info": {"namespaces": ["ad"]}});
        assert_eq!(said(none), Some(Report::Captions(Vec::new())));
    }

    #[test]
    fn the_events_are_told_apart() {
        for (event, info, report) in [
            ("onReady", Value::Null, Some(Report::Ready)),
            ("readyToListen", Value::Null, Some(Report::Asks)),
            ("onStateChange", json!(0), Some(Report::State(0))),
            ("onAdStateChange", json!(-1), Some(Report::AdState(-1))),
            ("onError", json!(150), Some(Report::Error(150))),
            ("onError", json!("153"), Some(Report::Error(153))),
            (
                "onAutoplayBlocked",
                Value::Null,
                Some(Report::AutoplayBlocked),
            ),
            ("onApiChange", Value::Null, None),
            ("alreadyInitialized", Value::Null, None),
            ("onStateChange", Value::Null, None),
        ] {
            assert_eq!(said(json!({"event": event, "info": info})), report, "{event}");
        }
        assert_eq!(report(SITE, &json!("not JSON")), None);
        assert_eq!(report(SITE, &json!(7)), None);
    }

    #[test]
    fn a_command_is_a_text_with_the_function_and_its_arguments() {
        let sent = |command: Command| -> Value {
            serde_json::from_str(command.message().as_str().expect("a text")).expect("JSON")
        };
        let call = |func: &str, args: Value| json!({"event": "command", "func": func, "args": args, "id": 1, "channel": "widget"});
        assert_eq!(
            sent(Command::Listen),
            json!({"event": "listening", "id": 1, "channel": "widget"})
        );
        let track = json!({"languageCode": "en"});
        for (command, message) in [
            (
                Command::Subscribe("onError"),
                call("addEventListener", json!(["onError"])),
            ),
            (Command::Play, call("playVideo", json!([]))),
            (Command::Pause, call("pauseVideo", json!([]))),
            (Command::Seek(12.5), call("seekTo", json!([12.5, true]))),
            (Command::Volume(40), call("setVolume", json!([40]))),
            (Command::Mute, call("mute", json!([]))),
            (Command::Unmute, call("unMute", json!([]))),
            (Command::Rate(1.5), call("setPlaybackRate", json!([1.5]))),
            (
                Command::Captions(Some(track.clone())),
                call("setOption", json!(["captions", "track", track])),
            ),
            (
                Command::Captions(None),
                call("setOption", json!(["captions", "track", {}])),
            ),
        ] {
            assert_eq!(sent(command), message);
        }
    }
}
