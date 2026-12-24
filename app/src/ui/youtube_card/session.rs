//! One playing of a video: what YouTube's player reported last and what it was asked to do. Nothing here draws or
//! sends; `play.rs` carries the reports in and the commands out.

use super::preview::{self, Board, Over};
use dc_webhost::youtube_player::{Command, Details, EVENTS, Info, Report, Track};
use std::time::{Duration, Instant};

/// `listening` is posted this often until the player answers, as YouTube's own script does.
const ASK_EVERY: Duration = Duration::from_millis(250);
/// A player that has not said a word for this long is not going to.
const ANSWER: Duration = Duration::from_secs(30);
/// The place a jump goes to is shown until the player reports one this near to it, or for this long.
const ARRIVED: f64 = 1.5;
const JUMP_TIME: Duration = Duration::from_secs(3);
/// The end counts once nothing follows it for this long: a playlist goes on, an advertisement can follow.
const OVER_AFTER: Duration = Duration::from_millis(900);
/// The player reports its time about twice a second; between two reports it runs on for at most this long.
const RUNS_ON: f64 = 1.5;
/// The line moves in steps of this share of its length, so that a second of a long video does not redraw it.
const STEPS: f64 = 1024.;

const PLAYING: i64 = 1;
const PAUSED: i64 = 2;
const LOADING: i64 = 3;

/// An advertisement: the time the player reports is the advertisement's own, and it takes no jump.
#[derive(Clone, Copy, Debug, Default)]
struct Ad {
    state: i64,
    position: f64,
    duration: f64,
}

/// How a playing ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    Over,
    /// YouTube's error number.
    Refused(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Clock {
    /// Whole seconds; the length is `None` until the player told it.
    Time { at: u64, of: Option<u64> },
    Ad { at: u64, of: u64 },
    Live,
}

/// The line under the video: the share played and the share loaded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub played: f64,
    pub loaded: f64,
}

/// What the control row shows. Two equal ones draw the same.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    pub playing: bool,
    pub clock: Clock,
    /// Only where the player can jump: not while an advertisement plays, nor in a live stream.
    pub line: Option<Line>,
    /// The speed, when the player offers more than one.
    pub speed: Option<f64>,
    /// Whether captions show, when the video has any.
    pub captions: Option<bool>,
}

pub(super) struct Session {
    /// Never heard: the player is muted and is not told otherwise.
    silent: bool,
    /// The site the player answered from; messages go to it alone.
    site: Option<&'static str>,
    asked: Option<Instant>,
    /// Since when it is asked without an answer.
    waits: Option<Instant>,
    ready: bool,
    /// Commands not sent yet.
    out: Vec<Command>,
    state: i64,
    /// Play or Pause was pressed and the player has not said so yet.
    wish: Option<bool>,
    ad: Option<Ad>,
    position: f64,
    reported: Option<Instant>,
    duration: f64,
    loaded: f64,
    live: bool,
    jump: Option<(f64, Instant)>,
    drag: Option<f64>,
    rate: f64,
    rates: Vec<f64>,
    tracks: Vec<Track>,
    track: Option<Track>,
    /// What our script in the player's page said last, and the pictures of the video's moments it told of.
    details: Details,
    board: Option<Board>,
    /// The volume sent last, and whether the player is muted.
    volume: Option<u32>,
    muted: bool,
    /// The volume and mute the player reports.
    heard: (Option<f64>, Option<bool>),
    over: Option<Instant>,
    error: Option<i64>,
}

impl Session {
    /// `muted` says how the player's address starts it.
    pub(super) fn new(silent: bool, muted: bool) -> Self {
        Self {
            silent,
            site: None,
            asked: None,
            waits: None,
            ready: false,
            out: Vec::new(),
            state: -1,
            wish: None,
            ad: None,
            position: 0.,
            reported: None,
            duration: 0.,
            loaded: 0.,
            live: false,
            jump: None,
            drag: None,
            rate: 1.,
            rates: Vec::new(),
            tracks: Vec::new(),
            track: None,
            details: Details::default(),
            board: None,
            volume: None,
            muted: muted || silent,
            heard: (None, None),
            over: None,
            error: None,
        }
    }

    pub(super) fn hear(&mut self, site: &'static str, report: Report, now: Instant) {
        // Our script speaks before the player was heard, and says nothing of whether that listens.
        if let Report::Details(details) = report {
            if details.board != self.details.board {
                self.board = details.board.as_deref().and_then(Board::read);
            }
            self.details = *details;
            return;
        }
        if report == Report::Asks {
            // Another page of the player is there: it knows nothing of what the last one was told.
            self.site = None;
            self.asked = None;
            self.waits = None;
            self.ready = false;
            self.volume = None;
            self.tracks.clear();
            self.details = Details::default();
            self.board = None;
            return;
        }
        if self.site != Some(site) {
            self.site = Some(site);
            self.waits = None;
            let events = EVENTS.into_iter().map(Command::Subscribe);
            self.out.splice(0..0, events);
        }
        match report {
            Report::Asks | Report::Details(_) => {}
            Report::Ready => self.ready = true,
            Report::Info(info) => {
                self.ready = true;
                self.learn(*info, now);
            }
            Report::State(state) => self.enter(state, now),
            Report::AdState(state) => {
                self.wish = None;
                self.over = None;
                let ad = self.ad.get_or_insert_default();
                if state < 0 {
                    *ad = Ad::default();
                }
                ad.state = state;
            }
            Report::Captions(tracks) => {
                if tracks != self.tracks {
                    // The player may start with captions of its own choice, and forgets ours over an advertisement.
                    if !tracks.is_empty() {
                        let track = self.track.as_ref().map(|track| track.track.clone());
                        self.out.push(Command::Captions(track));
                    }
                    self.tracks = tracks;
                }
            }
            Report::AutoplayBlocked => self.wish = Some(false),
            Report::Error(error) => self.error = Some(error),
        }
    }

    /// The video itself is in `state`, so no advertisement plays.
    fn enter(&mut self, state: i64, now: Instant) {
        if state != self.state {
            // The time runs on from here only while the video plays.
            self.position = self.reported_position(now);
            self.reported = Some(now);
            self.wish = None;
        }
        self.state = state;
        if state >= 0 {
            self.ad = None;
        }
        self.over = (state == 0).then(|| self.over.unwrap_or(now));
    }

    fn learn(&mut self, info: Info, now: Instant) {
        if let Some(state) = info.state {
            self.enter(state, now);
        }
        if let Some(live) = info.live {
            self.live = live;
        }
        if let Some(duration) = info.duration.filter(|duration| *duration > 0.) {
            self.duration = duration;
        }
        if let Some(rates) = info.rates {
            self.rates = rates;
        }
        if info.volume.is_some() || info.muted.is_some() {
            self.heard = (info.volume, info.muted);
        }
        if let Some(ad) = &mut self.ad {
            ad.position = info.position.unwrap_or(ad.position);
            ad.duration = info.playing_duration.unwrap_or(ad.duration);
            return;
        }
        // The first report before an advertisement carries its length already.
        let other = info
            .playing_duration
            .is_some_and(|playing| !self.live && (playing - self.duration).abs() > 2.);
        if other {
            return;
        }
        if let Some(rate) = info.rate {
            self.rate = rate;
        }
        if let Some(loaded) = info.loaded {
            self.loaded = loaded.clamp(0., 1.);
        }
        if let Some(position) = info.position {
            self.position = position;
            self.reported = Some(now);
            if self
                .jump
                .is_some_and(|(to, at)| (position - to).abs() < ARRIVED || now - at > JUMP_TIME)
            {
                self.jump = None;
            }
        }
    }

    fn reported_position(&self, now: Instant) -> f64 {
        let ran = self
            .reported
            .filter(|_| self.state == PLAYING)
            .map_or(0., |at| (now - at).as_secs_f64().min(RUNS_ON) * self.rate);
        let position = self.position + ran;
        if self.duration > 0. {
            position.min(self.duration)
        } else {
            position
        }
    }

    /// The second the video stands at, or is about to.
    pub(super) fn position(&self, now: Instant) -> f64 {
        self.drag
            .or_else(|| self.jump.map(|(to, _)| to))
            .unwrap_or_else(|| self.reported_position(now))
    }

    /// The length of the video, once the player told it.
    pub(super) fn length(&self) -> Option<f64> {
        (self.duration > 0. && !self.live).then_some(self.duration)
    }

    /// Whether something plays or is about to: what the button shows and turns round.
    pub(super) fn playing(&self) -> bool {
        self.wish.unwrap_or(match &self.ad {
            Some(ad) => ad.state != PAUSED,
            // Unstarted is the moment before it plays.
            None => matches!(self.state, -1 | PLAYING | LOADING),
        })
    }

    /// Whether the player said that something plays (and is heard).
    pub(super) fn sounds(&self) -> bool {
        match &self.ad {
            Some(ad) => ad.state == PLAYING,
            None => self.state == PLAYING,
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.ready
    }

    pub(super) fn site(&self) -> Option<&'static str> {
        self.site
    }

    pub(super) fn look(&self, now: Instant) -> Look {
        let whole = |seconds: f64| seconds.max(0.) as u64;
        let clock = match &self.ad {
            Some(ad) => Clock::Ad {
                at: whole(ad.position),
                of: whole(ad.duration),
            },
            None if self.live => Clock::Live,
            None => Clock::Time {
                at: whole(self.position(now)),
                of: self.length().map(whole),
            },
        };
        let step = |share: f64| (share.clamp(0., 1.) * STEPS).round() / STEPS;
        let line = self
            .length()
            .filter(|_| self.ad.is_none())
            .map(|length| Line {
                played: step(self.position(now) / length),
                loaded: step(self.loaded),
            });
        let own = self.ad.is_none() && self.ready;
        Look {
            playing: self.playing(),
            clock,
            line,
            speed: (own && !self.live && self.rates.len() > 1).then_some(self.rate),
            captions: (own && !self.tracks.is_empty()).then_some(self.track.is_some()),
        }
    }

    pub(super) fn set_playing(&mut self, playing: bool) {
        self.wish = Some(playing);
        self.out.push(if playing {
            Command::Play
        } else {
            Command::Pause
        });
    }

    /// What shows over the line for the pointer at `share` of it; `None` where there is no line.
    pub(super) fn peek(&self, share: f64, over: Over) -> Option<serde_json::Value> {
        let length = self.length().filter(|_| self.look_line())?;
        let at = share.clamp(0., 1.) * length;
        let board = self.board.as_ref();
        Some(preview::bubble(at, length, board, &self.details.chapters, over))
    }

    /// Moves the line without moving the video, as long as the pointer holds it.
    pub(super) fn drag(&mut self, share: f64) {
        if self.look_line() {
            self.drag = Some(share.clamp(0., 1.) * self.duration);
        }
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn drop_drag(&mut self, now: Instant) {
        if let Some(to) = self.drag.take() {
            self.seek(to, now);
        }
    }

    fn look_line(&self) -> bool {
        self.ad.is_none() && self.length().is_some()
    }

    /// Jumps to a second of the video; nothing happens where the player cannot.
    pub(super) fn seek(&mut self, to: f64, now: Instant) {
        if !self.look_line() {
            return;
        }
        let to = to.clamp(0., self.duration);
        self.jump = Some((to, now));
        self.over = None;
        self.out.push(Command::Seek(to));
    }

    pub(super) fn rates(&self) -> &[f64] {
        &self.rates
    }

    pub(super) fn rate(&self) -> f64 {
        self.rate
    }

    pub(super) fn set_rate(&mut self, rate: f64) {
        if self.rates.contains(&rate) {
            self.out.push(Command::Rate(rate));
        }
    }

    pub(super) fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// The caption track that shows, by its place among [`Session::tracks`].
    pub(super) fn track(&self) -> Option<usize> {
        let track = self.track.as_ref()?;
        self.tracks.iter().position(|known| known == track)
    }

    pub(super) fn set_track(&mut self, index: Option<usize>) {
        self.track = index.and_then(|index| self.tracks.get(index).cloned());
        let track = self.track.as_ref().map(|track| track.track.clone());
        self.out.push(Command::Captions(track));
    }

    /// The volume and mute the player reported last.
    #[cfg(feature = "capture")]
    pub(super) fn heard(&self) -> (Option<f64>, Option<bool>) {
        self.heard
    }

    /// The commands to send now, with the app's media volume (0 to 1) and mute among them when they changed.
    pub(super) fn commands(&mut self, (volume, muted): (f32, bool), now: Instant) -> Vec<Command> {
        if self.site.is_none() {
            if self.asked.is_some_and(|at| now - at < ASK_EVERY) {
                return Vec::new();
            }
            self.asked = Some(now);
            self.waits.get_or_insert(now);
            return vec![Command::Listen];
        }
        if !self.ready {
            // The subscriptions go first; everything else waits for the player.
            let (first, rest) = std::mem::take(&mut self.out)
                .into_iter()
                .partition(|command| matches!(command, Command::Subscribe(_)));
            self.out = rest;
            return first;
        }
        let mut commands = std::mem::take(&mut self.out);
        // A volume that is not zero stays heard.
        let level = ((volume * 100.).round() as u32)
            .max(u32::from(volume > 0.))
            .min(100);
        if self.volume != Some(level) {
            self.volume = Some(level);
            commands.push(Command::Volume(level));
        }
        let muted = muted || level == 0 || self.silent;
        if muted != self.muted {
            self.muted = muted;
            commands.push(if muted { Command::Mute } else { Command::Unmute });
        }
        commands
    }

    pub(super) fn end(&self, now: Instant) -> Option<End> {
        if let Some(error) = self.error {
            return Some(End::Refused(error));
        }
        if self.waits.is_some_and(|since| now - since > ANSWER) {
            return Some(End::Refused(0));
        }
        self.over
            .is_some_and(|at| self.drag.is_none() && now - at >= OVER_AFTER)
            .then_some(End::Over)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dc_webhost::youtube_player::ORIGINS;
    use serde_json::json;

    const SITE: &str = ORIGINS[0];
    const LOUD: (f32, bool) = (1., false);

    struct Player {
        session: Session,
        now: Instant,
    }

    impl Player {
        fn new() -> Self {
            Self {
                session: Session::new(false, false),
                now: Instant::now(),
            }
        }

        /// A player that is ready, with a video of 213 seconds and three speeds.
        fn ready() -> Self {
            let mut player = Self::new();
            player.hear(Report::Info(Box::new(Info {
                state: Some(-1),
                position: Some(0.),
                duration: Some(213.),
                playing_duration: Some(213.),
                rates: Some(vec![0.5, 1., 2.]),
                rate: Some(1.),
                live: Some(false),
                ..Info::default()
            })));
            player.commands();
            player
        }

        fn playing() -> Self {
            let mut player = Self::ready();
            player.hear(Report::State(PLAYING));
            player.at(0., 213.);
            player
        }

        fn hear(&mut self, report: Report) {
            self.session.hear(SITE, report, self.now);
        }

        /// A report of the time, as `infoDelivery` brings one.
        fn at(&mut self, position: f64, of: f64) {
            self.hear(Report::Info(Box::new(Info {
                position: Some(position),
                playing_duration: Some(of),
                loaded: Some(0.5),
                rate: Some(1.),
                ..Info::default()
            })));
        }

        fn wait(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        fn commands(&mut self) -> Vec<Command> {
            self.session.commands(LOUD, self.now)
        }

        fn look(&self) -> Look {
            self.session.look(self.now)
        }

        fn end(&self) -> Option<End> {
            self.session.end(self.now)
        }
    }

    fn track(language: &str) -> Track {
        Track {
            name: language.to_owned(),
            track: json!({"languageCode": language}),
        }
    }

    #[test]
    fn it_asks_until_the_player_answers_and_then_subscribes() {
        let mut player = Player::new();
        assert_eq!(player.commands(), [Command::Listen]);
        assert_eq!(player.commands(), []);
        player.session.set_playing(false);
        player.wait(300);
        assert_eq!(player.commands(), [Command::Listen]);
        player.hear(Report::State(-1));
        assert_eq!(player.commands(), EVENTS.map(Command::Subscribe));
        // What was pressed before waits for the player, and is not lost.
        assert_eq!(player.commands(), []);
        player.hear(Report::Ready);
        assert_eq!(player.commands(), [Command::Pause, Command::Volume(100)]);
        assert_eq!(player.commands(), []);
        // The refused embed was taken to the other site: that page is asked and told anew.
        player.hear(Report::Asks);
        assert_eq!(player.commands(), [Command::Listen]);
        player.session.hear(ORIGINS[1], Report::Ready, player.now);
        assert_eq!(player.session.site(), Some(ORIGINS[1]));
        assert!(player.commands().ends_with(&[Command::Volume(100)]));
    }

    #[test]
    fn the_button_follows_the_player() {
        let mut player = Player::playing();
        assert!(player.look().playing);
        player.session.set_playing(false);
        assert_eq!(player.commands(), [Command::Pause]);
        assert!(!player.look().playing, "the press shows at once");
        assert!(player.session.sounds(), "until the player says so");
        player.hear(Report::State(PAUSED));
        assert!(!player.look().playing && !player.session.sounds());
        // A click on the video itself.
        player.hear(Report::State(PLAYING));
        assert!(player.look().playing);
        assert_eq!(player.commands(), []);
        player.hear(Report::State(LOADING));
        assert!(player.look().playing, "it goes on by itself");
        player.hear(Report::AutoplayBlocked);
        assert!(!player.look().playing);
    }

    #[test]
    fn the_time_runs_on_between_two_reports_and_stands_while_paused() {
        let mut player = Player::playing();
        player.at(10., 213.);
        player.wait(600);
        assert!((player.session.position(player.now) - 10.6).abs() < 0.001);
        player.wait(10_000);
        assert!(player.session.position(player.now) <= 10. + RUNS_ON);
        player.at(20., 213.);
        player.wait(400);
        player.hear(Report::State(PAUSED));
        player.wait(5000);
        assert!((player.session.position(player.now) - 20.4).abs() < 0.001);
        assert_eq!(
            player.look().clock,
            Clock::Time {
                at: 20,
                of: Some(213)
            }
        );
    }

    #[test]
    fn a_jump_shows_its_place_until_the_player_is_there() {
        let mut player = Player::playing();
        player.at(10., 213.);
        player.session.drag(0.5);
        assert!(player.session.dragging());
        assert!((player.session.position(player.now) - 106.5).abs() < 0.01);
        assert_eq!(player.commands(), [], "the video waits for the pointer");
        player.at(11., 213.);
        assert!((player.session.position(player.now) - 106.5).abs() < 0.01);
        player.session.drop_drag(player.now);
        assert_eq!(player.commands(), [Command::Seek(106.5)]);
        // A report from before the jump does not throw the knob back.
        player.at(11.2, 213.);
        assert!((player.session.position(player.now) - 106.5).abs() < 0.01);
        player.at(106.7, 213.);
        assert!((player.session.position(player.now) - 106.7).abs() < 0.01);
        // Past either end.
        player.session.seek(-5., player.now);
        player.session.seek(999., player.now);
        assert_eq!(player.commands(), [Command::Seek(0.), Command::Seek(213.)]);
        // One the player never made is given up.
        player.wait(4000);
        player.at(30., 213.);
        assert!((player.session.position(player.now) - 30.).abs() < 0.01);
    }

    #[test]
    fn an_advertisement_shows_its_own_time_and_no_line() {
        let mut player = Player::ready();
        player.hear(Report::Captions(vec![track("en")]));
        // The order recorded from a player with two advertisements before the video.
        player.at(0., 6.4);
        assert_eq!(player.session.position(player.now), 0.);
        for state in [LOADING, PLAYING] {
            player.hear(Report::AdState(state));
        }
        player.at(4., 6.4);
        let look = player.look();
        assert_eq!(look.clock, Clock::Ad { at: 4, of: 6 });
        assert_eq!((look.line, look.speed, look.captions), (None, None, None));
        assert!(look.playing && player.session.sounds());
        player.commands();
        player.session.seek(50., player.now);
        player.session.drag(0.5);
        assert!(!player.session.dragging());
        assert_eq!(player.commands(), []);
        player.hear(Report::AdState(PAUSED));
        assert!(!player.look().playing);
        for state in [0, -1, LOADING, PLAYING] {
            player.hear(Report::AdState(state));
        }
        assert_eq!(player.look().clock, Clock::Ad { at: 0, of: 0 });
        player.hear(Report::AdState(0));
        assert_eq!(player.end(), None);
        player.hear(Report::State(PLAYING));
        player.at(0.4, 213.);
        let look = player.look();
        assert_eq!(
            look.clock,
            Clock::Time {
                at: 0,
                of: Some(213)
            }
        );
        assert!(look.line.is_some() && look.speed == Some(1.));
        // One in the middle leaves the video's place alone.
        player.at(100., 213.);
        player.hear(Report::AdState(LOADING));
        player.at(3., 15.);
        player.wait(20_000);
        player.hear(Report::State(PLAYING));
        assert!((player.session.position(player.now) - 100.).abs() < 2.);
    }

    #[test]
    fn the_end_counts_when_nothing_follows_it() {
        let mut player = Player::playing();
        player.hear(Report::State(0));
        assert_eq!(player.end(), None);
        player.wait(500);
        // The next video of a playlist.
        player.hear(Report::State(-1));
        player.wait(2000);
        assert_eq!(player.end(), None);
        player.hear(Report::State(PLAYING));
        player.hear(Report::State(0));
        player.wait(500);
        // Reported twice, by `infoDelivery` and by `onStateChange`.
        player.hear(Report::State(0));
        player.wait(500);
        assert_eq!(player.end(), Some(End::Over));
    }

    #[test]
    fn a_refusal_ends_it_at_once() {
        for error in [2, 5, 100, 101, 150, 153] {
            let mut player = Player::new();
            player.hear(Report::Error(error));
            assert_eq!(player.end(), Some(End::Refused(error)));
        }
    }

    #[test]
    fn a_live_stream_has_no_length_no_line_and_no_speed() {
        let mut player = Player::ready();
        player.hear(Report::Info(Box::new(Info {
            state: Some(PLAYING),
            position: Some(43_000.),
            duration: Some(43_010.),
            playing_duration: Some(43_020.),
            live: Some(true),
            ..Info::default()
        })));
        let look = player.look();
        assert_eq!(look.clock, Clock::Live);
        assert_eq!((look.line, look.speed), (None, None));
        assert_eq!(player.session.length(), None);
        player.commands();
        player.session.seek(1., player.now);
        assert_eq!(player.commands(), []);
    }

    #[test]
    fn captions_are_off_until_chosen_and_come_back_after_an_advertisement() {
        let mut player = Player::playing();
        assert_eq!(player.look().captions, None, "no captions, no button");
        player.hear(Report::Captions(vec![track("en"), track("de")]));
        assert_eq!(player.commands(), [Command::Captions(None)]);
        assert_eq!(player.look().captions, Some(false));
        player.session.set_track(Some(1));
        let german = Command::Captions(Some(json!({"languageCode": "de"})));
        assert_eq!(player.commands(), std::slice::from_ref(&german));
        assert_eq!(player.session.track(), Some(1));
        assert_eq!(player.look().captions, Some(true));
        player.hear(Report::Captions(vec![track("en"), track("de")]));
        assert_eq!(player.commands(), [], "told twice");
        player.hear(Report::Captions(Vec::new()));
        player.hear(Report::Captions(vec![track("en"), track("de")]));
        assert_eq!(player.commands(), [german]);
        player.session.set_track(None);
        assert_eq!(player.commands(), [Command::Captions(None)]);
        assert_eq!(player.look().captions, Some(false));
    }

    #[test]
    fn only_offered_speeds_are_asked_for_and_the_reported_one_shows() {
        let mut player = Player::playing();
        player.session.set_rate(3.);
        assert_eq!(player.commands(), []);
        player.session.set_rate(2.);
        assert_eq!(player.commands(), [Command::Rate(2.)]);
        assert_eq!(player.look().speed, Some(1.));
        player.hear(Report::Info(Box::new(Info {
            rate: Some(2.),
            ..Info::default()
        })));
        assert_eq!(player.look().speed, Some(2.));
    }

    #[test]
    fn the_apps_volume_reaches_the_player_when_it_changes() {
        let mut player = Player::ready();
        let mut sent = |volume, muted| player.session.commands((volume, muted), player.now);
        assert_eq!(sent(1., false), []);
        assert_eq!(sent(0.4, false), [Command::Volume(40)]);
        assert_eq!(sent(0.001, false), [Command::Volume(1)]);
        assert_eq!(sent(0.001, true), [Command::Mute]);
        assert_eq!(sent(0.5, false), [Command::Volume(50), Command::Unmute]);
        assert_eq!(sent(0., false), [Command::Volume(0), Command::Mute]);
    }

    #[test]
    fn a_silent_player_is_never_told_to_unmute() {
        let mut session = Session::new(true, false);
        let now = Instant::now();
        session.hear(SITE, Report::Ready, now);
        let mut all = Vec::new();
        for (volume, muted) in [(1., false), (0.3, true), (0.3, false), (0., false), LOUD] {
            all.extend(session.commands((volume, muted), now));
        }
        assert!(all.contains(&Command::Volume(30)));
        assert!(!all.contains(&Command::Unmute));
    }
}
