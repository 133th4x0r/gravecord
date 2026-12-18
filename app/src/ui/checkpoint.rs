//! Checkpoint 2026 full-screen interactive year-in-review experience, guild-rail entrypoint,
//! intro & relaunch coachmarks, account popout item, user profile popout card, and chat share
//! card renderers (V2026 & V2025).
//!
//! Server-driven visibility and auto-expiry match official Discord build 685495 (`142617`, `193408`,
//! `338803`, `395377`, `402102`, `407905`, `503235`, `713235`, `719718`, `796104`, `817379`,
//! `819648`, `847011`, `878358`, `913417`, `323692`):
//! - Account popout item (`913417.ti`), user profile popout card (`395377.ex`), and V2026 share
//!   card CTA button (`878358.A`): gated solely by `2026-09-build-a-bear` == variant 1.
//! - Guild rail button & intro coachmark (`193408.K`, `338803.$L`): `2026-11-checkpoint-intro`
//!   == variant 1 AND `DismissibleContent.BUILD_A_BEAR_INTRO` (875) undismissed.
//! - Avatar relaunch coachmark (`913417.iQ`, `ec`): `2026-11-checkpoint-intro` == variant 1,
//!   bit 875 dismissed, `BUILD_A_BEAR_RELAUNCH_COACHMARK` (913) undismissed, and the full-screen
//!   layer transitioned open -> closed in this session.
//! - Chat share cards (`713235.tm`, component type 20): V2025 (`version == 0`) always renders;
//!   V2026 (`version == 1`) is gated strictly by `2026-09-build-a-bear-cards` == variant 1.
//! - There are zero hardcoded end dates anywhere in the official client: Checkpoint disappears the
//!   instant the server turns off those experiments.

use super::checkpoint_data::{
    self as data, AUDIO_BGM_FINALIZE, AUDIO_BGM_GAMES_SQUAD, AUDIO_BGM_HOME,
    AUDIO_BGM_SERVERS_EMOJI, AUDIO_BGM_SUMMARY, AUDIO_BGM_VOICE_MESSAGES, AUDIO_SFX_BACK,
    AUDIO_SFX_BEAM_OUT, AUDIO_SFX_NEXT, AUDIO_SFX_OPTION_LOCKED, AUDIO_SFX_OPTION_SELECT,
    AUDIO_SFX_START, AUDIO_SFX_TRAIT_ENTER, AURAS, BASES, CARD_TEXTURE_KEY, CARD_TEXTURE_URL,
    COACHMARK_GRAPHIC_KEY, COACHMARK_GRAPHIC_URL, DISMISS_INTRO, DISMISS_RELAUNCH, EXP_CARDS,
    EXP_INTRO, EXP_MAIN, FACES, GAME_TIME_APNG_URL, GAME_TIME_STATIC_URL, GLOBE_APNG_URL,
    GLOBE_STATIC_URL, HATS, LAB_TEX_BASE_SHADOW_URL, LAB_TEX_BG_URL, LAB_TEX_FG_LEFT_URL,
    LAB_TEX_FG_RIGHT_URL, LAB_TEX_MG_BOTTOM_URL, LAB_TEX_MG_LIGHT_URL, LAB_TEX_MG_TOP_URL,
    LAB_TEX_SKY_URL, MESSAGES_APNG_URL, MESSAGES_STATIC_URL, OUTFITS, Rarity, SHOES, TraitOption,
    V2025_ASSET_BG_KEY, V2025_ASSET_BG_URL, VOICE_BG_APNG_URL, VOICE_BG_STATIC_URL, WEARABLES,
    cp_fmt, cp_str, palette_for_id, palette_id_for_base, v2025_persona, wearable_behind_body,
};
use super::motion::{self, Ease, PopKind, PopSide, Popout as _, Posed as _, Pose};
use super::tooltip::{Body, Side, Tip};
use super::{Root, color, unwrap_rest_response};
use crate::net::Request;
use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, ImageSource, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PathBuilder, RenderImage,
    SharedString, canvas, deferred, div, hsla, img, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgba, svg,
};
use image::AnimationDecoder as _;
use serde_json::{Value, json};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CYAN_PRIMARY: u32 = 0x34e2f1ff;
const CYAN_SHADOW: u32 = 0x1482a7ff;
const CARD_SERVER_BG: u32 = 0x04363abf;
const CHECKPOINT_WHITE: u32 = 0xdfdfdfff;
const LAB_PANEL_BG: u32 = 0x071519e6;
const LAB_TILE_BG: u32 = 0x0c1e24ee;

/// Persisted store key for volume and mute (`719718` `Checkpoint2026Store`, cleared on logout).
pub(crate) const STORE_KEY: &str = "Checkpoint2026Store";
/// Image cache prefix for decoded Checkpoint 2026 APNG animations (`323692.js`).
pub(crate) const APNG_PREFIX: &str = "cp-apng:";

pub(crate) const KEY_GET: &str = "checkpoint:get";
pub(crate) const KEY_COMPLETE: &str = "checkpoint:complete";
pub(crate) const KEY_RESET: &str = "checkpoint:reset";
pub(crate) const KEY_SHARE: &str = "checkpoint:share";
pub(crate) const KEY_SIDEKICK_DM_CHANNEL: &str = "checkpoint:sidekick-dm-channel";
pub(crate) const KEY_SIDEKICK_DM_SEND: &str = "checkpoint:sidekick-dm-send";

/// Full-screen overlay transition duration (`535978.css` `.layer_9a2e1c`: `150ms ease-in-out`).
const OVERLAY_TRANSITION_MS: f64 = 150.0;
/// Slide enter fade-in (`1437.js` `Jl`: `350ms cubic-bezier(.33, 1, .68, 1)`).
const SLIDE_ENTER_MS: f64 = 350.0;
/// Character save beam-out duration (`323692.js` exit animation).
const BEAM_OUT_MS: f64 = 750.0;
/// Keyboard arrow throttle (`323692.js` `aX`: `500ms`).
const ARROW_THROTTLE_MS: u64 = 500;
/// Emoji 3D cube auto-rotation speeds (`323692.js` `rc`: `70 deg/s` X, `40 deg/s` Y).
const CUBE_ROT_X_DEG_PER_SEC: f64 = 70.0;
const CUBE_ROT_Y_DEG_PER_SEC: f64 = 40.0;

/// Sidekick preset messages (`323692.js` `ry` + `496558.js`).
const SIDEKICK_PRESETS: [&str; 7] = [
    "5XqqXc", "m163cv", "fnOOv7", "PLcLdx", "9s8yXv", "hDXaQ/", "P4hgY/",
];

/// Renders an app SVG icon tinted with an explicit `Rgba` color.
fn icon(name: &str, sz: f32, tint: gpui::Rgba) -> gpui::Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(sz))
        .text_color(tint)
}

/// Decoded APNG frame sequence driven by `motion::now()`.
#[derive(Clone)]
pub(crate) struct ApngAnim {
    pub frames: Vec<(Arc<RenderImage>, u32)>,
    pub total_ms: u32,
}

impl ApngAnim {
    pub(crate) fn frame_at(&self, now_ms: f64) -> Option<Arc<RenderImage>> {
        if self.frames.is_empty() {
            return None;
        }
        if self.frames.len() == 1 || self.total_ms == 0 || motion::reduced() {
            return Some(self.frames[0].0.clone());
        }
        let t = (now_ms.max(0.0) as u64 % u64::from(self.total_ms)) as u32;
        let mut acc = 0u32;
        for (img, dur) in &self.frames {
            acc = acc.saturating_add(*dur);
            if t < acc {
                return Some(img.clone());
            }
        }
        Some(self.frames[0].0.clone())
    }
}

/// Decodes raw PNG/APNG bytes off the UI thread into BGRA `RenderImage` frames.
fn decode_apng_frames(bytes: &[u8]) -> Option<ApngAnim> {
    let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).ok()?;
    let mut frames = Vec::new();
    let mut total_ms = 0u32;
    if decoder.is_apng().unwrap_or(false) {
        let apng = decoder.apng().ok()?;
        for decoded in apng.into_frames() {
            let Ok(frame) = decoded else { continue };
            let (num, den) = frame.delay().numer_denom_ms();
            let delay_ms = if den == 0 || num == 0 {
                33
            } else {
                (num / den).max(16)
            };
            let mut rgba_buf = frame.into_buffer();
            if rgba_buf.width() == 0 || rgba_buf.height() == 0 {
                continue;
            }
            for px_chunk in rgba_buf.as_chunks_mut::<4>().0 {
                px_chunk.swap(0, 2);
            }
            let render_img = Arc::new(RenderImage::new(vec![image::Frame::new(rgba_buf)]));
            frames.push((render_img, delay_ms));
            total_ms = total_ms.saturating_add(delay_ms);
            if frames.len() >= 180 {
                break;
            }
        }
    } else {
        let dyn_img = image::load_from_memory(bytes).ok()?;
        let mut rgba_buf = dyn_img.to_rgba8();
        for px_chunk in rgba_buf.as_chunks_mut::<4>().0 {
            px_chunk.swap(0, 2);
        }
        let render_img = Arc::new(RenderImage::new(vec![image::Frame::new(rgba_buf)]));
        frames.push((render_img, 100));
        total_ms = 100;
    }
    (!frames.is_empty()).then_some(ApngAnim { frames, total_ms })
}

/// Persisted Checkpoint 2026 audio preferences (`Checkpoint2026Store`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct CheckpointPrefs {
    volume: f32,
    muted: bool,
}

impl Default for CheckpointPrefs {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
        }
    }
}

impl CheckpointPrefs {
    fn load() -> Self {
        let Some(v) = crate::storage::get(STORE_KEY) else {
            return Self::default();
        };
        Self {
            volume: v["volume"]
                .as_f64()
                .map(|f| (f as f32).clamp(0.0, 1.0))
                .unwrap_or(1.0),
            muted: v["isMuted"].as_bool().unwrap_or(false),
        }
    }

    fn save(self) {
        crate::storage::set(
            STORE_KEY,
            json!({
                "volume": self.volume.clamp(0.0, 1.0),
                "isMuted": self.muted,
            }),
        );
    }
}

/// Tracks an in-flight `GET /checkpoint` request launched from a specific entrypoint (`323692.n2`).
#[derive(Clone, Debug)]
pub(crate) struct PendingOpen {
    pub close_status_popout: bool,
    pub close_profile_popout: bool,
    pub dismiss_relaunch_on_success: bool,
}

/// Server availability mode from `GET /checkpoint` (`402102.u`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CheckpointAvailability {
    #[default]
    Full,
    NoCharacter,
    Unavailable,
}

impl CheckpointAvailability {
    pub(crate) fn from_str(raw: Option<&str>) -> Self {
        match raw {
            Some("no_character") => Self::NoCharacter,
            Some("unavailable") => Self::Unavailable,
            _ => Self::Full,
        }
    }

    pub(crate) fn creator_enabled(self) -> bool {
        matches!(self, Self::Full)
    }
}

/// Data flow (`847011.bL`, `201779.Np`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CheckpointFlow {
    #[default]
    SharedData,
    NoSharedData,
}

/// Ordered Checkpoint 2026 routes matching `201779.gr` and `847011.p5`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CheckpointSlide {
    #[default]
    Home,
    CharacterUnavailable,
    Introduction,
    VoiceIntro,
    VoiceStats,
    VoiceFace,
    MessagesIntro,
    MessagesStats,
    MessagesOutfit,
    ServersIntro,
    ServersStats,
    TopServerStats,
    ServersHeadwear,
    EmojiIntro,
    EmojiStats,
    EmojiShoes,
    GamesIntro,
    GamesStats,
    GamesWearable,
    GameTimeStats,
    GameTimeAura,
    SquadTransition,
    Squad,
    Sidekick,
    FinalizeCharacter,
    Summary,
    Share,
}

impl CheckpointSlide {
    pub(crate) fn is_lab(self) -> bool {
        matches!(
            self,
            Self::VoiceFace
                | Self::MessagesOutfit
                | Self::ServersHeadwear
                | Self::EmojiShoes
                | Self::GamesWearable
                | Self::GameTimeAura
                | Self::FinalizeCharacter
        )
    }

    pub(crate) fn stage(self) -> Option<CheckpointStage> {
        match self {
            Self::Home | Self::CharacterUnavailable | Self::Introduction => None,
            Self::VoiceIntro | Self::VoiceStats | Self::VoiceFace => Some(CheckpointStage::Voice),
            Self::MessagesIntro | Self::MessagesStats | Self::MessagesOutfit => {
                Some(CheckpointStage::Messages)
            }
            Self::ServersIntro
            | Self::ServersStats
            | Self::TopServerStats
            | Self::ServersHeadwear => Some(CheckpointStage::Servers),
            Self::EmojiIntro | Self::EmojiStats | Self::EmojiShoes => Some(CheckpointStage::Emoji),
            Self::GamesIntro | Self::GamesStats | Self::GamesWearable => {
                Some(CheckpointStage::Games)
            }
            Self::GameTimeStats | Self::GameTimeAura => Some(CheckpointStage::GameTime),
            Self::SquadTransition | Self::Squad | Self::Sidekick => Some(CheckpointStage::Squad),
            Self::FinalizeCharacter => Some(CheckpointStage::Finalize),
            Self::Summary | Self::Share => Some(CheckpointStage::Summary),
        }
    }

    pub(crate) fn trait_tab(self) -> Option<TraitTab> {
        match self {
            Self::VoiceFace => Some(TraitTab::Face),
            Self::MessagesOutfit => Some(TraitTab::Outfit),
            Self::ServersHeadwear => Some(TraitTab::Hat),
            Self::EmojiShoes => Some(TraitTab::Shoes),
            Self::GamesWearable => Some(TraitTab::Wearable),
            Self::GameTimeAura => Some(TraitTab::Aura),
            _ => None,
        }
    }
}

/// 9-stage bottom progress indicator (`323692.js` `nZ`, `428692.css`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CheckpointStage {
    Voice = 0,
    Messages = 1,
    Servers = 2,
    Emoji = 3,
    Games = 4,
    GameTime = 5,
    Squad = 6,
    Finalize = 7,
    Summary = 8,
}

impl CheckpointStage {
    pub(crate) const ALL: [Self; 9] = [
        Self::Voice,
        Self::Messages,
        Self::Servers,
        Self::Emoji,
        Self::Games,
        Self::GameTime,
        Self::Squad,
        Self::Finalize,
        Self::Summary,
    ];

    pub(crate) fn icon_name(self) -> &'static str {
        match self {
            Self::Voice => "mic",
            Self::Messages => "chat_bubble",
            Self::Servers => "discover_header_servers",
            Self::Emoji => "reaction",
            Self::Games => "overlay_game_controller",
            Self::GameTime => "user_clock",
            Self::Squad => "home_friends",
            Self::Finalize => "magic_wand",
            Self::Summary => "checkpoint",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Voice => cp_str("MSrV9z"),
            Self::Messages => cp_str("J0fVII"),
            Self::Servers => cp_str("FroqRf"),
            Self::Emoji => cp_str("ef+B+T"),
            Self::Games => cp_str("qbCgI7"),
            Self::GameTime => cp_str("y2Y1DD"),
            Self::Squad => cp_str("OSo1fB"),
            Self::Finalize => cp_str("gmMD2I"),
            Self::Summary => cp_str("y4M1na"),
        }
    }
}

/// Shareable card format (`675970.Q`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CheckpointCardType {
    #[default]
    Default = 0,
    CharacterOnly = 1,
    StatsOnly = 2,
}

impl CheckpointCardType {
    pub(crate) fn wire(self) -> u64 {
        self as u64
    }
}

/// Character builder trait tabs (`503235.js` `v7`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TraitTab {
    #[default]
    Base,
    OutfitColor,
    Outfit,
    Aura,
    Wearable,
    Shoes,
    Hat,
    Face,
}

impl TraitTab {
    pub(crate) const PRIMARY: [Self; 3] = [Self::Base, Self::OutfitColor, Self::Outfit];
    pub(crate) const MORE: [Self; 5] = [
        Self::Aura,
        Self::Wearable,
        Self::Shoes,
        Self::Hat,
        Self::Face,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Base => cp_str("bbQzr1"),
            Self::OutfitColor => cp_str("Yzaoit"),
            Self::Outfit => cp_str("R4kQz6"),
            Self::Aura => cp_str("35nXwl"),
            Self::Wearable => cp_str("KrhX/b"),
            Self::Shoes => cp_str("Yt3O/L"),
            Self::Hat => cp_str("ZUGgI7"),
            Self::Face => cp_str("QQsnUi"),
        }
    }

    pub(crate) fn shows_rarity_badge(self) -> bool {
        !matches!(self, Self::Base | Self::OutfitColor)
    }

    pub(crate) fn kind_key(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Face => "face",
            Self::Outfit | Self::OutfitColor => "outfit",
            Self::Hat => "hat",
            Self::Shoes => "shoes",
            Self::Wearable => "wearable",
            Self::Aura => "aura",
        }
    }

    pub(crate) fn earned_header_key(self) -> &'static str {
        match self {
            Self::Base => "SMXZXX",
            Self::OutfitColor => "IgiEDV",
            Self::Outfit => "xGh/fq",
            Self::Aura => "fYp+yq",
            Self::Wearable => "l57q3i",
            Self::Shoes => "BaI4wD",
            Self::Hat => "QqeBEO",
            Self::Face => "q8GA6h",
        }
    }
}

/// Unlock status of a trait option (`461872.eP`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TraitStatus {
    Unlocked,
    Locked,
    NitroLocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckpointTraits {
    pub base: u32,
    pub face: u32,
    pub outfit: u32,
    pub hat: u32,
    pub shoes: u32,
    pub wearable: u32,
    pub aura: u32,
}

impl Default for CheckpointTraits {
    fn default() -> Self {
        Self {
            base: 1,
            face: 1,
            outfit: 0,
            hat: 0,
            shoes: 0,
            wearable: 0,
            aura: 0,
        }
    }
}

impl CheckpointTraits {
    pub(crate) fn from_json(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        Some(Self {
            base: obj.get("base").and_then(Value::as_u64).unwrap_or(1) as u32,
            face: obj.get("face").and_then(Value::as_u64).unwrap_or(1) as u32,
            outfit: obj.get("outfit").and_then(Value::as_u64).unwrap_or(0) as u32,
            hat: obj.get("hat").and_then(Value::as_u64).unwrap_or(0) as u32,
            shoes: obj.get("shoes").and_then(Value::as_u64).unwrap_or(0) as u32,
            wearable: obj.get("wearable").and_then(Value::as_u64).unwrap_or(0) as u32,
            aura: obj.get("aura").and_then(Value::as_u64).unwrap_or(0) as u32,
        })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "base": self.base,
            "face": self.face,
            "outfit": self.outfit,
            "hat": self.hat,
            "shoes": self.shoes,
            "wearable": self.wearable,
            "aura": self.aura,
        })
    }

    pub(crate) fn get(&self, tab: TraitTab) -> u32 {
        match tab {
            TraitTab::Base => self.base,
            TraitTab::Face => self.face,
            TraitTab::Outfit | TraitTab::OutfitColor => self.outfit,
            TraitTab::Hat => self.hat,
            TraitTab::Shoes => self.shoes,
            TraitTab::Wearable => self.wearable,
            TraitTab::Aura => self.aura,
        }
    }

    pub(crate) fn set(&mut self, tab: TraitTab, id: u32) {
        match tab {
            TraitTab::Base => self.base = id,
            TraitTab::Face => self.face = id,
            TraitTab::Outfit | TraitTab::OutfitColor => self.outfit = id,
            TraitTab::Hat => self.hat = id,
            TraitTab::Shoes => self.shoes = id,
            TraitTab::Wearable => self.wearable = id,
            TraitTab::Aura => self.aura = id,
        }
    }

    pub(crate) fn palette_id(&self) -> u32 {
        palette_id_for_base(self.base)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointGuild {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub days: u64,
    pub days_percentile: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointEmoji {
    pub id: Option<String>,
    pub name: String,
    pub animated: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointGame {
    pub id: String,
    pub name: String,
    pub icon_hash: Option<String>,
    pub cover_hash: Option<String>,
    pub sessions: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointPerson {
    pub id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
}

impl CheckpointPerson {
    pub(crate) fn display_name(&self) -> &str {
        self.global_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.username)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointSidekick {
    pub user: CheckpointPerson,
    pub messages: u64,
    pub voice_minutes: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointGlobalStats {
    pub voice_peak_hour_utc: Option<u32>,
    pub words_sent: u64,
    pub guilds: Vec<CheckpointGuild>,
    pub emojis_sent: u64,
    pub emojis: Vec<CheckpointEmoji>,
    pub games_popular: Option<CheckpointGame>,
    pub games_new: Option<CheckpointGame>,
    pub games_indie: Option<CheckpointGame>,
    pub games_watched: Option<CheckpointGame>,
    pub users_played_every_day: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointStats {
    pub has_personal: bool,
    pub voice_minutes: u64,
    pub voice_percentile: Option<f64>,
    pub messages_sent: u64,
    pub messages_percentile: Option<f64>,
    pub guilds: Vec<CheckpointGuild>,
    pub emojis_sent: u64,
    pub emojis_percentile: Option<f64>,
    pub emojis: Vec<CheckpointEmoji>,
    pub total_games_played: u64,
    pub games_percentile: Option<f64>,
    pub games: Vec<CheckpointGame>,
    pub total_days_played: u64,
    pub days_played_percentile: Option<f64>,
    pub sidekick: Option<CheckpointSidekick>,
    pub squad: Vec<CheckpointPerson>,
    pub power_level: u64,
    pub power_percentile: f64,
    pub global: CheckpointGlobalStats,
}

impl CheckpointStats {
    pub(crate) fn has_voice(&self) -> bool {
        self.has_personal && self.voice_minutes > 0
    }
    pub(crate) fn has_messages(&self) -> bool {
        self.has_personal && self.messages_sent > 0
    }
    pub(crate) fn has_guilds(&self) -> bool {
        self.has_personal && !self.guilds.is_empty()
    }
    pub(crate) fn has_emojis(&self) -> bool {
        self.has_personal && self.emojis_sent > 0 && !self.emojis.is_empty()
    }
    pub(crate) fn has_games(&self) -> bool {
        self.has_personal && self.total_games_played > 0 && !self.games.is_empty()
    }
    pub(crate) fn has_game_time(&self) -> bool {
        self.has_personal && self.total_days_played > 0
    }
    pub(crate) fn has_sidekick(&self) -> bool {
        self.has_personal && self.sidekick.is_some()
    }
    pub(crate) fn has_squad(&self) -> bool {
        self.has_sidekick() && !self.squad.is_empty()
    }

    pub(crate) fn percentile_for_tab(&self, tab: TraitTab) -> Option<f64> {
        if !self.has_personal {
            return None;
        }
        match tab {
            TraitTab::Face => self.has_voice().then_some(self.voice_percentile.unwrap_or(0.0)),
            TraitTab::Outfit | TraitTab::OutfitColor => self
                .has_messages()
                .then_some(self.messages_percentile.unwrap_or(0.0)),
            TraitTab::Hat => self
                .has_guilds()
                .then_some(self.guilds.first().and_then(|g| g.days_percentile).unwrap_or(0.0)),
            TraitTab::Shoes => self
                .has_emojis()
                .then_some(self.emojis_percentile.unwrap_or(0.0)),
            TraitTab::Wearable => self
                .has_games()
                .then_some(self.games_percentile.unwrap_or(0.0)),
            TraitTab::Aura => self
                .has_game_time()
                .then_some(self.days_played_percentile.unwrap_or(0.0)),
            TraitTab::Base => Some(100.0),
        }
    }

    pub(crate) fn from_response(body: &Value) -> Self {
        let mut out = Self::default();
        if let Some(stats) = body.get("stats").filter(|v| v.is_object()) {
            out.has_personal = true;
            out.voice_minutes = stats["voice"]["total_voice_minutes"]
                .as_f64()
                .map(|f| f.round() as u64)
                .or_else(|| stats["voice"]["total_voice_minutes"].as_u64())
                .unwrap_or(0);
            out.voice_percentile = stats["voice"]["total_voice_minutes_percentile"].as_f64();
            out.messages_sent = stats["messages"]["num_messages_sent"].as_u64().unwrap_or(0);
            out.messages_percentile = stats["messages"]["num_messages_sent_percentile"].as_f64();
            if let Some(arr) = stats["guilds"]["guilds"].as_array() {
                for g in arr {
                    let gobj = &g["guild"];
                    out.guilds.push(CheckpointGuild {
                        id: json_id_str(&gobj["id"]),
                        name: gobj["name"].as_str().unwrap_or("").to_owned(),
                        icon: gobj["icon"].as_str().map(str::to_owned),
                        days: g["num_days_interacted"].as_u64().unwrap_or(0),
                        days_percentile: g["num_days_interacted_percentile"].as_f64(),
                    });
                }
            }
            out.emojis_sent = stats["emojis"]["num_emojis_sent"].as_u64().unwrap_or(0);
            out.emojis_percentile = stats["emojis"]["num_emojis_sent_percentile"].as_f64();
            if let Some(arr) = stats["emojis"]["emojis"].as_array() {
                for e in arr {
                    out.emojis.push(parse_emoji(e));
                }
            }
            out.total_games_played = stats["games"]["total_games_played"].as_u64().unwrap_or(0);
            out.games_percentile = stats["games"]["total_games_played_percentile"].as_f64();
            out.total_days_played = stats["games"]["total_days_played"].as_u64().unwrap_or(0);
            out.days_played_percentile = stats["games"]["total_days_played_percentile"].as_f64();
            if let Some(arr) = stats["games"]["games"].as_array() {
                for entry in arr {
                    let mut g = parse_game(&entry["game"]);
                    g.sessions = entry["num_sessions"].as_u64().unwrap_or(0);
                    out.games.push(g);
                }
            }
            if let Some(sk) = stats.get("sidekick").filter(|v| v.is_object()) {
                out.sidekick = Some(CheckpointSidekick {
                    user: parse_person(&sk["user"]),
                    messages: sk["num_messages_sent"].as_u64().unwrap_or(0),
                    voice_minutes: sk["num_voice_minutes"]
                        .as_f64()
                        .map(|f| f.round() as u64)
                        .or_else(|| sk["num_voice_minutes"].as_u64())
                        .unwrap_or(0),
                });
            }
            if let Some(arr) = stats["users"].as_array() {
                for u in arr {
                    let obj = if u.get("user").is_some() { &u["user"] } else { u };
                    out.squad.push(parse_person(obj));
                }
            }
            out.power_level = stats["power"]["power_level"].as_u64().unwrap_or(0);
            out.power_percentile = stats["power"]["power_level_percentile"]
                .as_f64()
                .unwrap_or(0.0);
        }
        if let Some(gs) = body.get("global_stats").filter(|v| v.is_object()) {
            out.global.voice_peak_hour_utc = gs["voice"]["peak_hour_utc"].as_u64().map(|h| h as u32);
            out.global.words_sent = gs["messages"]["num_words_sent"].as_u64().unwrap_or(0);
            if let Some(arr) = gs["guilds"]["guilds_by_members"].as_array() {
                for g in arr {
                    let gobj = if g.get("guild").is_some() { &g["guild"] } else { g };
                    out.global.guilds.push(CheckpointGuild {
                        id: json_id_str(&gobj["id"]),
                        name: gobj["name"].as_str().unwrap_or("").to_owned(),
                        icon: gobj["icon"].as_str().map(str::to_owned),
                        days: 0,
                        days_percentile: None,
                    });
                }
            }
            out.global.emojis_sent = gs["emojis"]["num_emojis_sent"].as_u64().unwrap_or(0);
            if let Some(arr) = gs["emojis"]["emojis"].as_array() {
                for e in arr {
                    let eobj = if e.get("emoji").is_some() { &e["emoji"] } else { e };
                    out.global.emojis.push(parse_emoji(eobj));
                }
            }
            out.global.games_popular = gs["games"]["games_by_players"]
                .as_array()
                .and_then(|a| a.first())
                .map(|e| parse_game(if e.get("game").is_some() { &e["game"] } else { e }));
            out.global.games_new = gs["games"]["new_games_by_players"]
                .as_array()
                .and_then(|a| a.first())
                .map(|e| parse_game(if e.get("game").is_some() { &e["game"] } else { e }));
            out.global.games_indie = gs["games"]["indie_games_by_players"]
                .as_array()
                .and_then(|a| a.first())
                .map(|e| parse_game(if e.get("game").is_some() { &e["game"] } else { e }));
            out.global.games_watched = gs["games"]["games_by_stream_watch_minutes"]
                .as_array()
                .and_then(|a| a.first())
                .map(|e| parse_game(if e.get("game").is_some() { &e["game"] } else { e }));
            out.global.users_played_every_day = gs["games"]["num_users_played_every_day"]
                .as_u64()
                .unwrap_or(0);
        }
        out
    }
}

fn json_id_str(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}

fn parse_emoji(v: &Value) -> CheckpointEmoji {
    let id = v["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_owned);
    CheckpointEmoji {
        id,
        name: v["name"].as_str().unwrap_or("").to_owned(),
        animated: v["animated"].as_bool().unwrap_or(false),
    }
}

fn parse_game(v: &Value) -> CheckpointGame {
    CheckpointGame {
        id: json_id_str(&v["id"]),
        name: v["name"].as_str().unwrap_or("").to_owned(),
        icon_hash: v["icon_hash"].as_str().map(str::to_owned),
        cover_hash: v["cover_image_hash"].as_str().map(str::to_owned),
        sessions: 0,
    }
}

fn parse_person(v: &Value) -> CheckpointPerson {
    CheckpointPerson {
        id: json_id_str(&v["id"]),
        username: v["username"].as_str().unwrap_or("").to_owned(),
        global_name: v["global_name"].as_str().map(str::to_owned),
        avatar: v["avatar"].as_str().map(str::to_owned),
    }
}

/// Pure slide sequence builder matching official `847011.js` (`p5`).
pub(crate) fn active_slides(
    flow: CheckpointFlow,
    stats: &CheckpointStats,
    has_character: bool,
    availability: CheckpointAvailability,
) -> Vec<CheckpointSlide> {
    let creator = availability.creator_enabled();
    let has_summary = creator || has_character || stats.has_personal;
    let raw: &[CheckpointSlide] = match flow {
        CheckpointFlow::SharedData => &[
            CheckpointSlide::Home,
            CheckpointSlide::CharacterUnavailable,
            CheckpointSlide::Introduction,
            CheckpointSlide::VoiceIntro,
            CheckpointSlide::VoiceStats,
            CheckpointSlide::VoiceFace,
            CheckpointSlide::MessagesIntro,
            CheckpointSlide::MessagesStats,
            CheckpointSlide::MessagesOutfit,
            CheckpointSlide::ServersIntro,
            CheckpointSlide::ServersStats,
            CheckpointSlide::TopServerStats,
            CheckpointSlide::ServersHeadwear,
            CheckpointSlide::EmojiIntro,
            CheckpointSlide::EmojiStats,
            CheckpointSlide::EmojiShoes,
            CheckpointSlide::GamesIntro,
            CheckpointSlide::GamesStats,
            CheckpointSlide::GamesWearable,
            CheckpointSlide::GameTimeStats,
            CheckpointSlide::GameTimeAura,
            CheckpointSlide::SquadTransition,
            CheckpointSlide::Squad,
            CheckpointSlide::Sidekick,
            CheckpointSlide::FinalizeCharacter,
            CheckpointSlide::Summary,
            CheckpointSlide::Share,
        ],
        CheckpointFlow::NoSharedData => &[
            CheckpointSlide::Home,
            CheckpointSlide::CharacterUnavailable,
            CheckpointSlide::Introduction,
            CheckpointSlide::VoiceStats,
            CheckpointSlide::VoiceFace,
            CheckpointSlide::MessagesStats,
            CheckpointSlide::MessagesOutfit,
            CheckpointSlide::ServersStats,
            CheckpointSlide::ServersHeadwear,
            CheckpointSlide::EmojiStats,
            CheckpointSlide::EmojiShoes,
            CheckpointSlide::GamesStats,
            CheckpointSlide::GamesWearable,
            CheckpointSlide::GameTimeStats,
            CheckpointSlide::GameTimeAura,
            CheckpointSlide::FinalizeCharacter,
            CheckpointSlide::Summary,
        ],
    };

    raw.iter()
        .copied()
        .filter(|&slide| {
            if slide == CheckpointSlide::CharacterUnavailable {
                return !creator;
            }
            if !creator && (slide == CheckpointSlide::Introduction || slide.is_lab()) {
                return false;
            }
            if slide == CheckpointSlide::Summary {
                return has_summary;
            }
            match slide {
                CheckpointSlide::VoiceIntro => stats.has_personal && !stats.has_voice(),
                CheckpointSlide::MessagesIntro => stats.has_personal && !stats.has_messages(),
                CheckpointSlide::ServersIntro => stats.has_personal && !stats.has_guilds(),
                CheckpointSlide::EmojiIntro => stats.has_personal && !stats.has_emojis(),
                CheckpointSlide::GamesIntro => stats.has_personal && !stats.has_games(),
                CheckpointSlide::TopServerStats => stats.has_guilds(),
                CheckpointSlide::SquadTransition | CheckpointSlide::Squad => stats.has_squad(),
                CheckpointSlide::Sidekick => stats.has_sidekick(),
                _ => true,
            }
        })
        .collect()
}

/// Official `713235.js` (`tm`) share card version gate.
pub(crate) fn card_version_allowed(version: Option<u64>, cards_exp_enabled: bool) -> bool {
    match version {
        Some(0) => true,
        Some(1) => cards_exp_enabled,
        _ => false,
    }
}

/// Official `193408.js` (`K`) / `338803.js` (`$L`) guild rail visibility gate.
pub(crate) fn should_show_rail(intro_exp_enabled: bool, intro_dismissed: bool) -> bool {
    intro_exp_enabled && !intro_dismissed
}

/// Official `913417.js` (`ec`) relaunch coachmark visibility gate.
pub(crate) fn should_show_relaunch(
    intro_exp_enabled: bool,
    intro_dismissed: bool,
    relaunch_dismissed: bool,
    closed_this_session: bool,
    layer_open: bool,
) -> bool {
    intro_exp_enabled && intro_dismissed && !relaunch_dismissed && closed_this_session && !layer_open
}

/// Active Checkpoint 2026 full-screen experience state.
pub(crate) struct CheckpointState {
    pub slide: CheckpointSlide,
    pub slide_enter_ms: f64,
    pub opened_at_ms: f64,
    pub closing_at_ms: Option<f64>,
    pub beam_out_started_ms: Option<f64>,
    pub highest_stage_reached: usize,
    pub flow: CheckpointFlow,
    pub availability: CheckpointAvailability,
    pub traits: CheckpointTraits,
    pub saved_character: bool,
    pub stats: CheckpointStats,
    pub saving: bool,
    pub has_nitro: bool,
    pub card_type: CheckpointCardType,
    pub active_finalize_tab: TraitTab,
    pub more_dropdown_open: bool,
    pub hovered_trait_id: Option<u32>,
    pub hovered_stage: Option<CheckpointStage>,
    pub active_emoji_idx: usize,
    pub cube_yaw_offset: f64,
    pub cube_pitch_offset: f64,
    pub cube_drag_origin: Option<(f32, f32)>,
    pub sidekick_preset_idx: usize,
    pub sidekick_text: String,
    pub sidekick_editing: bool,
    pub sidekick_dm_sent: bool,
    pub share_sent_channel: Option<dc_state::Id>,
    pub volume: f32,
    pub muted: bool,
    pub volume_slider_open: bool,
    pub current_bgm_url: Option<&'static str>,
    pub bgm_handle: Option<dc_voice::sound::Handle>,
    pub last_arrow_nav: Option<Instant>,
    pub anim_tick_running: bool,
}

impl CheckpointState {
    fn new(
        body: &Value,
        has_nitro: bool,
        prefs: CheckpointPrefs,
        now_ms: f64,
    ) -> Self {
        let stats = CheckpointStats::from_response(body);
        let flow = if stats.has_personal {
            CheckpointFlow::SharedData
        } else {
            CheckpointFlow::NoSharedData
        };
        let availability = CheckpointAvailability::from_str(body["availability"].as_str());
        let saved_traits = CheckpointTraits::from_json(&body["character"]);
        let saved_character = saved_traits.is_some();
        let traits = saved_traits.unwrap_or_default();
        let initial_slide = if saved_character {
            CheckpointSlide::Summary
        } else {
            CheckpointSlide::Home
        };
        let highest_stage_reached = if saved_character {
            CheckpointStage::Summary as usize
        } else {
            0
        };
        Self {
            slide: initial_slide,
            slide_enter_ms: now_ms,
            opened_at_ms: now_ms,
            closing_at_ms: None,
            beam_out_started_ms: None,
            highest_stage_reached,
            flow,
            availability,
            traits,
            saved_character,
            stats,
            saving: false,
            has_nitro,
            card_type: if flow == CheckpointFlow::NoSharedData {
                CheckpointCardType::CharacterOnly
            } else {
                CheckpointCardType::Default
            },
            active_finalize_tab: TraitTab::Base,
            more_dropdown_open: false,
            hovered_trait_id: None,
            hovered_stage: None,
            active_emoji_idx: 0,
            cube_yaw_offset: 0.0,
            cube_pitch_offset: 0.0,
            cube_drag_origin: None,
            sidekick_preset_idx: 0,
            sidekick_text: cp_str(SIDEKICK_PRESETS[0]).to_owned(),
            sidekick_editing: false,
            sidekick_dm_sent: false,
            share_sent_channel: None,
            volume: prefs.volume,
            muted: prefs.muted,
            volume_slider_open: false,
            current_bgm_url: None,
            bgm_handle: None,
            last_arrow_nav: None,
            anim_tick_running: false,
        }
    }

    pub(crate) fn slides(&self) -> Vec<CheckpointSlide> {
        active_slides(self.flow, &self.stats, self.saved_character, self.availability)
    }

    pub(crate) fn next_slide(&self) -> Option<CheckpointSlide> {
        let list = self.slides();
        let idx = list.iter().position(|&s| s == self.slide)?;
        list.get(idx + 1).copied()
    }

    pub(crate) fn prev_slide(&self) -> Option<CheckpointSlide> {
        let list = self.slides();
        let idx = list.iter().position(|&s| s == self.slide)?;
        idx.checked_sub(1).and_then(|i| list.get(i).copied())
    }

    pub(crate) fn effective_gain(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume.clamp(0.0, 1.0) }
    }

    pub(crate) fn palette_for_slide(&self) -> data::CardPalette {
        if matches!(self.slide, CheckpointSlide::Summary | CheckpointSlide::Share) {
            palette_for_id(self.traits.palette_id())
        } else {
            palette_for_id(1)
        }
    }
}

/// Official `323692.js` BGM track per slide.
pub(crate) fn bgm_url_for_slide(slide: CheckpointSlide) -> &'static str {
    match slide {
        CheckpointSlide::Home
        | CheckpointSlide::CharacterUnavailable
        | CheckpointSlide::Introduction => AUDIO_BGM_HOME,
        CheckpointSlide::VoiceIntro
        | CheckpointSlide::VoiceStats
        | CheckpointSlide::VoiceFace
        | CheckpointSlide::MessagesIntro
        | CheckpointSlide::MessagesStats
        | CheckpointSlide::MessagesOutfit => AUDIO_BGM_VOICE_MESSAGES,
        CheckpointSlide::ServersIntro
        | CheckpointSlide::ServersStats
        | CheckpointSlide::TopServerStats
        | CheckpointSlide::ServersHeadwear
        | CheckpointSlide::EmojiIntro
        | CheckpointSlide::EmojiStats
        | CheckpointSlide::EmojiShoes => AUDIO_BGM_SERVERS_EMOJI,
        CheckpointSlide::GamesIntro
        | CheckpointSlide::GamesStats
        | CheckpointSlide::GamesWearable
        | CheckpointSlide::GameTimeStats
        | CheckpointSlide::GameTimeAura
        | CheckpointSlide::SquadTransition
        | CheckpointSlide::Squad
        | CheckpointSlide::Sidekick => AUDIO_BGM_GAMES_SQUAD,
        CheckpointSlide::FinalizeCharacter => AUDIO_BGM_FINALIZE,
        CheckpointSlide::Summary | CheckpointSlide::Share => AUDIO_BGM_SUMMARY,
    }
}

/// Official `817379.js` unlock check for a trait option.
pub(crate) fn trait_status(
    tab: TraitTab,
    opt: &TraitOption,
    stats: &CheckpointStats,
    has_nitro: bool,
) -> TraitStatus {
    match opt.rarity {
        None | Some(Rarity::Default) => TraitStatus::Unlocked,
        Some(Rarity::Nitro) => {
            if has_nitro {
                TraitStatus::Unlocked
            } else {
                TraitStatus::NitroLocked
            }
        }
        Some(rarity) => {
            let Some(min_pct) = rarity.min_percentile() else {
                return TraitStatus::Unlocked;
            };
            let Some(user_pct) = stats.percentile_for_tab(tab) else {
                return TraitStatus::Locked;
            };
            if user_pct >= min_pct {
                TraitStatus::Unlocked
            } else {
                TraitStatus::Locked
            }
        }
    }
}

/// Official `503235.js` (`Cz`) toast message when user tries to advance/save with a Nitro-locked trait.
pub(crate) fn nitro_locked_toast_for(tab: TraitTab) -> &'static str {
    match tab {
        TraitTab::Face => cp_str("4IdR/H"),
        TraitTab::Outfit | TraitTab::OutfitColor => cp_str("NuujPd"),
        TraitTab::Hat => cp_str("o1Zign"),
        TraitTab::Wearable => cp_str("C0CzoH"),
        TraitTab::Aura => cp_str("+9TbTS"),
        TraitTab::Shoes => cp_str("sTG4TS"),
        TraitTab::Base => cp_str("fEptJP"),
    }
}

/// Checks if any equipped trait is currently Nitro-locked; returns the first offending tab.
pub(crate) fn first_nitro_locked_tab(
    traits: &CheckpointTraits,
    stats: &CheckpointStats,
    has_nitro: bool,
) -> Option<TraitTab> {
    if has_nitro {
        return None;
    }
    let checks = [
        (TraitTab::Face, FACES, traits.face),
        (TraitTab::Outfit, OUTFITS, traits.outfit),
        (TraitTab::Hat, HATS, traits.hat),
        (TraitTab::Shoes, SHOES, traits.shoes),
        (TraitTab::Wearable, WEARABLES, traits.wearable),
        (TraitTab::Aura, AURAS, traits.aura),
    ];
    for (tab, opts, id) in checks {
        if let Some(opt) = opts.iter().find(|o| o.id == id)
            && trait_status(tab, opt, stats, false) == TraitStatus::NitroLocked
        {
            return Some(tab);
        }
    }
    None
}

/// Auto-selects the highest unlocked non-Nitro option for a trait step (`323692.js`).
pub(crate) fn highest_unlocked_option(
    tab: TraitTab,
    stats: &CheckpointStats,
    has_nitro: bool,
) -> Option<u32> {
    let opts = options_for_tab(tab, 0);
    opts.into_iter()
        .filter(|opt| {
            opt.id != 0
                && opt.rarity != Some(Rarity::Nitro)
                && trait_status(tab, opt, stats, has_nitro) == TraitStatus::Unlocked
        })
        .max_by_key(|opt| opt.rarity.unwrap_or(Rarity::Default))
        .map(|opt| opt.id)
}

/// Exact unlock/locked description per option (`503235.js` `Oq`).
pub(crate) fn trait_description(tab: TraitTab, opt: &TraitOption, status: TraitStatus) -> String {
    if opt.id == 0 {
        return match tab {
            TraitTab::Outfit | TraitTab::OutfitColor => cp_str("kcAWvo").to_owned(),
            TraitTab::Hat => cp_str("RYvRmE").to_owned(),
            TraitTab::Wearable => cp_str("lbzScK").to_owned(),
            TraitTab::Aura => cp_str("mRPtBV").to_owned(),
            TraitTab::Shoes => cp_str("KHsJlD").to_owned(),
            _ => String::new(),
        };
    }
    match opt.rarity {
        None => String::new(),
        Some(Rarity::Default) => cp_str("4aaADG").to_owned(),
        Some(Rarity::Nitro) => {
            if status == TraitStatus::NitroLocked {
                cp_str("vic5bB").to_owned()
            } else {
                cp_str("sQ1bDT").to_owned()
            }
        }
        Some(rarity) => {
            if tab == TraitTab::Base {
                return String::new();
            }
            let locked = status == TraitStatus::Locked;
            let (common_k, top_k, l_common_k, l_top_k) = match tab {
                TraitTab::Face => ("mmlFSp", "PNMVaH", "Yi9yiQ", "ZHmprE"),
                TraitTab::Outfit | TraitTab::OutfitColor => ("7ycqkx", "stpl+C", "Wpd6ol", "tU2fxW"),
                TraitTab::Hat => ("TTkbUY", "2UDofx", "5+8d3J", "X9NBcv"),
                TraitTab::Shoes => ("vX6Vdt", "cbssIC", "cyJktg", "Yjz+5u"),
                TraitTab::Wearable => ("ZHs2bR", "yoZxcn", "2tBPVn", "HPCBcH"),
                TraitTab::Aura => ("m9gYwn", "mCmdPk", "uT5tyB", "5Mc39J"),
                TraitTab::Base => return String::new(),
            };
            if rarity == Rarity::Common {
                cp_str(if locked { l_common_k } else { common_k }).to_owned()
            } else {
                let pct = 100 - rarity.min_percentile().unwrap_or(0.0) as u32;
                cp_fmt(
                    if locked { l_top_k } else { top_k },
                    &[("percent", &pct.to_string())],
                )
            }
        }
    }
}

pub(crate) fn options_for_tab(tab: TraitTab, current_outfit: u32) -> Vec<&'static TraitOption> {
    match tab {
        TraitTab::Base => BASES.iter().collect(),
        TraitTab::Face => FACES.iter().collect(),
        TraitTab::Outfit => {
            let mut seen_groups = Vec::new();
            let mut out = Vec::new();
            for o in OUTFITS {
                if o.id == 0 {
                    out.push(o);
                } else if !seen_groups.contains(&o.outfit_group) {
                    seen_groups.push(o.outfit_group);
                    out.push(o);
                }
            }
            out
        }
        TraitTab::OutfitColor => {
            let group = OUTFITS
                .iter()
                .find(|o| o.id == current_outfit)
                .map(|o| o.outfit_group)
                .unwrap_or(0);
            if group == 0 {
                Vec::new()
            } else {
                OUTFITS.iter().filter(|o| o.outfit_group == group).collect()
            }
        }
        TraitTab::Hat => HATS.iter().collect(),
        TraitTab::Shoes => SHOES.iter().collect(),
        TraitTab::Wearable => WEARABLES.iter().collect(),
        TraitTab::Aura => AURAS.iter().collect(),
    }
}

pub(crate) fn outfit_group_display_name(outfit_id: u32) -> Option<&'static str> {
    let opt = OUTFITS.iter().find(|o| o.id == outfit_id && o.id != 0)?;
    let first = OUTFITS
        .iter()
        .find(|o| o.outfit_group == opt.outfit_group)?;
    Some(first.display_name())
}

fn layer_key(kind: &str, id: u32) -> String {
    format!("cp-layer:{kind}:{id}")
}

fn thumb_key(kind: &str, id: u32) -> String {
    format!("cp-thumb:{kind}:{id}")
}

/// Ordered character layers matching `817379.js` (`fA`):
/// aura -> (back wearable) -> base -> face -> shoes -> outfit -> hat -> (front wearable).
pub(crate) fn character_layers(traits: &CheckpointTraits) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let push_if = |out: &mut Vec<(String, &'static str)>,
                   kind: &str,
                   list: &[TraitOption],
                   id: u32| {
        if id == 0 {
            return;
        }
        if let Some(opt) = list.iter().find(|o| o.id == id)
            && !opt.layer_url.is_empty()
        {
            out.push((layer_key(kind, id), opt.layer_url));
        }
    };
    push_if(&mut out, "aura", AURAS, traits.aura);
    if wearable_behind_body(traits.wearable) {
        push_if(&mut out, "wearable", WEARABLES, traits.wearable);
    }
    push_if(&mut out, "base", BASES, traits.base);
    push_if(&mut out, "face", FACES, traits.face);
    push_if(&mut out, "shoes", SHOES, traits.shoes);
    push_if(&mut out, "outfit", OUTFITS, traits.outfit);
    push_if(&mut out, "hat", HATS, traits.hat);
    if !wearable_behind_body(traits.wearable) {
        push_if(&mut out, "wearable", WEARABLES, traits.wearable);
    }
    out
}

/// Official `407905.js` (`bD`): returns `Top N%` only when percentile >= 50.
pub(crate) fn top_percent(percentile: Option<f64>) -> Option<u32> {
    let p = percentile?;
    if p < 50.0 {
        return None;
    }
    Some(((100.0 - p).ceil() as i64).clamp(1, 50) as u32)
}

pub(crate) fn format_num(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

pub(crate) fn format_compact(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.1}B", n as f64 / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Formats voice minutes for V2026 share cards (`819648.js` `R8`).
pub(crate) fn format_card_voice(minutes: u64) -> String {
    if minutes == 0 {
        return cp_fmt("x7PkHm", &[("minutes", "0")]);
    }
    if minutes >= 60 {
        let hours = ((minutes as f64) / 60.0).round() as u64;
        cp_fmt("CQfBsB", &[("hours", &format_num(hours))])
    } else {
        cp_fmt("yRfTht", &[("minutes", &minutes.to_string())])
    }
}

/// Formats voice minutes for V2025 share cards (`989238.js` `oO`).
pub(crate) fn format_v2025_voice(minutes: u64) -> String {
    if minutes >= 60 {
        let hours = ((minutes as f64) / 60.0).round() as u64;
        cp_fmt("i5nVyC", &[("count", &format_num(hours))])
    } else {
        cp_fmt("Gobn4e", &[("count", &minutes.to_string())])
    }
}

/// Official `407905.js` (`XF`): formats UTC peak hour as readable hour string.
pub(crate) fn format_peak_hour(hour_utc: u32) -> String {
    let h = hour_utc % 24;
    match h {
        0 => "12:00AM UTC".to_owned(),
        1..=11 => format!("{h}:00AM UTC"),
        12 => "12:00PM UTC".to_owned(),
        _ => format!("{}:00PM UTC", h - 12),
    }
}

/// Parsed V2026 chat share card payload (`819648.js` `q6`, with fallback for legacy nested shapes).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ParsedCardStats {
    pub total_voice_minutes: u64,
    pub num_messages_sent: u64,
    pub num_emojis_sent: u64,
    pub total_days_played: u64,
    pub top_guild_id: Option<String>,
    pub top_guild_name: Option<String>,
    pub top_guild_icon: Option<String>,
    pub top_guild_days: u64,
    pub top_emoji_id: Option<String>,
    pub top_emoji_name: Option<String>,
    pub top_game_id: Option<String>,
    pub top_game_name: Option<String>,
    pub top_game_icon: Option<String>,
    pub power_level: u64,
    pub power_percentile: f64,
}

impl ParsedCardStats {
    pub(crate) fn from_json(stats: &Value) -> Option<Self> {
        let obj = stats.as_object()?;
        // Official flat wire format (`819648.q6`):
        let total_voice_minutes = obj
            .get("total_voice_minutes")
            .and_then(|v| v.as_f64().map(|f| f.round() as u64).or_else(|| v.as_u64()))
            .or_else(|| stats["voice"]["total_voice_minutes"].as_u64())
            .unwrap_or(0);
        let num_messages_sent = obj
            .get("num_messages_sent")
            .and_then(Value::as_u64)
            .or_else(|| stats["messages"]["num_messages_sent"].as_u64())
            .unwrap_or(0);
        let num_emojis_sent = obj
            .get("num_emojis_sent")
            .and_then(Value::as_u64)
            .or_else(|| stats["emojis"]["num_emojis_sent"].as_u64())
            .unwrap_or(0);
        let total_days_played = obj
            .get("total_days_played")
            .and_then(Value::as_u64)
            .or_else(|| stats["games"]["total_days_played"].as_u64())
            .unwrap_or(0);

        let top_guild = obj.get("top_guild").filter(|v| v.is_object());
        let top_guild_id = top_guild
            .map(|g| json_id_str(&g["guild_id"]))
            .filter(|s| !s.is_empty());
        let top_guild_name = top_guild
            .and_then(|g| g["guild_name"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let top_guild_icon = top_guild
            .and_then(|g| g["guild_icon"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let top_guild_days = obj
            .get("top_guild_num_days_interacted")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let top_emoji = obj.get("top_emoji").filter(|v| v.is_object());
        let top_emoji_id = top_emoji
            .and_then(|e| e["emoji_id"].as_str())
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .map(str::to_owned);
        let top_emoji_name = top_emoji
            .and_then(|e| e["emoji_name"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let top_game = obj.get("top_game").filter(|v| v.is_object());
        let top_game_id = top_game
            .map(|g| json_id_str(&g["application_id"]))
            .filter(|s| !s.is_empty());
        let top_game_name = top_game
            .and_then(|g| g["application_name"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let top_game_icon = top_game
            .and_then(|g| g["application_image_id"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let power_level = obj.get("power_level").and_then(Value::as_u64).unwrap_or(0);
        let power_percentile = obj
            .get("power_level_percentile")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);

        Some(Self {
            total_voice_minutes,
            num_messages_sent,
            num_emojis_sent,
            total_days_played,
            top_guild_id,
            top_guild_name,
            top_guild_icon,
            top_guild_days,
            top_emoji_id,
            top_emoji_name,
            top_game_id,
            top_game_name,
            top_game_icon,
            power_level,
            power_percentile,
        })
    }

    pub(crate) fn from_checkpoint_stats(stats: &CheckpointStats) -> Self {
        let top_g = stats.guilds.first();
        let top_e = stats.emojis.first();
        let top_game = stats.games.first();
        Self {
            total_voice_minutes: stats.voice_minutes,
            num_messages_sent: stats.messages_sent,
            num_emojis_sent: stats.emojis_sent,
            total_days_played: stats.total_days_played,
            top_guild_id: top_g.map(|g| g.id.clone()),
            top_guild_name: top_g.map(|g| g.name.clone()),
            top_guild_icon: top_g.and_then(|g| g.icon.clone()),
            top_guild_days: top_g.map(|g| g.days).unwrap_or(0),
            top_emoji_id: top_e.and_then(|e| e.id.clone()),
            top_emoji_name: top_e.map(|e| e.name.clone()),
            top_game_id: top_game.map(|g| g.id.clone()),
            top_game_name: top_game.map(|g| g.name.clone()),
            top_game_icon: top_game.and_then(|g| g.icon_hash.clone()),
            power_level: stats.power_level,
            power_percentile: stats.power_percentile,
        }
    }
}

/// REST request builders (`796104.js`, `138399`).
pub(crate) fn get_checkpoint_request() -> Request {
    Request::Rest {
        key: Some(KEY_GET.to_owned()),
        method: reqwest::Method::GET,
        route: "/checkpoint".to_owned(),
        body: None,
    }
}

pub(crate) fn save_character_request(traits: &CheckpointTraits) -> Request {
    Request::Rest {
        key: Some(KEY_COMPLETE.to_owned()),
        method: reqwest::Method::PUT,
        route: "/checkpoint/character".to_owned(),
        body: Some(json!({ "character": traits.to_json() })),
    }
}

#[cfg(test)]
pub(crate) fn reset_checkpoint_request() -> Request {
    Request::Rest {
        key: Some(KEY_RESET.to_owned()),
        method: reqwest::Method::POST,
        route: "/checkpoint/reset".to_owned(),
        body: Some(json!({})),
    }
}

pub(crate) fn share_checkpoint_request(
    channel_id: dc_state::Id,
    card_type: CheckpointCardType,
) -> Request {
    let nonce = dc_proto::pin::nonce_at(chrono::Utc::now().timestamp_millis().max(0) as u64);
    Request::Rest {
        key: Some(KEY_SHARE.to_owned()),
        method: reqwest::Method::POST,
        route: format!("/channels/{channel_id}/messages"),
        body: Some(json!({
            "content": "",
            "nonce": nonce,
            "tts": false,
            "flags": 0,
            "checkpoint_card_type": card_type.wire(),
        })),
    }
}

fn checkpoint_emoji_key(e: &CheckpointEmoji) -> String {
    match &e.id {
        Some(id) => format!("cp-emoji:{id}"),
        None => format!("cp-emoji-u:{}", e.name),
    }
}

fn checkpoint_emoji_url(e: &CheckpointEmoji) -> Option<String> {
    e.id.as_ref().map(|id| {
        let ext = if e.animated { "webp" } else { "png" };
        format!("https://cdn.discordapp.com/emojis/{id}.{ext}?size=128")
    })
}

fn checkpoint_game_cover_url(g: &CheckpointGame) -> Option<String> {
    if let Some(hash) = g.cover_hash.as_deref().filter(|s| !s.is_empty()) {
        return Some(format!(
            "https://cdn.discordapp.com/app-assets/{}/{hash}.webp?size=512",
            g.id
        ));
    }
    if let Some(hash) = g.icon_hash.as_deref().filter(|s| !s.is_empty()) {
        return Some(format!(
            "https://cdn.discordapp.com/app-icons/{}/{hash}.webp?size=256",
            g.id
        ));
    }
    None
}

fn apng_key(name: &str) -> String {
    format!("{APNG_PREFIX}{name}")
}

fn static_key(name: &str) -> String {
    format!("cp-static:{name}")
}

/// Official `289873` `SPINNING_CIRCLE_SIMPLE` 16x16 spinner driven by `motion::now()`.
fn checkpoint_spinner(stroke_color: gpui::Rgba) -> AnyElement {
    let reduced = motion::reduced();
    let now_ms = motion::now();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.center().x);
            let cy = f32::from(bounds.center().y);
            let r = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 1.5)
                .max(2.0);
            let start_angle = if reduced {
                0.0_f32
            } else {
                ((now_ms % 1000.0) / 1000.0 * std::f64::consts::TAU) as f32
            };
            let sweep = std::f32::consts::PI * 1.45;
            let segments = 18;
            let mut pb = PathBuilder::stroke(px(2.0));
            for i in 0..=segments {
                let t = i as f32 / segments as f32;
                let a = start_angle + t * sweep;
                let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                if i == 0 {
                    pb.move_to(pt);
                } else {
                    pb.line_to(pt);
                }
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, stroke_color);
            }
        },
    )
    .size(px(16.))
    .into_any_element()
}

/// Official `994641.js` (`en.f`) neo-brutalist sharp shadow button (`0px` radius, `2px` border, `4px 4px` hard shadow).
fn brutalist_button(
    id: impl Into<gpui::ElementId>,
    border_rgba: u32,
    shadow_rgba: u32,
    filled: bool,
    disabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let bg = if filled {
        rgba(border_rgba)
    } else {
        rgba(0x000000ff)
    };
    let fg = if filled {
        rgba(0x000000ff)
    } else {
        rgba(border_rgba)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .bg(bg)
        .text_color(fg)
        .border_2()
        .border_color(rgba(border_rgba))
        .shadow(vec![BoxShadow {
            color: rgba(shadow_rgba).into(),
            offset: point(px(4.), px(4.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        }])
        .when(!disabled, |d| {
            d.cursor_pointer().active(|s| {
                s.shadow(Vec::new()).ml(px(4.)).mt(px(4.)).mr(px(-4.)).mb(px(-4.))
            })
        })
        .when(disabled, |d| d.opacity(0.45))
}

/// Top-right sharp 32x32 control button (`738964.css` / `740281.css`).
fn top_control_button(
    id: impl Into<gpui::ElementId>,
    primary_rgba: u32,
) -> gpui::Stateful<gpui::Div> {
    let hover_bg = (primary_rgba & 0xffff_ff00) | 0x26;
    div()
        .id(id)
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgba(primary_rgba))
        .bg(rgba(0x00000066))
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(hover_bg)))
}

/// Corner bracket frame used on Share card previews (`456410.css`).
fn corner_frame(primary_rgba: u32, active: bool) -> impl FnOnce(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    move |el| {
        if !active {
            return el;
        }
        let c = rgba(primary_rgba);
        el.child(div().absolute().top(px(-4.)).left(px(-4.)).w(px(12.)).h(px(2.)).bg(c))
            .child(div().absolute().top(px(-4.)).left(px(-4.)).w(px(2.)).h(px(12.)).bg(c))
            .child(div().absolute().top(px(-4.)).right(px(-4.)).w(px(12.)).h(px(2.)).bg(c))
            .child(div().absolute().top(px(-4.)).right(px(-4.)).w(px(2.)).h(px(12.)).bg(c))
            .child(div().absolute().bottom(px(-4.)).left(px(-4.)).w(px(12.)).h(px(2.)).bg(c))
            .child(div().absolute().bottom(px(-4.)).left(px(-4.)).w(px(2.)).h(px(12.)).bg(c))
            .child(div().absolute().bottom(px(-4.)).right(px(-4.)).w(px(12.)).h(px(2.)).bg(c))
            .child(div().absolute().bottom(px(-4.)).right(px(-4.)).w(px(2.)).h(px(12.)).bg(c))
    }
}

/// Renders the interactive 3D-projected rotating Emoji Cube (`323692.js` `rc`).
fn emoji_cube_canvas(
    now_ms: f64,
    yaw_offset: f64,
    pitch_offset: f64,
    emoji_label: String,
    emoji_img: Option<ImageSource>,
    reduced: bool,
) -> AnyElement {
    let t_sec = if reduced { 0.0 } else { now_ms / 1000.0 };
    let rx = (t_sec * CUBE_ROT_X_DEG_PER_SEC).to_radians() + pitch_offset + 0.45;
    let ry = (t_sec * CUBE_ROT_Y_DEG_PER_SEC).to_radians() + yaw_offset + 0.65;
    let cube_canvas = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.center().x);
            let cy = f32::from(bounds.center().y);
            let half = f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.27;
            let (sx, cx_r) = (rx.sin() as f32, rx.cos() as f32);
            let (sy, cy_r) = (ry.sin() as f32, ry.cos() as f32);

            let verts: [[f32; 3]; 8] = [
                [-1.0, -1.0, -1.0],
                [1.0, -1.0, -1.0],
                [1.0, 1.0, -1.0],
                [-1.0, 1.0, -1.0],
                [-1.0, -1.0, 1.0],
                [1.0, -1.0, 1.0],
                [1.0, 1.0, 1.0],
                [-1.0, 1.0, 1.0],
            ];
            let proj: [(f32, f32, f32); 8] = std::array::from_fn(|i| {
                let [x0, y0, z0] = verts[i];
                // Rotate around Y then X
                let x1 = x0 * cy_r + z0 * sy;
                let z1 = -x0 * sy + z0 * cy_r;
                let y2 = y0 * cx_r - z1 * sx;
                let z2 = y0 * sx + z1 * cx_r;
                let persp = 4.2 / (4.2 - z2);
                (cx + x1 * half * persp, cy + y2 * half * persp, z2)
            });

            let faces: [[usize; 4]; 6] = [
                [4, 5, 6, 7], // front
                [1, 0, 3, 2], // back
                [0, 4, 7, 3], // left
                [5, 1, 2, 6], // right
                [3, 2, 6, 7], // bottom
                [0, 1, 5, 4], // top
            ];
            let mut order: Vec<(usize, f32)> = faces
                .iter()
                .enumerate()
                .map(|(idx, f)| {
                    let avg_z = (proj[f[0]].2 + proj[f[1]].2 + proj[f[2]].2 + proj[f[3]].2) * 0.25;
                    (idx, avg_z)
                })
                .collect();
            order.sort_by(|a, b| a.1.total_cmp(&b.1));

            for (idx, avg_z) in order {
                let f = faces[idx];
                let pts = [
                    point(px(proj[f[0]].0), px(proj[f[0]].1)),
                    point(px(proj[f[1]].0), px(proj[f[1]].1)),
                    point(px(proj[f[2]].0), px(proj[f[2]].1)),
                    point(px(proj[f[3]].0), px(proj[f[3]].1)),
                ];
                // Subtle depth shading on faces
                let shade = ((avg_z + 1.4) / 2.8).clamp(0.15, 0.95);
                let fill_color = hsla(0.51, 0.85, 0.08 + shade * 0.14, 0.72);
                let mut fp = PathBuilder::fill();
                fp.move_to(pts[0]);
                fp.line_to(pts[1]);
                fp.line_to(pts[2]);
                fp.line_to(pts[3]);
                fp.close();
                if let Ok(path) = fp.build() {
                    window.paint_path(path, fill_color);
                }

                // Bright cyan 2px wireframe border matching official `.face`
                let mut sp = PathBuilder::stroke(px(2.0));
                sp.move_to(pts[0]);
                sp.line_to(pts[1]);
                sp.line_to(pts[2]);
                sp.line_to(pts[3]);
                sp.close();
                if let Ok(path) = sp.build() {
                    window.paint_path(path, rgba(CYAN_PRIMARY));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full();

    div()
        .relative()
        .size(px(260.))
        .flex()
        .items_center()
        .justify_center()
        .child(cube_canvas)
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(72.))
                .when_some(emoji_img, |d, im| {
                    d.child(img(im).size(px(64.)).object_fit(ObjectFit::Contain))
                })
                .when(!emoji_label.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(46.))
                            .line_height(px(52.))
                            .text_color(rgba(0xffffffff))
                            .child(emoji_label),
                    )
                }),
        )
        .into_any_element()
}

type CardCta = Box<dyn Fn(&mut Root, &mut Context<Root>) + 'static>;

struct CardSurfaceSpec<'a> {
    traits: Option<&'a CheckpointTraits>,
    stats: Option<&'a ParsedCardStats>,
    palette: data::CardPalette,
    large: bool,
    cta_click: Option<CardCta>,
    id_prefix: String,
}

impl Root {
    /// Server-driven main Checkpoint 2026 gate (`2026-09-build-a-bear` == variant 1).
    pub(crate) fn checkpoint_main_enabled(&self) -> bool {
        self.stores.experiments.variant(EXP_MAIN) == Some(1)
    }

    /// Server-driven Guild Rail entrypoint gate (`2026-11-checkpoint-intro` == variant 1 AND bit 875 undismissed).
    pub(crate) fn checkpoint_rail_visible(&self) -> bool {
        should_show_rail(
            self.stores.experiments.variant(EXP_INTRO) == Some(1),
            self.stores.content_dismissed(DISMISS_INTRO),
        )
    }

    /// Server-driven Checkpoint 2026 chat share cards gate (`2026-09-build-a-bear-cards` == variant 1).
    pub(crate) fn checkpoint_cards_enabled(&self) -> bool {
        self.stores.experiments.variant(EXP_CARDS) == Some(1)
    }

    /// Server-driven avatar relaunch coachmark gate (`913417.js` `ec`).
    pub(crate) fn checkpoint_relaunch_visible(&self) -> bool {
        should_show_relaunch(
            self.stores.experiments.variant(EXP_INTRO) == Some(1),
            self.stores.content_dismissed(DISMISS_INTRO),
            self.stores.content_dismissed(DISMISS_RELAUNCH),
            self.checkpoint_relaunch_coachmark,
            self.checkpoint_2026.is_some(),
        )
    }

    /// Prefetches the official coachmark illustration when the guild rail entrypoint is active.
    pub(crate) fn prefetch_checkpoint_coachmark(&mut self, cx: &mut Context<Self>) {
        if self.checkpoint_rail_visible() && self.images.get(COACHMARK_GRAPHIC_KEY).is_none() {
            self.want_image(
                COACHMARK_GRAPHIC_KEY.to_owned(),
                COACHMARK_GRAPHIC_URL.to_owned(),
                cx,
            );
        }
    }

    /// Receives raw bytes for a Checkpoint 2026 APNG asset and decodes it off the UI thread.
    pub(crate) fn checkpoint_apng_fetched(
        &mut self,
        key: &str,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let key_owned = key.to_owned();
        cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move { decode_apng_frames(&bytes) })
                .await;
            let _ = this.update(cx, |root, cx| {
                if let Some(anim) = decoded {
                    root.checkpoint_apng.insert(key_owned, anim);
                    root.ensure_checkpoint_anim_tick(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn checkpoint_apng_failed(&mut self, key: &str, _cx: &mut Context<Self>) {
        self.requested.remove(key);
    }

    /// Drives continuous animations (APNG loops, 3D Emoji Cube, beam-out, open/close transitions)
    /// while Checkpoint 2026 is open and motion is not reduced or frozen.
    fn ensure_checkpoint_anim_tick(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_mut() else {
            return;
        };
        if cp.anim_tick_running {
            return;
        }
        cp.anim_tick_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let keep_going = this
                    .update(cx, |root, cx| {
                        let now_ms = motion::now();
                        let Some(cp) = root.checkpoint_2026.as_mut() else {
                            return false;
                        };
                        if let Some(close_at) = cp.closing_at_ms
                            && (motion::reduced() || now_ms - close_at >= OVERLAY_TRANSITION_MS)
                        {
                            root.finalize_close_checkpoint_2026(cx);
                            return false;
                        }
                        if let Some(beam_at) = cp.beam_out_started_ms
                            && (motion::reduced() || now_ms - beam_at >= BEAM_OUT_MS)
                        {
                            cp.beam_out_started_ms = None;
                            root.complete_checkpoint_save_transition(cx);
                            return true;
                        }
                        if motion::is_frozen() {
                            return true;
                        }
                        let needs_redraw = !motion::reduced()
                            && (now_ms - cp.opened_at_ms < OVERLAY_TRANSITION_MS + 50.0
                                || now_ms - cp.slide_enter_ms < SLIDE_ENTER_MS + 50.0
                                || cp.closing_at_ms.is_some()
                                || cp.beam_out_started_ms.is_some()
                                || matches!(
                                    cp.slide,
                                    CheckpointSlide::Introduction
                                        | CheckpointSlide::VoiceStats
                                        | CheckpointSlide::MessagesStats
                                        | CheckpointSlide::EmojiStats
                                        | CheckpointSlide::GameTimeStats
                                        | CheckpointSlide::Summary
                                        | CheckpointSlide::Share
                                )
                                || !root.checkpoint_apng.is_empty());
                        if needs_redraw {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn want_apng_or_static(
        &mut self,
        name: &str,
        apng_url: &str,
        static_url: &str,
        cx: &mut Context<Self>,
    ) {
        let sk = static_key(name);
        if self.images.get(&sk).is_none() {
            self.want_image(sk, static_url.to_owned(), cx);
        }
        if !motion::reduced() {
            let ak = apng_key(name);
            if !self.checkpoint_apng.contains_key(&ak) {
                self.want_image(ak, apng_url.to_owned(), cx);
            }
        }
    }

    /// Requests all official CDN images, APNGs, Lab backdrops, character layers, and stat icons.
    fn request_checkpoint_assets(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        let pal = cp.palette_for_slide();
        let logo_name = format!("clyde-{}", pal.id);
        let logo_apng = pal.clyde_logo_apng_url;
        let logo_static = pal.clyde_logo_static_url;

        let mut wanted: Vec<(String, String)> = character_layers(&cp.traits)
            .into_iter()
            .map(|(k, u)| (k, format!("{u}?width=512&height=512&format=webp")))
            .collect();

        wanted.push((CARD_TEXTURE_KEY.to_owned(), CARD_TEXTURE_URL.to_owned()));
        wanted.push((
            format!("cp-recap-bg:{}", pal.id),
            pal.recap_card_bg_url.to_owned(),
        ));

        // Lab night desktop backdrop textures (`323692.js` `e_`).
        if cp.slide.is_lab() {
            for (k, u) in [
                ("cp-lab:sky", LAB_TEX_SKY_URL),
                ("cp-lab:bg", LAB_TEX_BG_URL),
                ("cp-lab:mg-light", LAB_TEX_MG_LIGHT_URL),
                ("cp-lab:mg-bottom", LAB_TEX_MG_BOTTOM_URL),
                ("cp-lab:mg-top", LAB_TEX_MG_TOP_URL),
                ("cp-lab:fg-left", LAB_TEX_FG_LEFT_URL),
                ("cp-lab:fg-right", LAB_TEX_FG_RIGHT_URL),
                ("cp-lab:shadow", LAB_TEX_BASE_SHADOW_URL),
            ] {
                wanted.push((k.to_owned(), u.to_owned()));
            }
        }

        let active_tab = cp
            .slide
            .trait_tab()
            .or_else(|| (cp.slide == CheckpointSlide::FinalizeCharacter).then_some(cp.active_finalize_tab));
        if let Some(tab) = active_tab {
            let kind = tab.kind_key();
            for opt in options_for_tab(tab, cp.traits.outfit) {
                if !opt.thumb_url.is_empty() {
                    wanted.push((
                        thumb_key(kind, opt.id),
                        format!("{}?width=160&height=160&format=webp", opt.thumb_url),
                    ));
                }
            }
        }

        let guilds_to_load: Vec<&CheckpointGuild> = if cp.stats.has_guilds() {
            cp.stats.guilds.iter().take(4).collect()
        } else {
            cp.stats.global.guilds.iter().take(4).collect()
        };
        for g in guilds_to_load {
            if g.id.is_empty() {
                continue;
            }
            let icon_hash = g.icon.as_deref().filter(|s| !s.is_empty()).or_else(|| {
                let gid = g.id.parse::<dc_state::Id>().ok()?;
                self.stores
                    .guilds
                    .iter()
                    .find(|guild| guild.id == gid)
                    .and_then(|guild| guild.icon.as_deref())
            });
            if let Some(icon_hash) = icon_hash {
                wanted.push((
                    format!("cp-guild:{}", g.id),
                    format!("https://cdn.discordapp.com/icons/{}/{icon_hash}.webp?size=256", g.id),
                ));
            }
        }

        let emojis_to_load: Vec<&CheckpointEmoji> = if cp.stats.has_emojis() {
            cp.stats.emojis.iter().take(5).collect()
        } else {
            cp.stats.global.emojis.iter().take(5).collect()
        };
        for e in emojis_to_load {
            if let Some(url) = checkpoint_emoji_url(e) {
                wanted.push((checkpoint_emoji_key(e), url));
            }
        }

        let games_to_load: Vec<&CheckpointGame> = if cp.stats.has_games() {
            cp.stats.games.iter().take(5).collect()
        } else {
            [
                cp.stats.global.games_popular.as_ref(),
                cp.stats.global.games_new.as_ref(),
                cp.stats.global.games_indie.as_ref(),
                cp.stats.global.games_watched.as_ref(),
            ]
            .into_iter()
            .flatten()
            .collect()
        };
        for g in games_to_load {
            if let Some(url) = checkpoint_game_cover_url(g) {
                wanted.push((format!("cp-game:{}", g.id), url));
            }
        }

        let mut people: Vec<(String, Option<String>)> = Vec::new();
        if let Some(sk) = &cp.stats.sidekick {
            people.push((sk.user.id.clone(), sk.user.avatar.clone()));
        }
        for p in cp.stats.squad.iter().take(6) {
            people.push((p.id.clone(), p.avatar.clone()));
        }
        for (uid, avatar) in people {
            if uid.is_empty() {
                continue;
            }
            if let Some(hash) = avatar.as_deref().filter(|s| !s.is_empty()) {
                wanted.push((
                    format!("cp-avatar:{uid}"),
                    format!("https://cdn.discordapp.com/avatars/{uid}/{hash}.webp?size=160"),
                ));
            }
        }

        let slide = cp.slide;
        self.want_apng_or_static(&logo_name, logo_apng, logo_static, cx);
        match slide {
            CheckpointSlide::Introduction => {
                self.want_apng_or_static("globe", GLOBE_APNG_URL, GLOBE_STATIC_URL, cx);
            }
            CheckpointSlide::VoiceStats => {
                self.want_apng_or_static("voice-bg", VOICE_BG_APNG_URL, VOICE_BG_STATIC_URL, cx);
            }
            CheckpointSlide::MessagesStats => {
                self.want_apng_or_static("messages", MESSAGES_APNG_URL, MESSAGES_STATIC_URL, cx);
            }
            CheckpointSlide::GameTimeStats => {
                self.want_apng_or_static("gametime", GAME_TIME_APNG_URL, GAME_TIME_STATIC_URL, cx);
            }
            _ => {}
        }

        for (key, url) in wanted {
            if self.images.get(&key).is_none() {
                self.want_image(key, url, cx);
            }
        }
    }

    fn sync_checkpoint_bgm(&mut self) {
        let Some(cp) = self.checkpoint_2026.as_mut() else {
            return;
        };
        let target_url = bgm_url_for_slide(cp.slide);
        let gain = cp.effective_gain() * 0.35;
        if cp.current_bgm_url == Some(target_url) {
            if let Some(handle) = cp.bgm_handle.as_ref() {
                handle.set_live_gain(gain);
            }
            return;
        }
        if let Some(old) = cp.bgm_handle.take() {
            old.stop();
        }
        let cache_name = format!("cp26-bgm-{}", target_url.rsplit('/').next().unwrap_or("bgm"));
        cp.bgm_handle = Some(crate::sounds::play_external_loop(&cache_name, target_url, gain));
        cp.current_bgm_url = Some(target_url);
    }

    fn play_checkpoint_sfx(&self, cache_name: &str, url: &str) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        let gain = cp.effective_gain() * 0.65;
        if gain <= 0.001 {
            return;
        }
        let _ = crate::sounds::play_external_cached(cache_name, url, gain);
    }

    /// Official `323692.js` (`n2`) launch flow: awaits `GET /checkpoint` before opening the overlay;
    /// shows spinner on entrypoint while fetching, critical toast on error.
    pub(crate) fn open_checkpoint_2026(
        &mut self,
        close_status_popout: bool,
        close_profile_popout: bool,
        dismiss_relaunch_on_success: bool,
        cx: &mut Context<Self>,
    ) {
        if self.checkpoint_fetching || self.checkpoint_2026.is_some() {
            return;
        }
        self.checkpoint_fetching = true;
        self.checkpoint_pending_open = Some(PendingOpen {
            close_status_popout,
            close_profile_popout,
            dismiss_relaunch_on_success,
        });
        let _ = self.requests.send(get_checkpoint_request());
        cx.notify();
    }

    /// Begins the 150ms close animation (`535978.css`), or closes immediately under reduced motion.
    pub(crate) fn close_checkpoint_2026(&mut self) {
        let Some(cp) = self.checkpoint_2026.as_mut() else {
            return;
        };
        if let Some(handle) = cp.bgm_handle.take() {
            handle.stop();
        }
        if motion::reduced() || motion::is_frozen() {
            self.checkpoint_2026 = None;
            if self.stores.content_dismissed(DISMISS_INTRO)
                && !self.stores.content_dismissed(DISMISS_RELAUNCH)
            {
                self.checkpoint_relaunch_coachmark = true;
            }
        } else if cp.closing_at_ms.is_none() {
            cp.closing_at_ms = Some(motion::now());
        }
    }

    fn finalize_close_checkpoint_2026(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self
            .checkpoint_2026
            .as_mut()
            .and_then(|cp| cp.bgm_handle.take())
        {
            handle.stop();
        }
        self.checkpoint_2026 = None;
        if self.stores.content_dismissed(DISMISS_INTRO)
            && !self.stores.content_dismissed(DISMISS_RELAUNCH)
        {
            self.checkpoint_relaunch_coachmark = true;
        }
        cx.notify();
    }

    fn open_checkpoint_with_body(&mut self, body: &Value, cx: &mut Context<Self>) {
        let pending = self.checkpoint_pending_open.take();
        self.checkpoint_fetching = false;
        if let Some(p) = &pending {
            if p.close_status_popout {
                self.status_popout = None;
            }
            if p.close_profile_popout {
                self.profile = None;
            }
            if p.dismiss_relaunch_on_success {
                self.dismiss_profile_content(DISMISS_RELAUNCH);
                self.checkpoint_relaunch_coachmark = false;
            }
        }
        // Opening Checkpoint from any entrypoint dismisses the guild rail intro (`338803.rX`).
        self.dismiss_profile_content(DISMISS_INTRO);

        let has_nitro = self.stores.account.premium_type.unwrap_or(0) > 0;
        let prefs = CheckpointPrefs::load();
        let now_ms = motion::now();
        let state = CheckpointState::new(body, has_nitro, prefs, now_ms);
        self.checkpoint_2026 = Some(state);
        self.sync_checkpoint_bgm();
        self.request_checkpoint_assets(cx);
        self.ensure_checkpoint_anim_tick(cx);
        cx.notify();
    }

    /// Handles REST replies for `/checkpoint`, `/checkpoint/character`, `/checkpoint/reset`, share, and sidekick DM.
    pub(crate) fn handle_checkpoint_response(
        &mut self,
        key: &str,
        envelope: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let (ok, body) = unwrap_rest_response(envelope);
        match key {
            KEY_GET => {
                let is_err = !ok
                    || body.get("_error").is_some()
                    || body.get("code").is_some()
                    || (!body.is_object()
                        || (body.get("stats").is_none()
                            && body.get("global_stats").is_none()
                            && body.get("character").is_none()
                            && body.get("availability").is_none()));
                if is_err {
                    self.checkpoint_fetching = false;
                    self.checkpoint_pending_open = None;
                    self.put_critical_toast(cp_str("fEptJP").to_owned(), cx);
                    cx.notify();
                    return true;
                }
                self.open_checkpoint_with_body(body, cx);
                true
            }
            KEY_COMPLETE => {
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.saving = false;
                    if !ok || body.get("_error").is_some() || body.get("code").is_some() {
                        cp.beam_out_started_ms = None;
                        self.put_critical_toast(cp_str("fEptJP").to_owned(), cx);
                    } else {
                        cp.saved_character = true;
                        if cp.beam_out_started_ms.is_none() {
                            self.complete_checkpoint_save_transition(cx);
                        }
                    }
                    cx.notify();
                }
                true
            }
            KEY_RESET => {
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.saved_character = false;
                    cp.traits = CheckpointTraits::default();
                    self.goto_checkpoint_slide(CheckpointSlide::Home, cx);
                }
                true
            }
            KEY_SHARE => {
                if !ok || body.get("_error").is_some() || body.get("code").is_some() {
                    self.put_critical_toast(cp_str("fEptJP").to_owned(), cx);
                } else {
                    self.show_success_toast(cp_str("T7cl+Y").to_owned(), cx);
                }
                cx.notify();
                true
            }
            KEY_SIDEKICK_DM_CHANNEL => {
                if ok
                    && let Some(cid) = body["id"]
                        .as_str()
                        .and_then(|s| s.parse::<dc_state::Id>().ok())
                {
                    let msg = self
                        .checkpoint_2026
                        .as_ref()
                        .map(|cp| cp.sidekick_text.clone())
                        .unwrap_or_default();
                    if !msg.trim().is_empty() {
                        let nonce = dc_proto::pin::nonce_at(
                            chrono::Utc::now().timestamp_millis().max(0) as u64,
                        );
                        let _ = self.requests.send(Request::Rest {
                            key: Some(KEY_SIDEKICK_DM_SEND.to_owned()),
                            method: reqwest::Method::POST,
                            route: format!("/channels/{cid}/messages"),
                            body: Some(json!({
                                "content": msg,
                                "nonce": nonce,
                                "tts": false,
                                "flags": 0,
                            })),
                        });
                    }
                } else {
                    self.put_critical_toast(cp_str("fEptJP").to_owned(), cx);
                }
                true
            }
            KEY_SIDEKICK_DM_SEND => {
                if ok && body.get("_error").is_none() && body.get("code").is_none() {
                    if let Some(cp) = self.checkpoint_2026.as_mut() {
                        cp.sidekick_dm_sent = true;
                        cp.sidekick_editing = false;
                    }
                } else {
                    self.put_critical_toast(cp_str("fEptJP").to_owned(), cx);
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn goto_checkpoint_slide(&mut self, next: CheckpointSlide, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_mut() else {
            return;
        };
        let was_lab = cp.slide.is_lab();
        cp.slide = next;
        cp.slide_enter_ms = motion::now();
        cp.hovered_trait_id = None;
        cp.more_dropdown_open = false;
        cp.sidekick_editing = false;
        if let Some(stage) = next.stage() {
            cp.highest_stage_reached = cp.highest_stage_reached.max(stage as usize);
        }
        // Auto-select highest unlocked non-Nitro trait on entering a trait lab step if unset (`323692.js`).
        if let Some(tab) = next.trait_tab()
            && cp.traits.get(tab) == 0
            && let Some(best) = highest_unlocked_option(tab, &cp.stats, cp.has_nitro)
        {
            cp.traits.set(tab, best);
        }
        if next.is_lab() && !was_lab {
            self.play_checkpoint_sfx("cp26-trait-enter", AUDIO_SFX_TRAIT_ENTER);
        }
        self.sync_checkpoint_bgm();
        self.request_checkpoint_assets(cx);
        cx.notify();
    }

    fn checkpoint_advance(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        // Check Nitro-locked trait on active trait lab step before advancing (`503235.js` `Cz`).
        if let Some(tab) = cp.slide.trait_tab() {
            let current = cp.traits.get(tab);
            if let Some(opt) = options_for_tab(tab, cp.traits.outfit)
                .into_iter()
                .find(|o| o.id == current)
                && trait_status(tab, opt, &cp.stats, cp.has_nitro) == TraitStatus::NitroLocked
            {
                self.play_checkpoint_sfx("cp26-locked", AUDIO_SFX_OPTION_LOCKED);
                self.put_critical_toast(nitro_locked_toast_for(tab).to_owned(), cx);
                return;
            }
        }
        if cp.slide == CheckpointSlide::FinalizeCharacter {
            self.trigger_checkpoint_save(cx);
            return;
        }
        if cp.slide == CheckpointSlide::Share {
            self.close_checkpoint_2026();
            cx.notify();
            return;
        }
        let is_home = cp.slide == CheckpointSlide::Home;
        if let Some(next) = cp.next_slide() {
            if is_home {
                self.play_checkpoint_sfx("cp26-start", AUDIO_SFX_START);
            } else {
                self.play_checkpoint_sfx("cp26-next", AUDIO_SFX_NEXT);
            }
            self.goto_checkpoint_slide(next, cx);
        }
    }

    fn checkpoint_go_back(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        if let Some(prev) = cp.prev_slide() {
            self.play_checkpoint_sfx("cp26-back", AUDIO_SFX_BACK);
            self.goto_checkpoint_slide(prev, cx);
        }
    }

    fn trigger_checkpoint_save(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_mut() else {
            return;
        };
        if cp.saving || cp.beam_out_started_ms.is_some() {
            return;
        }
        if let Some(bad_tab) = first_nitro_locked_tab(&cp.traits, &cp.stats, cp.has_nitro) {
            self.play_checkpoint_sfx("cp26-locked", AUDIO_SFX_OPTION_LOCKED);
            self.put_critical_toast(nitro_locked_toast_for(bad_tab).to_owned(), cx);
            return;
        }
        cp.saving = true;
        let traits = cp.traits.clone();
        self.play_checkpoint_sfx("cp26-beam-out", AUDIO_SFX_BEAM_OUT);
        let _ = self.requests.send(save_character_request(&traits));
        if motion::reduced() || motion::is_frozen() {
            self.complete_checkpoint_save_transition(cx);
        } else if let Some(cp) = self.checkpoint_2026.as_mut() {
            cp.beam_out_started_ms = Some(motion::now());
            self.ensure_checkpoint_anim_tick(cx);
        }
        cx.notify();
    }

    fn complete_checkpoint_save_transition(&mut self, cx: &mut Context<Self>) {
        let next = self
            .checkpoint_2026
            .as_ref()
            .and_then(|cp| {
                let slides = cp.slides();
                slides
                    .into_iter()
                    .find(|&s| s == CheckpointSlide::Summary)
            });
        if let Some(summary) = next {
            self.goto_checkpoint_slide(summary, cx);
        }
    }

    fn checkpoint_jump_to_stage(&mut self, stage: CheckpointStage, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        if (stage as usize) > cp.highest_stage_reached {
            return;
        }
        if let Some(target) = cp
            .slides()
            .into_iter()
            .find(|s| s.stage() == Some(stage))
        {
            self.play_checkpoint_sfx("cp26-next", AUDIO_SFX_NEXT);
            self.goto_checkpoint_slide(target, cx);
        }
    }

    /// Official keyboard handler (`323692.js` `aX`): ArrowLeft/ArrowRight (500ms throttle, skipped while typing), Escape.
    pub(crate) fn checkpoint_key_down(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(cp) = self.checkpoint_2026.as_mut() else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            if cp.more_dropdown_open {
                cp.more_dropdown_open = false;
                cx.notify();
                return true;
            }
            if cp.volume_slider_open {
                cp.volume_slider_open = false;
                cx.notify();
                return true;
            }
            if cp.sidekick_editing {
                cp.sidekick_editing = false;
                cx.notify();
                return true;
            }
            self.close_checkpoint_2026();
            cx.notify();
            return true;
        }

        // Editable sidekick special message input (`323692.js` `ry`).
        if cp.slide == CheckpointSlide::Sidekick && cp.sidekick_editing && !cp.sidekick_dm_sent {
            if key == "backspace" {
                cp.sidekick_text.pop();
                cx.notify();
                return true;
            }
            if key == "enter" {
                self.send_sidekick_dm(cx);
                return true;
            }
            if let Some(ch) = &event.keystroke.key_char
                && !event.keystroke.modifiers.control
                && !event.keystroke.modifiers.alt
                && !event.keystroke.modifiers.platform
                && cp.sidekick_text.chars().count() < 200
            {
                cp.sidekick_text.push_str(ch);
                cx.notify();
                return true;
            }
            return true;
        }

        if key == "left" || key == "right" {
            let now = Instant::now();
            if let Some(last) = cp.last_arrow_nav
                && now.duration_since(last) < Duration::from_millis(ARROW_THROTTLE_MS)
            {
                return true;
            }
            cp.last_arrow_nav = Some(now);
            if key == "left" {
                self.checkpoint_go_back(cx);
            } else {
                self.checkpoint_advance(cx);
            }
            return true;
        }
        false
    }

    fn send_sidekick_dm(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        let Some(sk) = cp.stats.sidekick.as_ref() else {
            return;
        };
        if cp.sidekick_text.trim().is_empty() || sk.user.id.is_empty() {
            return;
        }
        let _ = self.requests.send(Request::Rest {
            key: Some(KEY_SIDEKICK_DM_CHANNEL.to_owned()),
            method: reqwest::Method::POST,
            route: "/users/@me/channels".to_owned(),
            body: Some(json!({ "recipient_id": sk.user.id })),
        });
        cx.notify();
    }

    /// Official Account Popout Entry (`913417.js` `ti`, `306695.css` `menuOverlay_nitlyF` / `menuItemInner_nitlyF`, `477235.css`).
    /// Uses the EXACT same `nv.A.Overlay` card background/border as the other menu groups in `status_menu.rs`.
    pub(super) fn checkpoint_status_menu_card(
        &self,
        palette: &super::dm_profile::Palette,
        themed: bool,
        menu_bg: gpui::Rgba,
        menu_border: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.checkpoint_main_enabled() {
            return None;
        }
        let default_color = palette.token("--interactive-text-default");
        let hover_color = palette.token("--interactive-text-hover");
        let hover_bg = palette.token(if themed {
            "--user-profile-background-hover"
        } else {
            "--interactive-background-hover"
        });
        let fetching = self.checkpoint_fetching;

        let leading: AnyElement = if fetching {
            checkpoint_spinner(default_color)
        } else {
            icon("checkpoint", 16., default_color).into_any_element()
        };

        Some(
            div()
                .id("checkpoint-status-menu-overlay")
                .p(px(8.))
                .rounded(px(8.))
                .bg(menu_bg)
                .when(themed, |this| this.border_1().border_color(menu_border))
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("checkpoint-status-menu-entry")
                        .w_full()
                        .p(px(8.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .text_color(default_color)
                        .hover(move |s| s.bg(hover_bg).text_color(hover_color))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_checkpoint_2026(true, false, false, cx);
                            cx.stop_propagation();
                        }))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(leading),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(cp_str("8hclXY")),
                                )
                                .child(
                                    div()
                                        .mt(px(4.))
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(cp_str("BFc4lY")),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Official User Profile Popout Card (`395377.js` `ex`, `4fd9c7518893cdec.css` `.card_R97S5z` / `.inner_R97S5z`).
    /// Shown inside the user's own profile popout when `2026-09-build-a-bear` == variant 1.
    pub(super) fn checkpoint_user_profile_popout_card(
        &self,
        palette: &super::dm_profile::Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.checkpoint_main_enabled() {
            return None;
        }
        let overlay_bg = palette.token(if palette.themed {
            "--user-profile-overlay-background"
        } else {
            "--background-surface-highest"
        });
        let hover_bg = palette.token(if palette.themed {
            "--user-profile-background-hover"
        } else {
            "--interactive-background-hover"
        });
        let strong = palette.token("--text-strong");
        let muted = palette.token("--text-muted");
        let fetching = self.checkpoint_fetching;
        let leading: AnyElement = if fetching {
            checkpoint_spinner(strong)
        } else {
            icon("checkpoint", 16., strong).into_any_element()
        };

        Some(
            div()
                .id("checkpoint-user-profile-popout-card")
                .w_full()
                .rounded(px(8.))
                .bg(overlay_bg)
                .when(palette.themed, |d| {
                    d.border_1().border_color(palette.token("--user-profile-border"))
                })
                .overflow_hidden()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_checkpoint_2026(false, true, false, cx);
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .p(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(strong)
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(leading),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .line_height(px(18.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(strong)
                                        .child(cp_str("8hclXY")),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(muted)
                                        .child(cp_str("BFc4lY")),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Official Guild Rail Button (`193408.js` `K`, `31537.css` `.introButton_5W92_n`).
    pub(crate) fn checkpoint_rail_tile(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.checkpoint_rail_visible() {
            return None;
        }
        let coachmark_visible = self.checkpoint_intro_coachmark_visible();
        let btn = div()
            .id("checkpoint-intro-rail-tile")
            .relative()
            .size(px(40.))
            .rounded_full()
            .overflow_hidden()
            .bg(rgba(CYAN_PRIMARY))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            // Exact `.introButton_5W92_n`: `linear-gradient(-45deg, #000, rgba(0,0,0,.5) 50%, #000)` over `#34E2F1`.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(linear_gradient(
                        315.,
                        linear_color_stop(rgba(0x000000cc), 0.0),
                        linear_color_stop(rgba(0x00000066), 0.5),
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("checkpoint", 20., rgba(0xffffffff))),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_checkpoint_2026(false, false, false, cx);
                cx.stop_propagation();
            }));

        let wrapped = if coachmark_visible {
            btn.into_any_element()
        } else {
            self.with_tip(
                "checkpoint-rail-tip",
                Tip::rail(Body::Text(cp_str("8hclXY").into())),
                btn,
                cx,
            )
            .into_any_element()
        };

        Some(
            div()
                .w_full()
                .flex()
                .justify_center()
                .mb(px(8.))
                .child(wrapped)
                .into_any_element(),
        )
    }

    fn checkpoint_intro_coachmark_visible(&self) -> bool {
        self.checkpoint_rail_visible()
            && self.checkpoint_2026.is_none()
            && self.status_popout.is_none()
            && self.profile.is_none()
            && self.settings.is_none()
            && !self.layers_open()
    }

    /// Official Intro Coachmark popout beside Guild Rail (`193408.js` `L.A`).
    pub(crate) fn checkpoint_coachmark_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.checkpoint_intro_coachmark_visible() {
            return None;
        }
        let graphic = self.images.get(COACHMARK_GRAPHIC_KEY).cloned();
        let bg = color("--background-surface-highest");
        let border = color("--border-subtle");
        let strong = color("--text-strong");
        let muted = color("--text-muted");

        let card = div()
            .id("checkpoint-intro-coachmark")
            .popout("checkpoint-intro-coachmark", PopKind::Translate, PopSide::Right)
            .absolute()
            .left(px(76.))
            .top(px(84.))
            .w(px(280.))
            .rounded(px(12.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.36),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            // Left caret pointing at rail tile (`caretConfig: { align: "start" }`)
            .child(
                div()
                    .absolute()
                    .left(px(-6.))
                    .top(px(16.))
                    .size(px(12.))
                    .bg(bg)
                    .border_l_1()
                    .border_b_1()
                    .border_color(border),
            )
            // 16:9 full-bleed banner (`/assets/88d859762a7a6e23.webp`)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(158.))
                    .rounded_t(px(12.))
                    .overflow_hidden()
                    .bg(rgba(0x082328ff))
                    .when_some(graphic, |d, im| {
                        d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                    })
                    .child(
                        div()
                            .id("checkpoint-intro-coachmark-close")
                            .absolute()
                            .top(px(8.))
                            .right(px(8.))
                            .size(px(24.))
                            .rounded_full()
                            .bg(rgba(0x00000099))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon("close", 14., rgba(0xffffffff)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dismiss_profile_content(DISMISS_INTRO);
                                cx.notify();
                                cx.stop_propagation();
                            })),
                    ),
            )
            .child(
                div()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(strong)
                            .child(cp_str("tgYaeZ")),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .text_color(muted)
                            .child(cp_str("BFc4lY")),
                    )
                    .child(
                        div()
                            .id("checkpoint-intro-coachmark-launch")
                            .mt(px(4.))
                            .h(px(36.))
                            .w_full()
                            .rounded(px(8.))
                            .bg(color("--control-primary-background-default"))
                            .hover(|s| s.bg(color("--control-primary-background-hover")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgba(0xffffffff))
                            .child(cp_str("UjtEWE"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_checkpoint_2026(false, false, false, cx);
                                cx.stop_propagation();
                            })),
                    ),
            );

        Some(deferred(card).with_priority(6).into_any_element())
    }

    /// Official Relaunch Coachmark above User Avatar (`913417.js` `iQ` & `ec`).
    pub(crate) fn checkpoint_relaunch_coachmark_layer(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.checkpoint_relaunch_visible() || self.status_popout.is_some() {
            return None;
        }
        let bg = color("--background-surface-highest");
        let border = color("--border-subtle");
        let strong = color("--text-strong");
        let muted = color("--text-muted");

        let card = div()
            .id("checkpoint-relaunch-coachmark")
            .popout("checkpoint-relaunch-coachmark", PopKind::Translate, PopSide::Top)
            .absolute()
            .left(px(12.))
            .bottom(px(74.))
            .w(px(280.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.36),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(strong)
                            .child(cp_str("gY1STb")),
                    )
                    .child(
                        div()
                            .id("checkpoint-relaunch-close")
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon("close", 14., muted))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dismiss_profile_content(DISMISS_RELAUNCH);
                                this.checkpoint_relaunch_coachmark = false;
                                cx.notify();
                                cx.stop_propagation();
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(muted)
                    .child(cp_str("Vlu+rH")),
            )
            .child(
                div()
                    .id("checkpoint-relaunch-btn")
                    .mt(px(4.))
                    .h(px(34.))
                    .w_full()
                    .rounded(px(8.))
                    .bg(color("--control-primary-background-default"))
                    .hover(|s| s.bg(color("--control-primary-background-hover")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(0xffffffff))
                    .child(cp_str("e3fPDg"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_checkpoint_2026(false, false, true, cx);
                        cx.stop_propagation();
                    })),
            );

        Some(deferred(card).with_priority(6).into_any_element())
    }

    fn apng_or_static_image(&self, name: &str, now_ms: f64) -> Option<ImageSource> {
        if !motion::reduced()
            && let Some(anim) = self.checkpoint_apng.get(&apng_key(name))
            && let Some(frame) = anim.frame_at(now_ms)
        {
            return Some(ImageSource::Render(frame));
        }
        self.images
            .get(&static_key(name))
            .cloned()
            .map(ImageSource::Image)
    }

    fn render_character_stack(&self, traits: &CheckpointTraits, px_size: f32) -> AnyElement {
        let layers = character_layers(traits);
        let mut container = div().relative().size(px(px_size)).flex_none();
        let mut any_loaded = false;
        for (key, _) in &layers {
            if let Some(im) = self.images.get(key).cloned() {
                any_loaded = true;
                container = container.child(
                    img(im)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
            }
        }
        if !any_loaded {
            container = container.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(px_size * 0.42))
                            .rounded_full()
                            .border_2()
                            .border_color(rgba(CYAN_PRIMARY))
                            .bg(rgba(0x062028cc))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("checkpoint", px_size * 0.18, rgba(0xffffffff))),
                    ),
            );
        }
        container.into_any_element()
    }

    /// Official Checkpoint 2026 Recap Card (`878358.js` + `34494.css`), used for Chat Share Cards (SM),
    /// Summary (LG `408x544`), and Share Format Previews (SM).
    fn render_checkpoint_card_surface(
        &self,
        spec: CardSurfaceSpec<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let CardSurfaceSpec {
            traits,
            stats,
            palette,
            large,
            cta_click,
            id_prefix,
        } = spec;
        let has_char = traits.is_some();
        let has_stats = stats.is_some();
        let char_and_stats = has_char && has_stats;

        let width = if large {
            408.0
        } else if char_and_stats {
            432.0
        } else {
            200.0
        };
        let min_height = if large { 544.0 } else { 284.0 };
        let logo_size = if large { 88.0 } else { 44.0 };
        let logo_icon = if large { 54.0 } else { 26.0 };
        let footer_h = if large { 42.0 } else { 28.0 };
        let char_size = if large { 360.0 } else { 196.0 };
        let has_cta = cta_click.is_some();

        let texture_img = self
            .images
            .get(&format!("cp-recap-bg:{}", palette.id))
            .or_else(|| self.images.get(CARD_TEXTURE_KEY))
            .cloned();

        let black = rgba(0x000000ff);
        let stat_row = |lead: AnyElement, text: String| -> AnyElement {
            div()
                .h(px(18.))
                .px(px(4.))
                .bg(rgba(palette.tertiary))
                .flex()
                .items_center()
                .gap(px(6.))
                .overflow_hidden()
                .child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lead),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(black)
                        .child(text),
                )
                .into_any_element()
        };

        let stats_col = stats.map(|st| {
            let mut rows: Vec<AnyElement> = Vec::new();
            rows.push(stat_row(
                icon("mic", 13., black).into_any_element(),
                format_card_voice(st.total_voice_minutes),
            ));
            let msg_txt = if st.num_messages_sent > 0 {
                format_num(st.num_messages_sent)
            } else {
                cp_fmt("foKBCN", &[("count", "0")])
            };
            rows.push(stat_row(icon("chat_bubble", 13., black).into_any_element(), msg_txt));

            if let Some(gname) = &st.top_guild_name {
                let g_lead: AnyElement = st
                    .top_guild_id
                    .as_deref()
                    .and_then(|gid| self.images.get(&format!("cp-guild:{gid}")).cloned())
                    .map(|im| img(im).size(px(14.)).object_fit(ObjectFit::Cover).into_any_element())
                    .unwrap_or_else(|| {
                        let initial = gname
                            .chars()
                            .next()
                            .map(|c| c.to_uppercase().to_string())
                            .unwrap_or_else(|| "?".to_owned());
                        div()
                            .size(px(14.))
                            .bg(rgba(0x00000033))
                            .border_1()
                            .border_color(black)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .text_color(black)
                            .child(initial)
                            .into_any_element()
                    });
                rows.push(stat_row(g_lead, gname.clone()));
            }
            let days_txt = if st.top_guild_name.is_some() {
                cp_fmt("cQXIkj", &[("days", &st.top_guild_days.to_string())])
            } else {
                cp_str("GultYJ").to_owned()
            };
            rows.push(stat_row(icon("discover_header_servers", 13., black).into_any_element(), days_txt));

            let emo_txt = if st.num_emojis_sent > 0 {
                format_num(st.num_emojis_sent)
            } else {
                cp_fmt("RHYx1k", &[("count", "0")])
            };
            rows.push(stat_row(
                icon("reaction", 13., black).into_any_element(),
                emo_txt,
            ));
            if st.num_emojis_sent > 0
                && let Some(ename) = &st.top_emoji_name
            {
                let e_lead: AnyElement = st
                    .top_emoji_id
                    .as_deref()
                    .and_then(|eid| self.images.get(&format!("cp-emoji:{eid}")).cloned())
                    .map(|im| img(im).size(px(14.)).object_fit(ObjectFit::Contain).into_any_element())
                    .unwrap_or_else(|| icon("reaction", 13., black).into_any_element());
                let label = if st.top_emoji_id.is_some() {
                    format!(":{ename}:")
                } else {
                    ename.clone()
                };
                rows.push(stat_row(e_lead, label));
            }

            let played_txt = if st.total_days_played > 0 {
                cp_fmt("cQXIkj", &[("days", &st.total_days_played.to_string())])
            } else {
                cp_str("mg1NPe").to_owned()
            };
            rows.push(stat_row(
                icon("overlay_game_controller", 13., black).into_any_element(),
                played_txt,
            ));
            if st.total_days_played > 0
                && let Some(game_name) = &st.top_game_name
            {
                let gm_lead: AnyElement = st
                    .top_game_id
                    .as_deref()
                    .and_then(|gid| self.images.get(&format!("cp-game-icon:{gid}")).cloned())
                    .map(|im| img(im).size(px(14.)).object_fit(ObjectFit::Cover).into_any_element())
                    .unwrap_or_else(|| icon("overlay_game_controller", 13., black).into_any_element());
                rows.push(stat_row(gm_lead, game_name.clone()));
            }

            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .when(char_and_stats, |d| {
                    d.justify_center()
                        .py(px(12.))
                        .pl(px(12.))
                        .pr(px(16.))
                        .when(has_cta, |d| d.pb(px(44.)))
                })
                .when(!char_and_stats, |d| {
                    d.pt(px(logo_size + 12.))
                        .pb(px(footer_h + 16.))
                        .px(px(12.))
                })
                .children(rows)
        });

        let char_col = traits.map(|tr| {
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_center()
                .justify_center()
                .pb(px(if large { 24. } else { 22. }))
                .pt(px(if large { 36. } else { 20. }))
                .child(self.render_character_stack(tr, char_size))
        });

        // Vertical wordmark (`CHECKPOINT` along top-right or center-right divider in char+stats)
        let wordmark = div()
            .absolute()
            .top(px(8.))
            .when(char_and_stats, |d| d.left(px(width * 0.5 - 38.)))
            .when(!char_and_stats, |d| d.right(px(6.)))
            .px(px(4.))
            .py(px(2.))
            .bg(rgba(palette.primary))
            .text_size(px(if large { 11. } else { 8. }))
            .font_weight(FontWeight::BOLD)
            .text_color(black)
            .child("2026");

        let cta_el = cta_click.map(|cb| {
            let fetching = self.checkpoint_fetching;
            let lead: AnyElement = if fetching {
                checkpoint_spinner(black)
            } else {
                icon("arrow_large_right", 14., black).into_any_element()
            };
            div()
                .id(SharedString::from(format!("{id_prefix}-cta")))
                .absolute()
                .bottom(px(10.))
                .right(px(10.))
                .size(px(28.))
                .bg(rgba(palette.primary))
                .border_2()
                .border_color(black)
                .shadow(vec![BoxShadow {
                    color: black.into(),
                    offset: point(px(2.), px(2.)),
                    blur_radius: px(0.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(lead)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cb(this, cx);
                    cx.stop_propagation();
                }))
        });

        div()
            .id(SharedString::from(id_prefix))
            .relative()
            .w(px(width))
            .min_h(px(min_height))
            .bg(rgba(palette.secondary))
            .overflow_hidden()
            .flex()
            .when_some(texture_img, |d, im| {
                d.child(
                    img(im)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .opacity(0.45)
                        .object_fit(ObjectFit::Cover),
                )
            })
            // Content columns
            .children(char_col)
            .children(stats_col)
            // Top-left primary Clyde logo corner badge (`.logo_frvJop`)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(logo_size))
                    .bg(rgba(palette.primary))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("checkpoint", logo_icon, black)),
            )
            .child(wordmark)
            // Bottom-left primary `"CHECKPOINT"` footer ribbon (`.footer_bcgTHb`)
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .h(px(footer_h))
                    .pl(px(12.))
                    .pr(px(16.))
                    .bg(rgba(palette.primary))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(if large { 16. } else { 12. }))
                            .line_height(px(if large { 18. } else { 14. }))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(black)
                            .child(cp_str("CdU/PF").to_uppercase()),
                    ),
            )
            .children(cta_el)
            .into_any_element()
    }

    /// Renders a shared V2026 `CHECKPOINT_CARD` (component type 20, `version == 1`) in chat (`878358`).
    pub(crate) fn render_checkpoint_card_component(
        &self,
        data_val: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let traits = CheckpointTraits::from_json(&data_val["character"]);
        let stats = ParsedCardStats::from_json(&data_val["stats"]);
        let pal_id = data_val["card_color_palette"]
            .as_u64()
            .map(|v| v as u32)
            .filter(|&v| v > 0)
            .or_else(|| traits.as_ref().map(CheckpointTraits::palette_id))
            .unwrap_or(1);
        let palette = palette_for_id(pal_id);
        let cta: Option<CardCta> = if self.checkpoint_main_enabled() {
            Some(Box::new(|this, cx| {
                this.open_checkpoint_2026(false, false, false, cx);
            }))
        } else {
            None
        };
        let id = format!(
            "cp26-chat-card-{}-{}",
            pal_id,
            stats.as_ref().map(|s| s.num_messages_sent).unwrap_or(0)
        );
        self.render_checkpoint_card_surface(
            CardSurfaceSpec {
                traits: traits.as_ref(),
                stats: stats.as_ref(),
                palette,
                large: false,
                cta_click: cta,
                id_prefix: id,
            },
            cx,
        )
    }

    /// Renders a shared V2025 `CHECKPOINT_CARD` (component type 20, `version == 0`) in chat (`713235.js` `tu` + `816348.css`).
    pub(crate) fn render_checkpoint_card_v2025(
        &self,
        data_val: &Value,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let card_id = data_val["card_id"].as_u64().unwrap_or(0) as u32;
        let persona = v2025_persona(card_id);
        let black = rgba(0x000000ff);

        let msgs = data_val["num_messages_sent"].as_u64().unwrap_or(0);
        let voice_min = data_val["total_voice_minutes"]
            .as_f64()
            .map(|f| f.round() as u64)
            .or_else(|| data_val["total_voice_minutes"].as_u64())
            .unwrap_or(0);
        let emojis = data_val["num_emojis_sent"].as_u64().unwrap_or(0);
        let power_lvl = data_val["power_level"].as_u64().unwrap_or(0);
        let power_pct = data_val["power_level_percentile"].as_f64().unwrap_or(0.0);
        let power_bars = ((power_pct / 10.0).round() as usize).clamp(1, 9);

        let top_emoji = data_val.get("top_emoji").filter(|v| v.is_object());
        let top_game = data_val.get("top_game").filter(|v| v.is_object());
        let top_guild = data_val.get("top_guild").filter(|v| v.is_object());

        let art_key = format!("cp-v2025-art:{card_id}");
        let art_img = self.images.get(&art_key).cloned();
        let bg_img = self.images.get(V2025_ASSET_BG_KEY).cloned();

        let row = |lead: AnyElement, label: String| -> AnyElement {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().size(px(14.)).flex_none().flex().items_center().justify_center().child(lead))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(black)
                        .child(label),
                )
                .into_any_element()
        };

        let emoji_label = top_emoji
            .and_then(|e| e["emoji_name"].as_str())
            .filter(|s| !s.is_empty())
            .map(|n| {
                if top_emoji.and_then(|e| e["emoji_id"].as_str()).is_some() {
                    format!(":{n}:")
                } else {
                    n.to_owned()
                }
            })
            .unwrap_or_else(|| cp_str("fn+gnp").to_owned());

        let game_label = top_game
            .and_then(|g| g["application_name"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| cp_str("26V/4h").to_owned());

        let guild_label = top_guild
            .and_then(|g| g["guild_name"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| cp_str("eoLmk1").to_owned());

        div()
            .id(SharedString::from(format!("cp25-chat-card-{card_id}-{msgs}")))
            .relative()
            .w(px(380.))
            .bg(rgba(persona.primary))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(8.))
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .relative()
                            .w(px(136.))
                            .h(px(152.))
                            .flex_none()
                            .px(px(8.))
                            .py(px(16.))
                            .bg(rgba(persona.primary))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(bg_img, |d, im| {
                                d.child(
                                    img(im)
                                        .absolute()
                                        .inset_0()
                                        .size_full()
                                        .opacity(0.35)
                                        .object_fit(ObjectFit::Cover),
                                )
                            })
                            .when_some(art_img, |d, im| {
                                d.child(img(im).h(px(120.)).object_fit(ObjectFit::Contain))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(8.))
                            .child(row(
                                icon("chat_bubble", 14., black).into_any_element(),
                                format_compact(msgs),
                            ))
                            .child(row(
                                icon("mic", 14., black).into_any_element(),
                                format_v2025_voice(voice_min),
                            ))
                            .child(row(
                                icon("reaction", 14., black).into_any_element(),
                                format_compact(emojis),
                            ))
                            .child(row(
                                icon("reaction", 14., black).into_any_element(),
                                emoji_label,
                            ))
                            .child(row(
                                icon("overlay_game_controller", 14., black).into_any_element(),
                                game_label,
                            ))
                            .child(row(
                                icon("discover_header_servers", 14., black).into_any_element(),
                                guild_label,
                            )),
                    ),
            )
            // Top-left clipped power bar container (`.powerContainer_YGli6m`)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .pt(px(8.))
                    .pb(px(4.))
                    .pl(px(8.))
                    .pr(px(12.))
                    .bg(rgba(persona.primary))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().flex().gap(px(2.)).children((0..10).map(|i| {
                        div()
                            .w(px(4.))
                            .h(px(10.))
                            .bg(black)
                            .opacity(if i >= power_bars { 0.3 } else { 1.0 })
                    })))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(black)
                            .child("LVL")
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format_compact(power_lvl)),
                            ),
                    ),
            )
            // Bottom footer (`.footer_YGli6m`)
            .child(
                div()
                    .p(px(8.))
                    .bg(rgba(persona.secondary_20))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(black)
                            .child(cp_str("CdU/PF").to_uppercase()),
                    ),
            )
            .into_any_element()
    }

    /// Requests all official CDN images needed for a V2026 or V2025 `CHECKPOINT_CARD` in chat (`components::wanted`).
    pub(crate) fn checkpoint_card_wanted_images(data_val: &Value) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if data_val["version"].as_u64() == Some(0) {
            let card_id = data_val["card_id"].as_u64().unwrap_or(0) as u32;
            let persona = v2025_persona(card_id);
            out.push((V2025_ASSET_BG_KEY.to_owned(), V2025_ASSET_BG_URL.to_owned()));
            out.push((format!("cp-v2025-art:{card_id}"), persona.art_url.to_owned()));
            return out;
        }
        out.push((CARD_TEXTURE_KEY.to_owned(), CARD_TEXTURE_URL.to_owned()));
        let traits = CheckpointTraits::from_json(&data_val["character"]);
        let pal_id = data_val["card_color_palette"]
            .as_u64()
            .map(|v| v as u32)
            .filter(|&v| v > 0)
            .or_else(|| traits.as_ref().map(CheckpointTraits::palette_id))
            .unwrap_or(1);
        let pal = palette_for_id(pal_id);
        out.push((
            format!("cp-recap-bg:{}", pal.id),
            pal.recap_card_bg_url.to_owned(),
        ));
        if let Some(tr) = &traits {
            for (k, u) in character_layers(tr) {
                out.push((k, format!("{u}?width=512&height=512&format=webp")));
            }
        }
        if let Some(st) = ParsedCardStats::from_json(&data_val["stats"]) {
            if let (Some(gid), Some(hash)) = (&st.top_guild_id, &st.top_guild_icon) {
                out.push((
                    format!("cp-guild:{gid}"),
                    format!("https://cdn.discordapp.com/icons/{gid}/{hash}.webp?size=64"),
                ));
            }
            if let Some(eid) = &st.top_emoji_id {
                out.push((
                    format!("cp-emoji:{eid}"),
                    format!("https://cdn.discordapp.com/emojis/{eid}.png?size=64"),
                ));
            }
            if let (Some(aid), Some(hash)) = (&st.top_game_id, &st.top_game_icon) {
                out.push((
                    format!("cp-game-icon:{aid}"),
                    format!("https://cdn.discordapp.com/app-icons/{aid}/{hash}.webp?size=64"),
                ));
            }
        }
        out
    }

    /// Official Checkpoint 2026 Full-Screen Interactive Layer (`323692.js`, `361158.js`, `535978.css`).
    /// Uses `.with_priority(15)` so it renders cleanly above app chrome and reminder pills (`toast_layer` is priority 3).
    pub(crate) fn checkpoint_2026_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cp = self.checkpoint_2026.as_ref()?;
        let now_ms = motion::now();
        let reduced = motion::reduced();
        let pal = cp.palette_for_slide();
        let primary = pal.primary;
        let shadow = pal.shadow;
        let grad_start = pal.gradient_start;

        // 150ms ease-in-out open/close transition (`535978.css`: opacity 0->1, scale 1.1->1.0; no scale when reduced).
        let open_t = if reduced {
            1.0
        } else {
            Ease::EaseInOut.apply(((now_ms - cp.opened_at_ms) / OVERLAY_TRANSITION_MS).clamp(0.0, 1.0)) as f32
        };
        let layer_t = if let Some(close_at) = cp.closing_at_ms {
            if reduced {
                0.0
            } else {
                1.0 - Ease::EaseInOut
                    .apply(((now_ms - close_at) / OVERLAY_TRANSITION_MS).clamp(0.0, 1.0))
                    as f32
            }
        } else {
            open_t
        };
        let layer_pose = Pose {
            scrim: layer_t,
            opacity: layer_t.clamp(0.0, 1.0),
            scale: if reduced { 1.0 } else { 1.1 - 0.1 * layer_t },
        };

        // Slide enter fade-in (`1437.js`: 350ms cubic-bezier(.33,1,.68,1)).
        let slide_t = if reduced {
            1.0
        } else {
            Ease::Bezier(0.33, 1.0, 0.68, 1.0)
                .apply(((now_ms - cp.slide_enter_ms) / SLIDE_ENTER_MS).clamp(0.0, 1.0)) as f32
        };

        // Top-left 46x46 APNG Clyde logo (`top: 29px, left: 29px`).
        let logo_name = format!("clyde-{}", pal.id);
        let logo_img = self.apng_or_static_image(&logo_name, now_ms);
        let top_left_logo = div()
            .id("cp26-clyde-logo")
            .absolute()
            .top(px(29.))
            .left(px(29.))
            .size(px(46.))
            .flex()
            .items_center()
            .justify_center()
            .when_some(logo_img, |d, im| {
                d.child(img(im).size(px(46.)).object_fit(ObjectFit::Contain))
            })
            .when(self.apng_or_static_image(&logo_name, now_ms).is_none(), |d| {
                d.child(icon("checkpoint", 32., rgba(primary)))
            });

        // Top-right 32x32 sharp controls (`top: 32px, right: 32px, gap: 10px`) + flush 120x32 volume slider.
        let gain = cp.effective_gain();
        let slider_open = cp.volume_slider_open;
        let muted = cp.muted;
        let top_right_controls = div()
            .absolute()
            .top(px(32.))
            .right(px(32.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .id("cp26-volume-wrap")
                    .flex()
                    .items_center()
                    .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                            cp.volume_slider_open = *inside;
                            cx.notify();
                        }
                    }))
                    .when(slider_open, |d| {
                        let fill_w = (100.0 * gain).clamp(0.0, 100.0);
                        d.child(
                            div()
                                .id("cp26-volume-slider")
                                .w(px(120.))
                                .h(px(32.))
                                .px(px(10.))
                                .bg(rgba(0x000000cc))
                                .border_t_1()
                                .border_b_1()
                                .border_l_1()
                                .border_color(rgba(primary))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                                            // Step cleanly across 5 volume stops or click position
                                            let next = if cp.muted || cp.volume < 0.25 {
                                                0.5
                                            } else if cp.volume < 0.75 {
                                                1.0
                                            } else {
                                                0.25
                                            };
                                            let _ = ev;
                                            cp.volume = next;
                                            cp.muted = false;
                                            CheckpointPrefs {
                                                volume: cp.volume,
                                                muted: cp.muted,
                                            }
                                            .save();
                                            this.sync_checkpoint_bgm();
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(100.))
                                        .h(px(4.))
                                        .bg(rgba(0xffffff33))
                                        .child(div().h_full().w(px(fill_w)).bg(rgba(primary))),
                                ),
                        )
                    })
                    .child(
                        top_control_button("cp26-mute-btn", primary)
                            .child(icon(
                                if muted || gain <= 0.001 {
                                    "plugin_uvs_muted"
                                } else {
                                    "plugin_uvs_speaker"
                                },
                                16.,
                                rgba(primary),
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(cp) = this.checkpoint_2026.as_mut() {
                                    cp.muted = !cp.muted;
                                    CheckpointPrefs {
                                        volume: cp.volume,
                                        muted: cp.muted,
                                    }
                                    .save();
                                    this.sync_checkpoint_bgm();
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            })),
                    ),
            )
            .child(
                top_control_button("cp26-close-btn", primary)
                    .child(icon("close", 16., rgba(primary)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_checkpoint_2026();
                        cx.notify();
                        cx.stop_propagation();
                    })),
            );

        // Slide content
        let slide_body: AnyElement = match cp.slide {
            CheckpointSlide::Home => self.render_slide_home(cp, cx),
            CheckpointSlide::CharacterUnavailable => self.render_slide_unavailable(cp),
            CheckpointSlide::Introduction => self.render_slide_intro(cp, now_ms),
            CheckpointSlide::VoiceIntro
            | CheckpointSlide::MessagesIntro
            | CheckpointSlide::ServersIntro
            | CheckpointSlide::EmojiIntro
            | CheckpointSlide::GamesIntro => self.render_slide_bridge(cp),
            CheckpointSlide::VoiceStats => self.render_slide_voice(cp, now_ms),
            CheckpointSlide::MessagesStats => self.render_slide_messages(cp, now_ms),
            CheckpointSlide::ServersStats => self.render_slide_servers(cp),
            CheckpointSlide::TopServerStats => self.render_slide_top_server(cp),
            CheckpointSlide::EmojiStats => self.render_slide_emoji(cp, now_ms, cx),
            CheckpointSlide::GamesStats => self.render_slide_games(cp),
            CheckpointSlide::GameTimeStats => self.render_slide_game_time(cp, now_ms),
            CheckpointSlide::SquadTransition => self.render_slide_squad_transition(),
            CheckpointSlide::Squad => self.render_slide_squad(cp),
            CheckpointSlide::Sidekick => self.render_slide_sidekick(cp, cx),
            CheckpointSlide::VoiceFace
            | CheckpointSlide::MessagesOutfit
            | CheckpointSlide::ServersHeadwear
            | CheckpointSlide::EmojiShoes
            | CheckpointSlide::GamesWearable
            | CheckpointSlide::GameTimeAura
            | CheckpointSlide::FinalizeCharacter => self.render_slide_lab(cp, now_ms, cx),
            CheckpointSlide::Summary => self.render_slide_summary(cp, cx),
            CheckpointSlide::Share => self.render_slide_share(cp, cx),
        };

        // 9-step icon-morphing progress bar (`nZ`, hidden on Home / Intro / Unavailable).
        let progress_bar = cp.slide.stage().map(|active_stage| {
            let slides = cp.slides();
            let items = CheckpointStage::ALL
                .into_iter()
                .filter(|&st| slides.iter().any(|s| s.stage() == Some(st)))
                .map(|stage| {
                    let is_active = stage == active_stage;
                    let is_hovered = cp.hovered_stage == Some(stage);
                    let unlocked = (stage as usize) <= cp.highest_stage_reached;
                    let show_icon = is_active || (is_hovered && unlocked);
                    let dot_color = if is_active || unlocked {
                        rgba(primary)
                    } else {
                        rgba(0xffffff33)
                    };
                    let btn = div()
                        .id(SharedString::from(format!("cp26-stage-{}", stage as usize)))
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(unlocked, |d| d.cursor_pointer())
                        .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                            if let Some(cp) = this.checkpoint_2026.as_mut() {
                                cp.hovered_stage = if *inside { Some(stage) } else { None };
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.checkpoint_jump_to_stage(stage, cx);
                            cx.stop_propagation();
                        }))
                        .child(if show_icon {
                            icon(stage.icon_name(), 16., rgba(primary)).into_any_element()
                        } else {
                            div().size(px(8.)).bg(dot_color).into_any_element()
                        });
                    if unlocked {
                        self.with_tip(
                            format!("cp26-stage-tip-{}", stage as usize),
                            Tip::text(stage.label(), Side::Top),
                            btn,
                            cx,
                        )
                        .into_any_element()
                    } else {
                        btn.into_any_element()
                    }
                });
            div()
                .absolute()
                .bottom(px(36.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(div().flex().items_center().gap(px(14.)).children(items))
        });

        // Bottom controls (`a4`, `753875.css`): hidden on Home.
        let show_bottom_nav = cp.slide != CheckpointSlide::Home;
        let has_prev = cp.prev_slide().is_some();
        let bottom_left = show_bottom_nav.then(|| {
            div()
                .absolute()
                .bottom(px(32.))
                .left(px(32.))
                .flex()
                .items_center()
                .gap(px(12.))
                .when(has_prev, |d| {
                    d.child(
                        brutalist_button("cp26-back-btn", primary, shadow, false, false)
                            .size(px(48.))
                            .child(icon("arrow_large_left", 20., rgba(primary)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checkpoint_go_back(cx);
                                cx.stop_propagation();
                            })),
                    )
                })
                .when(cp.slide == CheckpointSlide::Summary, |d| {
                    d.child(
                        brutalist_button("cp26-replay-btn", primary, shadow, false, false)
                            .h(px(48.))
                            .px(px(16.))
                            .gap(px(8.))
                            .child(icon("media_replay", 18., rgba(primary)))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(cp_str("u40i9u").to_uppercase()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.play_checkpoint_sfx("cp26-back", AUDIO_SFX_BACK);
                                this.goto_checkpoint_slide(CheckpointSlide::Home, cx);
                                cx.stop_propagation();
                            })),
                    )
                })
        });

        let bottom_right = show_bottom_nav.then(|| {
            let right_btn: Option<AnyElement> = match cp.slide {
                CheckpointSlide::FinalizeCharacter => Some(
                    brutalist_button("cp26-save-btn", primary, shadow, true, cp.saving)
                        .h(px(48.))
                        .px(px(22.))
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .child("SAVE"),
                        )
                        .child(icon("arrow_large_right", 18., rgba(0x000000ff)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_checkpoint_save(cx);
                            cx.stop_propagation();
                        }))
                        .into_any_element(),
                ),
                CheckpointSlide::Summary if cp.flow == CheckpointFlow::SharedData => Some(
                    brutalist_button("cp26-share-cta-btn", primary, shadow, true, false)
                        .h(px(48.))
                        .px(px(24.))
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .child(cp_str("T7cl+Y").to_uppercase()),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.checkpoint_advance(cx);
                            cx.stop_propagation();
                        }))
                        .into_any_element(),
                ),
                CheckpointSlide::Summary => None,
                CheckpointSlide::Share => Some(
                    brutalist_button("cp26-done-btn", primary, shadow, true, false)
                        .h(px(48.))
                        .px(px(22.))
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .child("DONE"),
                        )
                        .child(icon("arrow_large_right", 18., rgba(0x000000ff)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_checkpoint_2026();
                            cx.notify();
                            cx.stop_propagation();
                        }))
                        .into_any_element(),
                ),
                _ => cp.next_slide().map(|_| {
                    brutalist_button("cp26-next-btn", primary, shadow, false, false)
                        .size(px(48.))
                        .child(icon("arrow_large_right", 20., rgba(primary)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.checkpoint_advance(cx);
                            cx.stop_propagation();
                        }))
                        .into_any_element()
                }),
            };
            div()
                .absolute()
                .bottom(px(32.))
                .right(px(32.))
                .children(right_btn)
        });

        let root_bg = linear_gradient(
            180.,
            linear_color_stop(rgba(grad_start), 0.0),
            linear_color_stop(rgba(0x000000ff), 0.92),
        );

        let overlay = div()
            .id("checkpoint-2026-overlay")
            .posed(layer_pose)
            .absolute()
            .inset_0()
            .bg(rgba(0x000000ff))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().absolute().inset_0().bg(root_bg).opacity(0.92))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(slide_t)
                    .child(slide_body),
            )
            .child(top_left_logo)
            .child(top_right_controls)
            .children(progress_bar)
            .children(bottom_left)
            .children(bottom_right);

        Some(deferred(overlay).with_priority(15).into_any_element())
    }

    fn render_slide_home(&self, _cp: &CheckpointState, cx: &mut Context<Self>) -> AnyElement {
        let username = self
            .stores
            .current_user
            .as_ref()
            .map(|u| {
                u.global_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&u.username)
                    .to_owned()
            })
            .unwrap_or_else(|| "friend".to_owned());

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .pt(px(120.))
            .pb(px(32.))
            .px(px(48.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(20.))
                    .child(
                        div()
                            .text_size(px(108.))
                            .line_height(px(104.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(rgba(CYAN_PRIMARY))
                            .child("CHECKPOINT"),
                    )
                    .child(
                        div()
                            .text_size(px(22.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(cp_fmt("xhZ23b", &[("username", &username)])),
                    )
                    .child(
                        brutalist_button("cp26-home-start", CYAN_PRIMARY, CYAN_SHADOW, false, false)
                            .mt(px(20.))
                            .h(px(56.))
                            .px(px(36.))
                            .gap(px(14.))
                            .child(icon("clips_play", 20., rgba(CYAN_PRIMARY)))
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .child("START"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checkpoint_advance(cx);
                                cx.stop_propagation();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgba(0xdfdfdf99))
                            .child(cp_str("hcNhyq")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgba(0xdfdfdfcc))
                            .child(cp_fmt("g476ZL", &[("name", "Exyl")])),
                    ),
            )
            .into_any_element()
    }

    fn render_slide_unavailable(&self, cp: &CheckpointState) -> AnyElement {
        let msg = if cp.flow == CheckpointFlow::SharedData {
            cp_str("vcRnnQ")
        } else {
            cp_str("crKDpM")
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .px(px(64.))
            .child(
                div()
                    .text_size(px(88.))
                    .line_height(px(88.))
                    .font_weight(FontWeight::BLACK)
                    .text_color(rgba(CYAN_PRIMARY))
                    .child("2026"),
            )
            .child(
                div()
                    .max_w(px(640.))
                    .text_center()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(msg),
            )
            .into_any_element()
    }

    fn render_slide_intro(&self, cp: &CheckpointState, now_ms: f64) -> AnyElement {
        let globe_img = self.apng_or_static_image("globe", now_ms);
        let subtitle = if cp.flow == CheckpointFlow::SharedData {
            cp_str("7YmUVu")
        } else {
            cp_str("Fyr+NW")
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .px(px(64.))
            .when_some(globe_img, |d, im| {
                d.child(img(im).size(px(180.)).object_fit(ObjectFit::Contain))
            })
            .child(
                div()
                    .text_size(px(124.))
                    .line_height(px(118.))
                    .font_weight(FontWeight::BLACK)
                    .text_color(rgba(CYAN_PRIMARY))
                    .child("2026"),
            )
            .child(
                div()
                    .max_w(px(640.))
                    .text_center()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(subtitle),
            )
            .when(cp.flow == CheckpointFlow::NoSharedData, |d| {
                d.child(
                    div()
                        .max_w(px(560.))
                        .text_center()
                        .text_size(px(14.))
                        .text_color(rgba(0xdfdfdf99))
                        .child(cp_str("2GRr6H")),
                )
            })
            .into_any_element()
    }

    fn render_slide_bridge(&self, cp: &CheckpointState) -> AnyElement {
        let text = match cp.slide {
            CheckpointSlide::VoiceIntro => cp_str("X8/G/o"),
            CheckpointSlide::MessagesIntro => cp_str("kF+Y3a"),
            CheckpointSlide::ServersIntro => cp_str("Xg82Gy"),
            CheckpointSlide::EmojiIntro => cp_str("y8Sr8J"),
            CheckpointSlide::GamesIntro => cp_str("LQiFqJ"),
            _ => "",
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(80.))
            .child(
                div()
                    .max_w(px(760.))
                    .text_center()
                    .text_size(px(30.))
                    .line_height(px(38.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(text),
            )
            .into_any_element()
    }

    fn render_slide_voice(&self, cp: &CheckpointState, now_ms: f64) -> AnyElement {
        let bg_anim = self.apng_or_static_image("voice-bg", now_ms);
        let personal = cp.stats.has_voice();
        let (big_num, label, sub, top_badge) = if personal {
            let pct = top_percent(cp.stats.voice_percentile);
            let sub = match pct {
                Some(p) => cp_fmt("5vpcvA", &[("percent", &p.to_string())]),
                None => cp_str("Y3poDW").to_owned(),
            };
            (
                format_num(cp.stats.voice_minutes),
                cp_str("3/T12E").to_uppercase(),
                sub,
                pct,
            )
        } else {
            let peak = format_peak_hour(cp.stats.global.voice_peak_hour_utc.unwrap_or(20));
            (
                peak,
                cp_str("ZCwB8J").to_uppercase(),
                cp_str("huiTne").to_owned(),
                None,
            )
        };

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .when_some(bg_anim, |d, im| {
                d.child(
                    img(im)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .opacity(0.45)
                        .object_fit(ObjectFit::Cover),
                )
            })
            .child(self.stat_hero_block("mic", &big_num, &label, &sub, top_badge))
            .into_any_element()
    }

    fn render_slide_messages(&self, cp: &CheckpointState, now_ms: f64) -> AnyElement {
        let anim_img = self.apng_or_static_image("messages", now_ms);
        let personal = cp.stats.has_messages();
        let (big_num, label, sub, top_badge) = if personal {
            let pct = top_percent(cp.stats.messages_percentile);
            let sub = match pct {
                Some(p) => cp_fmt("TOMBAW", &[("percent", &p.to_string())]),
                None => cp_str("cYCqz8").to_owned(),
            };
            (
                format_num(cp.stats.messages_sent),
                cp_str("hhh11L").to_uppercase(),
                sub,
                pct,
            )
        } else {
            let words = cp.stats.global.words_sent.max(1);
            let copies = format_compact(words / 87_765);
            (
                format_compact(words),
                cp_str("2BuyVC").to_uppercase(),
                cp_fmt(
                    "bAxEs2",
                    &[("numWords", &format_compact(words)), ("numCopies", &copies)],
                ),
                None,
            )
        };

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .when_some(anim_img, |d, im| {
                d.child(img(im).w(px(360.)).h(px(140.)).object_fit(ObjectFit::Contain))
            })
            .child(self.stat_hero_block("chat_bubble", &big_num, &label, &sub, top_badge))
            .into_any_element()
    }

    fn stat_hero_block(
        &self,
        icon_name: &str,
        big_value: &str,
        label: &str,
        subtitle: &str,
        top_badge: Option<u32>,
    ) -> AnyElement {
        div()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .px(px(48.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(icon_name, 22., rgba(CYAN_PRIMARY)))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(rgba(CYAN_PRIMARY))
                            .child(label.to_owned()),
                    ),
            )
            .child(
                div()
                    .text_size(px(92.))
                    .line_height(px(96.))
                    .font_weight(FontWeight::BLACK)
                    .text_color(rgba(0xffffffff))
                    .child(big_value.to_owned()),
            )
            .when_some(top_badge, |d, pct| {
                d.child(
                    div()
                        .px(px(12.))
                        .py(px(4.))
                        .bg(rgba(CYAN_PRIMARY))
                        .text_size(px(13.))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_color(rgba(0x000000ff))
                        .child(cp_fmt("fOGKA4", &[("percent", &pct.to_string())]).to_uppercase()),
                )
            })
            .child(
                div()
                    .max_w(px(640.))
                    .text_center()
                    .text_size(px(18.))
                    .line_height(px(26.))
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(subtitle.to_owned()),
            )
            .into_any_element()
    }

    fn render_slide_servers(&self, cp: &CheckpointState) -> AnyElement {
        let personal = cp.stats.has_guilds();
        let guilds: &[CheckpointGuild] = if personal {
            &cp.stats.guilds
        } else {
            &cp.stats.global.guilds
        };
        let subtitle = if personal {
            cp_str("IN1DaS")
        } else {
            cp_str("bhnqop")
        };

        let cards = guilds.iter().take(4).enumerate().map(|(idx, g)| {
            let icon_img = self.images.get(&format!("cp-guild:{}", g.id)).cloned();
            let is_top = idx == 0;
            let icon_sz = if is_top { 104.0 } else { 76.0 };
            let initials = g
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "S".to_owned());
            div()
                .relative()
                .w(px(420.))
                .min_h(px(if is_top { 128. } else { 96. }))
                .bg(rgba(CARD_SERVER_BG))
                .border_1()
                .border_color(rgba(CYAN_PRIMARY))
                .flex()
                .items_center()
                .justify_between()
                .pl(px(18.))
                .pr(px(12.))
                .py(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .flex_1()
                        .min_w(px(0.))
                        .pr(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .px(px(8.))
                                        .py(px(2.))
                                        .bg(rgba(CYAN_PRIMARY))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .text_color(rgba(0x000000ff))
                                        .child(format!("#{}", idx + 1)),
                                )
                                .when(is_top && personal, |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgba(CYAN_PRIMARY))
                                            .child(cp_str("Mb5E6r").to_uppercase()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(if is_top { 22. } else { 18. }))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgba(0xffffffff))
                                .child(g.name.clone()),
                        ),
                )
                .child(
                    div()
                        .size(px(icon_sz))
                        .flex_none()
                        .bg(rgba(0x071a20ff))
                        .border_1()
                        .border_color(rgba(CYAN_PRIMARY))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .when_some(icon_img, |d, im| {
                            d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                        })
                        .when(self.images.get(&format!("cp-guild:{}", g.id)).is_none(), |d| {
                            d.child(
                                div()
                                    .text_size(px(30.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(initials),
                            )
                        }),
                )
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .px(px(64.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(36.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(rgba(CYAN_PRIMARY))
                            .child(cp_str("FroqRf").to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .max_w(px(880.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(16.))
                    .children(cards),
            )
            .into_any_element()
    }

    fn render_slide_top_server(&self, cp: &CheckpointState) -> AnyElement {
        let Some(top) = cp.stats.guilds.first() else {
            return div().into_any_element();
        };
        let pct = top_percent(top.days_percentile);
        let sub = match pct {
            Some(p) => cp_fmt(
                "BRQODX",
                &[
                    ("numDays", &top.days.to_string()),
                    ("percent", &p.to_string()),
                ],
            ),
            None => cp_fmt("nLCUQ4", &[("numDays", &top.days.to_string())]),
        };
        let icon_img = self.images.get(&format!("cp-guild:{}", top.id)).cloned();
        let initials = top
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "S".to_owned());

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(48.))
            .px(px(80.))
            .child(
                div()
                    .relative()
                    .size(px(270.))
                    .bg(rgba(CARD_SERVER_BG))
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .shadow(vec![BoxShadow {
                        color: rgba(CYAN_SHADOW).into(),
                        offset: point(px(6.), px(6.)),
                        blur_radius: px(0.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .when_some(icon_img, |d, im| {
                        d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                    })
                    .when(self.images.get(&format!("cp-guild:{}", top.id)).is_none(), |d| {
                        d.child(
                            div()
                                .text_size(px(80.))
                                .font_weight(FontWeight::BLACK)
                                .text_color(rgba(CYAN_PRIMARY))
                                .child(initials),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .px(px(12.))
                            .py(px(6.))
                            .bg(rgba(CYAN_PRIMARY))
                            .text_size(px(14.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(rgba(0x000000ff))
                            .child("#1"),
                    ),
            )
            .child(
                div()
                    .max_w(px(500.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(rgba(CYAN_PRIMARY))
                            .child(cp_str("43M941").to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(42.))
                            .line_height(px(46.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(rgba(0xffffffff))
                            .child(top.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(px(56.))
                                    .font_weight(FontWeight::BLACK)
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(format_num(top.days)),
                            )
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgba(CHECKPOINT_WHITE))
                                    .child(cp_str("M+a+t1").to_uppercase()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(px(24.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(sub),
                    ),
            )
            .into_any_element()
    }

    fn render_slide_emoji(
        &self,
        cp: &CheckpointState,
        now_ms: f64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let personal = cp.stats.has_emojis();
        let emojis: &[CheckpointEmoji] = if personal {
            &cp.stats.emojis
        } else {
            &cp.stats.global.emojis
        };
        let active_idx = cp.active_emoji_idx.min(emojis.len().saturating_sub(1));
        let active = emojis.get(active_idx);
        let active_img = active
            .and_then(|e| self.images.get(&checkpoint_emoji_key(e)).cloned())
            .map(ImageSource::Image);
        let active_unicode = active
            .filter(|e| e.id.is_none())
            .map(|e| e.name.clone())
            .unwrap_or_default();

        let (big_num, sub, pct) = if personal {
            let p = top_percent(cp.stats.emojis_percentile);
            let s = match p {
                Some(pct) => cp_fmt("I1qKWG", &[("percent", &pct.to_string())]),
                None => cp_str("NFptic").to_owned(),
            };
            (format_num(cp.stats.emojis_sent), s, p)
        } else {
            let total = format_compact(cp.stats.global.emojis_sent.max(1));
            (
                total.clone(),
                cp_fmt("660/Rr", &[("numEmojis", &total)]),
                None,
            )
        };

        let cube = div()
            .id("cp26-emoji-cube")
            .cursor_grab()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, _| {
                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                        cp.cube_drag_origin =
                            Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if let Some(cp) = this.checkpoint_2026.as_mut()
                    && let Some((ox, oy)) = cp.cube_drag_origin
                {
                    let dx = f32::from(ev.position.x) - ox;
                    let dy = f32::from(ev.position.y) - oy;
                    cp.cube_yaw_offset += (dx as f64) * 0.012;
                    cp.cube_pitch_offset += (dy as f64) * 0.012;
                    cp.cube_drag_origin =
                        Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                        cp.cube_drag_origin = None;
                    }
                }),
            )
            .child(emoji_cube_canvas(
                now_ms,
                cp.cube_yaw_offset,
                cp.cube_pitch_offset,
                active_unicode,
                active_img,
                motion::reduced(),
            ));

        let pills = emojis.iter().take(5).enumerate().map(|(i, e)| {
            let selected = i == active_idx;
            let e_img = self.images.get(&checkpoint_emoji_key(e)).cloned();
            let e_label = if e.id.is_some() {
                format!(":{}", e.name)
            } else {
                e.name.clone()
            };
            brutalist_button(
                SharedString::from(format!("cp26-emoji-pill-{i}")),
                CYAN_PRIMARY,
                CYAN_SHADOW,
                selected,
                false,
            )
            .h(px(44.))
            .px(px(14.))
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .child(format!("#{}", i + 1)),
            )
            .when_some(e_img, |d, im| {
                d.child(img(im).size(px(22.)).object_fit(ObjectFit::Contain))
            })
            .when(e.id.is_none(), |d| {
                d.child(div().text_size(px(20.)).child(e_label))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(cp) = this.checkpoint_2026.as_mut() {
                    cp.active_emoji_idx = i;
                    this.play_checkpoint_sfx("cp26-select", AUDIO_SFX_OPTION_SELECT);
                    cx.notify();
                }
                cx.stop_propagation();
            }))
        });

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(48.))
            .px(px(72.))
            .child(cube)
            .child(
                div()
                    .max_w(px(540.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon("reaction", 22., rgba(CYAN_PRIMARY)))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(cp_str("ZTDCIv").to_uppercase()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(72.))
                            .line_height(px(74.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(rgba(0xffffffff))
                            .child(big_num),
                    )
                    .when_some(pct, |d, p| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(3.))
                                .bg(rgba(CYAN_PRIMARY))
                                .text_size(px(12.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(rgba(0x000000ff))
                                .child(cp_fmt("fOGKA4", &[("percent", &p.to_string())]).to_uppercase()),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(px(24.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(sub),
                    )
                    .child(div().flex().flex_wrap().gap(px(10.)).children(pills)),
            )
            .into_any_element()
    }

    fn render_slide_games(&self, cp: &CheckpointState) -> AnyElement {
        let personal = cp.stats.has_games();
        let header_sub = if personal {
            match top_percent(cp.stats.games_percentile) {
                Some(p) => cp_fmt("VjXwW9", &[("percent", &p.to_string())]),
                None => cp_str("aJMJ6b").to_owned(),
            }
        } else {
            cp_str("0oDeiM").to_owned()
        };

        let cards: Vec<AnyElement> = if personal {
            cp.stats
                .games
                .iter()
                .take(4)
                .enumerate()
                .map(|(idx, g)| {
                    let is_first = idx == 0;
                    let w = if is_first { 196.0 } else { 156.0 };
                    let h = if is_first { 256.0 } else { 208.0 };
                    let cover = self.images.get(&format!("cp-game:{}", g.id)).cloned();
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .relative()
                                .w(px(w))
                                .h(px(h))
                                .bg(rgba(0x071e24ff))
                                .border_2()
                                .border_color(rgba(CYAN_PRIMARY))
                                .shadow(vec![BoxShadow {
                                    color: rgba(CYAN_SHADOW).into(),
                                    offset: point(px(6.), px(6.)),
                                    blur_radius: px(0.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .overflow_hidden()
                                .when_some(cover, |d, im| {
                                    d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                                })
                                .when(self.images.get(&format!("cp-game:{}", g.id)).is_none(), |d| {
                                    d.flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("overlay_game_controller", 44., rgba(CYAN_PRIMARY)))
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .bg(rgba(CYAN_PRIMARY))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .text_color(rgba(0x000000ff))
                                        .child(format!("#{}", idx + 1)),
                                ),
                        )
                        .child(
                            div()
                                .max_w(px(w))
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgba(0xffffffff))
                                .child(g.name.clone()),
                        )
                        .when(g.sessions > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(cp_fmt(
                                        "MugpMu",
                                        &[("numSessions", &format_num(g.sessions))],
                                    )),
                            )
                        })
                        .into_any_element()
                })
                .collect()
        } else {
            let categories = [
                (cp_str("b4s18j"), cp.stats.global.games_popular.as_ref()),
                (cp_str("DcxpNj"), cp.stats.global.games_new.as_ref()),
                (cp_str("OAUTki"), cp.stats.global.games_indie.as_ref()),
                (cp_str("M1L00s"), cp.stats.global.games_watched.as_ref()),
            ];
            categories
                .into_iter()
                .filter_map(|(cat, maybe_g)| {
                    let g = maybe_g?;
                    let cover = self.images.get(&format!("cp-game:{}", g.id)).cloned();
                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .bg(rgba(CYAN_PRIMARY))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(rgba(0x000000ff))
                                    .child(cat.to_uppercase()),
                            )
                            .child(
                                div()
                                    .w(px(164.))
                                    .h(px(216.))
                                    .bg(rgba(0x071e24ff))
                                    .border_2()
                                    .border_color(rgba(CYAN_PRIMARY))
                                    .shadow(vec![BoxShadow {
                                        color: rgba(CYAN_SHADOW).into(),
                                        offset: point(px(5.), px(5.)),
                                        blur_radius: px(0.),
                                        spread_radius: px(0.),
                                        inset: false,
                                    }])
                                    .overflow_hidden()
                                    .when_some(cover, |d, im| {
                                        d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                                    })
                                    .when(self.images.get(&format!("cp-game:{}", g.id)).is_none(), |d| {
                                        d.flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon("overlay_game_controller", 40., rgba(CYAN_PRIMARY)))
                                    }),
                            )
                            .child(
                                div()
                                    .max_w(px(164.))
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgba(0xffffffff))
                                    .child(g.name.clone()),
                            )
                            .into_any_element(),
                    )
                })
                .collect()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(24.))
            .px(px(56.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .when(personal, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .text_size(px(56.))
                                        .font_weight(FontWeight::BLACK)
                                        .text_color(rgba(CYAN_PRIMARY))
                                        .child(format_num(cp.stats.total_games_played)),
                                )
                                .child(
                                    div()
                                        .text_size(px(20.))
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .text_color(rgba(0xffffffff))
                                        .child(cp_str("HM2fjf").to_uppercase()),
                                ),
                        )
                    })
                    .child(
                        div()
                            .max_w(px(680.))
                            .text_center()
                            .text_size(px(16.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(header_sub),
                    ),
            )
            .child(div().flex().items_end().justify_center().gap(px(20.)).children(cards))
            .into_any_element()
    }

    fn render_slide_game_time(&self, cp: &CheckpointState, now_ms: f64) -> AnyElement {
        let anim_img = self.apng_or_static_image("gametime", now_ms);
        let personal = cp.stats.has_game_time();
        let (big_num, label, sub, pct) = if personal {
            let p = top_percent(cp.stats.days_played_percentile);
            let s = match p {
                Some(pct) => cp_fmt("4FXB/m", &[("percent", &pct.to_string())]),
                None => cp_fmt("iCKjh6", &[("numDays", &cp.stats.total_days_played.to_string())]),
            };
            (
                format_num(cp.stats.total_days_played),
                cp_str("4N5p4D").to_uppercase(),
                s,
                p,
            )
        } else {
            let users = cp.stats.global.users_played_every_day;
            let s = if users > 0 {
                cp_fmt("N32w+2", &[("numUsers", &format_num(users))])
            } else {
                cp_str("7nfXWu").to_owned()
            };
            (
                format_num(users),
                cp_str("dx4+NI").to_uppercase(),
                s,
                None,
            )
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .when_some(anim_img, |d, im| {
                d.child(img(im).w(px(360.)).h(px(150.)).object_fit(ObjectFit::Contain))
            })
            .child(self.stat_hero_block("overlay_game_controller", &big_num, &label, &sub, pct))
            .into_any_element()
    }

    fn render_slide_squad_transition(&self) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(80.))
            .child(
                div()
                    .max_w(px(740.))
                    .text_center()
                    .text_size(px(32.))
                    .line_height(px(42.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(cp_str("6RSp5q")),
            )
            .into_any_element()
    }

    fn render_slide_squad(&self, cp: &CheckpointState) -> AnyElement {
        let cards = cp.stats.squad.iter().take(6).map(|p| {
            let av = self.images.get(&format!("cp-avatar:{}", p.id)).cloned();
            let initial = p
                .display_name()
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_owned());
            div()
                .w(px(160.))
                .p(px(14.))
                .bg(rgba(CARD_SERVER_BG))
                .border_1()
                .border_color(rgba(CYAN_PRIMARY))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(84.))
                        .rounded_full()
                        .border_2()
                        .border_color(rgba(CYAN_PRIMARY))
                        .bg(rgba(0x071a20ff))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(av, |d, im| {
                            d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                        })
                        .when(self.images.get(&format!("cp-avatar:{}", p.id)).is_none(), |d| {
                            d.child(
                                div()
                                    .text_size(px(30.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(initial),
                            )
                        }),
                )
                .child(
                    div()
                        .max_w(px(136.))
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgba(0xffffffff))
                        .child(p.display_name().to_owned()),
                )
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(24.))
            .px(px(64.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(38.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(rgba(CYAN_PRIMARY))
                            .child(cp_str("OSo1fB").to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(17.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(cp_str("EqdLDd")),
                    ),
            )
            .child(
                div()
                    .max_w(px(840.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(16.))
                    .children(cards),
            )
            .into_any_element()
    }

    fn render_slide_sidekick(&self, cp: &CheckpointState, cx: &mut Context<Self>) -> AnyElement {
        let Some(sk) = &cp.stats.sidekick else {
            return div().into_any_element();
        };
        let av = self.images.get(&format!("cp-avatar:{}", sk.user.id)).cloned();
        let initial = sk
            .user
            .display_name()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_owned());

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .px(px(64.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(rgba(CYAN_PRIMARY))
                    .child(cp_str("X4EiRH").to_uppercase()),
            )
            .child(
                div()
                    .size(px(124.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .bg(rgba(0x071a20ff))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(av, |d, im| {
                        d.child(img(im).size_full().object_fit(ObjectFit::Cover))
                    })
                    .when(self.images.get(&format!("cp-avatar:{}", sk.user.id)).is_none(), |d| {
                        d.child(
                            div()
                                .text_size(px(46.))
                                .font_weight(FontWeight::BLACK)
                                .text_color(rgba(CYAN_PRIMARY))
                                .child(initial),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(36.))
                    .font_weight(FontWeight::BLACK)
                    .text_color(rgba(0xffffffff))
                    .child(sk.user.display_name().to_owned()),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(cp_str("/ctmGw")),
            )
            .child(
                div()
                    .flex()
                    .gap(px(20.))
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .bg(rgba(CARD_SERVER_BG))
                            .border_1()
                            .border_color(rgba(CYAN_PRIMARY))
                            .text_size(px(13.))
                            .text_color(rgba(0xffffffff))
                            .child(format!(
                                "{} {}",
                                format_num(sk.messages),
                                cp_str("J0fVII")
                            )),
                    )
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .bg(rgba(CARD_SERVER_BG))
                            .border_1()
                            .border_color(rgba(CYAN_PRIMARY))
                            .text_size(px(13.))
                            .text_color(rgba(0xffffffff))
                            .child(format!(
                                "{} {}",
                                format_num(sk.voice_minutes),
                                cp_str("3/T12E")
                            )),
                    ),
            )
            // Editable special message box (`323692.js` `ry`) with cycle preset + Send button
            .child(
                div()
                    .w(px(520.))
                    .p(px(12.))
                    .bg(rgba(0x000000cc))
                    .border_2()
                    .border_color(rgba(if cp.sidekick_editing {
                        0xffffffff
                    } else {
                        CYAN_PRIMARY
                    }))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("cp26-sidekick-input")
                            .flex_1()
                            .min_w(px(0.))
                            .cursor_text()
                            .text_size(px(14.))
                            .text_color(rgba(if cp.sidekick_text.is_empty() {
                                0xdfdfdf66
                            } else {
                                0xffffffff
                            }))
                            .child(if cp.sidekick_text.is_empty() {
                                cp_str("//ZYM/").to_owned()
                            } else if cp.sidekick_editing {
                                format!("{}|", cp.sidekick_text)
                            } else {
                                cp.sidekick_text.clone()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(cp) = this.checkpoint_2026.as_mut() {
                                    cp.sidekick_editing = true;
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            })),
                    )
                    .child(
                        top_control_button("cp26-sidekick-cycle", CYAN_PRIMARY)
                            .child(icon("media_replay", 14., rgba(CYAN_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(cp) = this.checkpoint_2026.as_mut() {
                                    cp.sidekick_preset_idx =
                                        (cp.sidekick_preset_idx + 1) % SIDEKICK_PRESETS.len();
                                    cp.sidekick_text =
                                        cp_str(SIDEKICK_PRESETS[cp.sidekick_preset_idx]).to_owned();
                                    cp.sidekick_dm_sent = false;
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            })),
                    )
                    .child(
                        brutalist_button(
                            "cp26-sidekick-send",
                            CYAN_PRIMARY,
                            CYAN_SHADOW,
                            true,
                            cp.sidekick_dm_sent,
                        )
                        .size(px(34.))
                        .child(icon(
                            if cp.sidekick_dm_sent {
                                "circle_check"
                            } else {
                                "send_message"
                            },
                            15.,
                            rgba(0x000000ff),
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.send_sidekick_dm(cx);
                            cx.stop_propagation();
                        })),
                    ),
            )
            .into_any_element()
    }

    /// Official Character Builder & Finalize Lab (`tU`, `tX`, `ag`, `am`, `616090.css`).
    /// Picker is on the LEFT (`padding-left: max(32px, 10%)`), Lab backdrop + Character is on the RIGHT!
    fn render_slide_lab(
        &self,
        cp: &CheckpointState,
        now_ms: f64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_finalize = cp.slide == CheckpointSlide::FinalizeCharacter;
        let active_tab = cp.slide.trait_tab().unwrap_or(cp.active_finalize_tab);
        let opts = options_for_tab(active_tab, cp.traits.outfit);
        let selected_id = cp.traits.get(active_tab);

        let earned_count = opts
            .iter()
            .filter(|o| {
                o.id != 0 && trait_status(active_tab, o, &cp.stats, cp.has_nitro) == TraitStatus::Unlocked
            })
            .count();
        let total_count = opts.iter().filter(|o| o.id != 0).count();

        let focused_opt = cp
            .hovered_trait_id
            .and_then(|hid| opts.iter().copied().find(|o| o.id == hid))
            .or_else(|| opts.iter().copied().find(|o| o.id == selected_id))
            .or_else(|| opts.first().copied());

        // Finalize tab strip: BASE, COLORWAY, OUTFIT, MORE > dropdown (`503235.js` `IS`, `kB`).
        let finalize_tabs = is_finalize.then(|| {
            let more_selected = TraitTab::MORE.contains(&active_tab);
            let more_label = if more_selected {
                active_tab.label()
            } else {
                cp_str("iXpQc+")
            };
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(8.))
                .mb(px(12.))
                .children(TraitTab::PRIMARY.into_iter().map(|tab| {
                    let on = tab == active_tab;
                    brutalist_button(
                        SharedString::from(format!("cp26-tab-{}", tab.kind_key())),
                        CYAN_PRIMARY,
                        CYAN_SHADOW,
                        on,
                        false,
                    )
                    .h(px(34.))
                    .px(px(12.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .child(tab.label().to_uppercase())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                            cp.active_finalize_tab = tab;
                            cp.more_dropdown_open = false;
                            cp.hovered_trait_id = None;
                            this.play_checkpoint_sfx("cp26-select", AUDIO_SFX_OPTION_SELECT);
                            this.request_checkpoint_assets(cx);
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                }))
                .child(
                    brutalist_button(
                        "cp26-tab-more",
                        CYAN_PRIMARY,
                        CYAN_SHADOW,
                        more_selected || cp.more_dropdown_open,
                        false,
                    )
                    .h(px(34.))
                    .px(px(12.))
                    .gap(px(6.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .child(more_label.to_uppercase())
                    .child(icon(
                        "chevron_down",
                        12.,
                        rgba(if more_selected || cp.more_dropdown_open {
                            0x000000ff
                        } else {
                            CYAN_PRIMARY
                        }),
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                            cp.more_dropdown_open = !cp.more_dropdown_open;
                            cx.notify();
                        }
                        cx.stop_propagation();
                    })),
                )
                .when(cp.more_dropdown_open, |d| {
                    d.child(
                        div()
                            .id("cp26-more-dropdown")
                            .absolute()
                            .top(px(40.))
                            .right_0()
                            .w(px(164.))
                            .bg(rgba(0x000000f2))
                            .border_2()
                            .border_color(rgba(CYAN_PRIMARY))
                            .shadow(vec![BoxShadow {
                                color: rgba(CYAN_SHADOW).into(),
                                offset: point(px(4.), px(4.)),
                                blur_radius: px(0.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                            .flex()
                            .flex_col()
                            .children(TraitTab::MORE.into_iter().map(|tab| {
                                let on = tab == active_tab;
                                div()
                                    .id(SharedString::from(format!("cp26-more-{}", tab.kind_key())))
                                    .h(px(34.))
                                    .px(px(12.))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(rgba(if on { CYAN_PRIMARY } else { 0x00000000 }))
                                    .text_color(rgba(if on { 0x000000ff } else { CYAN_PRIMARY }))
                                    .hover(|s| s.bg(rgba(0x34e2f133)))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(tab.label().to_uppercase())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                                            cp.active_finalize_tab = tab;
                                            cp.more_dropdown_open = false;
                                            cp.hovered_trait_id = None;
                                            this.play_checkpoint_sfx(
                                                "cp26-select",
                                                AUDIO_SFX_OPTION_SELECT,
                                            );
                                            this.request_checkpoint_assets(cx);
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }))
                            })),
                    )
                })
        });

        // Sharp 72x80 trait tiles (`gap: 12px`) with top-left rarity triangle / Nitro icon (`616090.css`).
        let kind = active_tab.kind_key();
        let tiles = opts.iter().map(|&opt| {
            let status = trait_status(active_tab, opt, &cp.stats, cp.has_nitro);
            let is_selected = opt.id == selected_id
                || (active_tab == TraitTab::Outfit
                    && opt.id != 0
                    && OUTFITS
                        .iter()
                        .find(|o| o.id == selected_id)
                        .map(|o| o.outfit_group == opt.outfit_group)
                        .unwrap_or(false));
            let dimmed = matches!(status, TraitStatus::Locked | TraitStatus::NitroLocked);
            let thumb = self.images.get(&thumb_key(kind, opt.id)).cloned();
            let opt_id = opt.id;

            let badge: Option<AnyElement> = if !active_tab.shows_rarity_badge() {
                None
            } else {
                match opt.rarity {
                    Some(Rarity::Nitro) => Some(
                        div()
                            .absolute()
                            .top(px(4.))
                            .left(px(4.))
                            .child(icon("nitro_wheel", 14., rgba(Rarity::Nitro.color_rgba())))
                            .into_any_element(),
                    ),
                    Some(r) => Some(
                        div()
                            .absolute()
                            .top(px(4.))
                            .left(px(4.))
                            .size(px(8.))
                            .bg(rgba(r.color_rgba()))
                            .into_any_element(),
                    ),
                    None => None,
                }
            };

            div()
                .id(SharedString::from(format!("cp26-tile-{kind}-{opt_id}")))
                .relative()
                .w(px(70.))
                .h(px(74.))
                .bg(rgba(if is_selected { 0x0b3640ff } else { LAB_TILE_BG }))
                .border_2()
                .border_color(rgba(if is_selected {
                    CYAN_PRIMARY
                } else {
                    0x34e2f144
                }))
                .when(is_selected, |d| {
                    d.shadow(vec![BoxShadow {
                        color: rgba(CYAN_SHADOW).into(),
                        offset: point(px(3.), px(3.)),
                        blur_radius: px(0.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                })
                .when(dimmed, |d| d.opacity(0.4))
                .when(status != TraitStatus::Locked, |d| d.cursor_pointer())
                .flex()
                .items_center()
                .justify_center()
                .p(px(6.))
                .when_some(thumb, |d, im| {
                    d.child(img(im).size(px(56.)).object_fit(ObjectFit::Contain))
                })
                .when(self.images.get(&thumb_key(kind, opt.id)).is_none(), |d| {
                    d.child(
                        div()
                            .text_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgba(0xffffffff))
                            .child(opt.display_name()),
                    )
                })
                .children(badge)
                .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                        cp.hovered_trait_id = if *inside { Some(opt_id) } else { None };
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if status == TraitStatus::Locked {
                        this.play_checkpoint_sfx("cp26-locked", AUDIO_SFX_OPTION_LOCKED);
                        return;
                    }
                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                        cp.traits.set(active_tab, opt_id);
                        this.play_checkpoint_sfx("cp26-select", AUDIO_SFX_OPTION_SELECT);
                        this.request_checkpoint_assets(cx);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
        });

        // Bottom 116px details box (`616090.css`).
        let details_box = {
            let (title, rarity_pill, desc) = if active_tab == TraitTab::OutfitColor && opts.is_empty() {
                (
                    cp_str("zsYYN1").to_owned(),
                    None,
                    cp_str("BkuqWx").to_owned(),
                )
            } else if let Some(opt) = focused_opt {
                let status = trait_status(active_tab, opt, &cp.stats, cp.has_nitro);
                let title = if active_tab == TraitTab::OutfitColor {
                    if let Some(group_name) = outfit_group_display_name(opt.id) {
                        format!("{} / {group_name}", opt.display_name())
                    } else {
                        opt.display_name().to_owned()
                    }
                } else {
                    opt.display_name().to_owned()
                };
                let pill = opt.rarity.filter(|_| active_tab.shows_rarity_badge()).map(|r| {
                    let lbl = match r.min_percentile() {
                        Some(p) if p > 0.0 => format!(
                            "{} · {}",
                            cp_str(r.label_key()),
                            cp_fmt("fOGKA4", &[("percent", &(100 - p as u32).to_string())])
                        ),
                        _ => cp_str(r.label_key()).to_owned(),
                    };
                    (r.color_rgba(), lbl)
                });
                (title, pill, trait_description(active_tab, opt, status))
            } else {
                (String::new(), None, String::new())
            };

            div()
                .mt(px(14.))
                .h(px(112.))
                .p(px(14.))
                .bg(rgba(0x00000099))
                .border_1()
                .border_color(rgba(0x34e2f155))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgba(0xffffffff))
                                .child(title),
                        )
                        .when_some(rarity_pill, |d, (col, lbl)| {
                            d.child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .bg(rgba(col))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(rgba(0x000000ff))
                                    .child(lbl.to_uppercase()),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgba(CHECKPOINT_WHITE))
                        .child(desc),
                )
        };

        // Beam-out animation on character during Save (`750ms`).
        let beam_p = cp
            .beam_out_started_ms
            .map(|start| ((now_ms - start) / BEAM_OUT_MS).clamp(0.0, 1.0) as f32)
            .unwrap_or(0.0);

        // Lab Night backdrop layers behind the character on the RIGHT (`323692.js` `e_`).
        let lab_layers = [
            "cp-lab:sky",
            "cp-lab:bg",
            "cp-lab:mg-light",
            "cp-lab:mg-bottom",
            "cp-lab:mg-top",
            "cp-lab:shadow",
        ];
        let mut right_stage = div()
            .relative()
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();

        for lk in lab_layers {
            if let Some(im) = self.images.get(lk).cloned() {
                right_stage = right_stage.child(
                    img(im)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                );
            }
        }
        right_stage = right_stage
            .child(
                div()
                    .relative()
                    .opacity((1.0 - beam_p * 0.95).clamp(0.05, 1.0))
                    .when(beam_p > 0.0 && !motion::reduced(), |d| {
                        d.mt(px(-beam_p * 120.0))
                    })
                    .child(self.render_character_stack(&cp.traits, 380.0)),
            )
            .when(beam_p > 0.0, |d| {
                d.child(
                    div()
                        .absolute()
                        .w(px((1.0 - beam_p * 0.7) * 140.0))
                        .h_full()
                        .bg(rgba(0x34e2f166))
                        .opacity(1.0 - beam_p),
                )
            });

        // LEFT column: Picker panel (`padding-left: max(32px, 10%)`)
        let left_picker = div()
            .w(px(540.))
            .flex_none()
            .pl(px(56.))
            .pr(px(16.))
            .py(px(72.))
            .flex()
            .flex_col()
            .justify_center()
            .child(
                div()
                    .p(px(20.))
                    .bg(rgba(LAB_PANEL_BG))
                    .border_1()
                    .border_color(rgba(0x34e2f166))
                    .flex()
                    .flex_col()
                    .children(finalize_tabs)
                    .child(
                        div()
                            .mb(px(12.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(if is_finalize {
                                        cp_str("q2nj/Z").to_uppercase()
                                    } else {
                                        active_tab.label().to_uppercase()
                                    }),
                            )
                            .when(total_count > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgba(CHECKPOINT_WHITE))
                                        .child(cp_fmt(
                                            active_tab.earned_header_key(),
                                            &[
                                                ("earnedCount", &earned_count.to_string()),
                                                ("totalCount", &total_count.to_string()),
                                            ],
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(10.))
                            .max_h(px(330.))
                            .overflow_hidden()
                            .children(tiles),
                    )
                    .child(details_box),
            );

        div()
            .size_full()
            .flex()
            .items_center()
            .child(left_picker)
            .child(right_stage)
            .into_any_element()
    }

    /// Official Summary Slide (`nM`, `58410.css`): 408x544 LG Card on left + 2-column 8-stat grid on right.
    fn render_slide_summary(&self, cp: &CheckpointState, cx: &mut Context<Self>) -> AnyElement {
        let pal = cp.palette_for_slide();
        let card_stats = ParsedCardStats::from_checkpoint_stats(&cp.stats);
        let lg_card = self.render_checkpoint_card_surface(
            CardSurfaceSpec {
                traits: Some(&cp.traits),
                stats: None,
                palette: pal,
                large: true,
                cta_click: None,
                id_prefix: "cp26-summary-card".to_owned(),
            },
            cx,
        );

        if cp.flow == CheckpointFlow::NoSharedData {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(48.))
                .px(px(72.))
                .child(lg_card)
                .child(
                    div()
                        .max_w(px(420.))
                        .flex()
                        .flex_col()
                        .gap(px(18.))
                        .child(
                            div()
                                .text_size(px(40.))
                                .line_height(px(42.))
                                .font_weight(FontWeight::BLACK)
                                .text_color(rgba(pal.primary))
                                .child(cp_str("ASrTAc").to_uppercase()),
                        )
                        .child(
                            div()
                                .text_size(px(16.))
                                .line_height(px(24.))
                                .text_color(rgba(CHECKPOINT_WHITE))
                                .child(cp_str("GL+yOs")),
                        )
                        .when_some(self.channel, |d, cid| {
                            d.child(
                                brutalist_button(
                                    "cp26-summary-forward",
                                    pal.primary,
                                    pal.shadow,
                                    true,
                                    false,
                                )
                                .h(px(46.))
                                .px(px(24.))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .child(cp_str("T7cl+Y").to_uppercase()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.requests.send(share_checkpoint_request(
                                        cid,
                                        CheckpointCardType::CharacterOnly,
                                    ));
                                    cx.stop_propagation();
                                })),
                            )
                        }),
                )
                .into_any_element();
        }

        let stat_cell = |ic: &str, value: String, label: &str| -> AnyElement {
            div()
                .w(px(240.))
                .p(px(12.))
                .bg(rgba(0x00000080))
                .border_1()
                .border_color(rgba((pal.primary & 0xffff_ff00) | 0x66))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon(ic, 28., rgba(pal.primary)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(24.))
                                .line_height(px(28.))
                                .font_weight(FontWeight::BLACK)
                                .text_color(rgba(0xffffffff))
                                .child(value),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgba(pal.primary))
                                .child(label.to_uppercase()),
                        ),
                )
                .into_any_element()
        };

        let grid_items = [
            stat_cell("mic", format_card_voice(card_stats.total_voice_minutes), cp_str("MSrV9z")),
            stat_cell("chat_bubble", format_num(card_stats.num_messages_sent), cp_str("hhh11L")),
            stat_cell(
                "discover_header_servers",
                card_stats
                    .top_guild_name
                    .clone()
                    .unwrap_or_else(|| cp_str("GultYJ").to_owned()),
                cp_str("43M941"),
            ),
            stat_cell("user_clock", format_num(card_stats.top_guild_days), cp_str("f5S+pt")),
            stat_cell("reaction", format_num(card_stats.num_emojis_sent), cp_str("xVSlv3")),
            stat_cell(
                "reaction",
                card_stats
                    .top_emoji_name
                    .clone()
                    .unwrap_or_else(|| "-".to_owned()),
                cp_str("jEBIJ2"),
            ),
            stat_cell(
                "overlay_game_controller",
                format_num(card_stats.total_days_played),
                cp_str("y2Y1DD"),
            ),
            stat_cell(
                "overlay_game_controller",
                card_stats
                    .top_game_name
                    .clone()
                    .unwrap_or_else(|| cp_str("mg1NPe").to_owned()),
                cp_str("KlujoK"),
            ),
        ];

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(48.))
            .px(px(64.))
            .child(lg_card)
            .child(
                div()
                    .w(px(504.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(rgba(pal.primary))
                                    .child(cp_str("s4qVni").to_uppercase()),
                            )
                            .child(
                                div()
                                    .text_size(px(40.))
                                    .line_height(px(42.))
                                    .font_weight(FontWeight::BLACK)
                                    .text_color(rgba(0xffffffff))
                                    .child(cp_str("ASrTAc").to_uppercase()),
                            ),
                    )
                    .child(div().flex().flex_wrap().gap(px(12.)).children(grid_items)),
            )
            .into_any_element()
    }

    /// Official Share Slide (`iP`, `456410.css`): 3 live card format previews (`CharacterOnly`, `Default`, `StatsOnly`).
    fn render_slide_share(&self, cp: &CheckpointState, cx: &mut Context<Self>) -> AnyElement {
        let pal = cp.palette_for_slide();
        let card_stats = ParsedCardStats::from_checkpoint_stats(&cp.stats);
        let active = cp.card_type;

        let formats = [
            (CheckpointCardType::CharacterOnly, cp_str("tUU3fe"), true, false),
            (CheckpointCardType::Default, cp_str("DZQzJn"), true, true),
            (CheckpointCardType::StatsOnly, cp_str("e2UHGT"), false, true),
        ];

        let previews = formats.into_iter().map(|(ct, label, show_c, show_s)| {
            let selected = ct == active;
            let preview_card = self.render_checkpoint_card_surface(
                CardSurfaceSpec {
                    traits: show_c.then_some(&cp.traits),
                    stats: show_s.then_some(&card_stats),
                    palette: pal,
                    large: false,
                    cta_click: None,
                    id_prefix: format!("cp26-share-preview-{}", ct.wire()),
                },
                cx,
            );
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(
                    corner_frame(pal.primary, selected)(
                        div()
                            .id(SharedString::from(format!("cp26-share-opt-{}", ct.wire())))
                            .relative()
                            .p(px(6.))
                            .cursor_pointer()
                            .opacity(if selected { 1.0 } else { 0.65 })
                            .hover(|s| s.opacity(1.0))
                            .child(preview_card)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(cp) = this.checkpoint_2026.as_mut() {
                                    cp.card_type = ct;
                                    this.play_checkpoint_sfx("cp26-select", AUDIO_SFX_OPTION_SELECT);
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            })),
                    ),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgba(if selected { pal.primary } else { CHECKPOINT_WHITE }))
                        .child(label.to_uppercase()),
                )
        });

        let mut dests: Vec<(dc_state::Id, String)> = Vec::new();
        if let Some(cid) = self.channel {
            let name = self
                .stores
                .guilds
                .iter()
                .flat_map(|g| g.channels.iter())
                .find(|c| c.id == cid)
                .map(|c| format!("#{}", c.name))
                .unwrap_or_else(|| format!("#{cid}"));
            dests.push((cid, name));
        }
        for dm in self.stores.private_channels.iter().take(4) {
            if dests.iter().any(|(id, _)| *id == dm.id) {
                continue;
            }
            let name = dm
                .recipients
                .first()
                .and_then(|uid| self.stores.users.get(uid))
                .map(|u| format!("@{}", u.username))
                .unwrap_or_else(|| format!("DM {}", dm.id));
            dests.push((dm.id, name));
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .px(px(48.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(34.))
                            .font_weight(FontWeight::BLACK)
                            .text_color(rgba(pal.primary))
                            .child(cp_str("P5zyko").to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(cp_str("KXDPot")),
                    ),
            )
            .child(div().flex().items_center().justify_center().gap(px(24.)).children(previews))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .children(dests.into_iter().map(|(cid, label)| {
                        let sent = cp.share_sent_channel == Some(cid);
                        brutalist_button(
                            SharedString::from(format!("cp26-send-dest-{cid}")),
                            pal.primary,
                            pal.shadow,
                            sent,
                            false,
                        )
                        .h(px(38.))
                        .px(px(14.))
                        .gap(px(6.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .child(if sent { format!("✓ {label}") } else { label })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(cp) = this.checkpoint_2026.as_mut() {
                                cp.share_sent_channel = Some(cid);
                                let ct = cp.card_type;
                                let _ = this.requests.send(share_checkpoint_request(cid, ct));
                                this.play_checkpoint_sfx("cp26-select", AUDIO_SFX_OPTION_SELECT);
                                cx.notify();
                            }
                            cx.stop_propagation();
                        }))
                    })),
            )
            .into_any_element()
    }
}

/// Realistic recorded-shape `GET /checkpoint` reply fixture for capture & tests (`407905.BF`/`_R`).
#[cfg(any(test, feature = "capture"))]
pub(crate) fn realistic_checkpoint_fixture() -> Value {
    json!({
        "availability": "full",
        "stats": {
            "voice": {
                "total_voice_minutes": 4820,
                "total_voice_minutes_percentile": 84.0
            },
            "messages": {
                "num_messages_sent": 14392,
                "num_messages_sent_percentile": 76.0
            },
            "guilds": {
                "guilds": [
                    {
                        "guild": { "id": "1001", "name": "gravecord fixture", "icon": null },
                        "num_messages_sent": 6420,
                        "num_voice_minutes": 2100,
                        "num_days_interacted": 248,
                        "num_days_interacted_percentile": 88.0
                    },
                    {
                        "guild": { "id": "1002", "name": "Rust & GPUI Lab", "icon": null },
                        "num_messages_sent": 3210,
                        "num_voice_minutes": 920,
                        "num_days_interacted": 162,
                        "num_days_interacted_percentile": 61.0
                    },
                    {
                        "guild": { "id": "1003", "name": "Late Night Co-op", "icon": null },
                        "num_messages_sent": 1950,
                        "num_voice_minutes": 1100,
                        "num_days_interacted": 119,
                        "num_days_interacted_percentile": 54.0
                    }
                ]
            },
            "emojis": {
                "num_emojis_sent": 3891,
                "num_emojis_sent_percentile": 72.0,
                "emojis": [
                    { "id": null, "name": "🔥", "animated": false },
                    { "id": null, "name": "💀", "animated": false },
                    { "id": null, "name": "🎉", "animated": false },
                    { "id": null, "name": "⚡", "animated": false },
                    { "id": null, "name": "👀", "animated": false }
                ]
            },
            "games": {
                "total_games_played": 19,
                "total_games_played_percentile": 79.0,
                "total_days_played": 214,
                "total_days_played_percentile": 81.0,
                "games": [
                    { "game": { "id": "2001", "name": "Hades II", "icon_hash": null, "cover_image_hash": null }, "num_sessions": 112 },
                    { "game": { "id": "2002", "name": "Balatro", "icon_hash": null, "cover_image_hash": null }, "num_sessions": 84 },
                    { "game": { "id": "2003", "name": "Elden Ring", "icon_hash": null, "cover_image_hash": null }, "num_sessions": 47 },
                    { "game": { "id": "2004", "name": "Factorio", "icon_hash": null, "cover_image_hash": null }, "num_sessions": 31 }
                ]
            },
            "sidekick": {
                "user": { "id": "3001", "username": "nova_dev", "global_name": "Nova", "avatar": null },
                "num_messages_sent": 2840,
                "num_voice_minutes": 1640
            },
            "users": [
                { "user": { "id": "3001", "username": "nova_dev", "global_name": "Nova", "avatar": null } },
                { "user": { "id": "3002", "username": "kestrel", "global_name": "Kestrel", "avatar": null } },
                { "user": { "id": "3003", "username": "milo_gg", "global_name": "Milo", "avatar": null } },
                { "user": { "id": "3004", "username": "sable", "global_name": "Sable", "avatar": null } }
            ],
            "power": {
                "power_level": 4280,
                "power_level_percentile": 83.0
            }
        },
        "global_stats": {
            "voice": { "peak_hour_utc": 20 },
            "messages": { "num_words_sent": 982000000000u64 },
            "guilds": {
                "guilds_by_members": [
                    { "guild": { "id": "9001", "name": "Midjourney", "icon": null } },
                    { "guild": { "id": "9002", "name": "Genshin Impact", "icon": null } }
                ]
            },
            "emojis": {
                "num_emojis_sent": 45000000000u64,
                "num_reactions_added": 18000000000u64,
                "emojis": [
                    { "emoji": { "id": null, "name": "❤️", "animated": false } },
                    { "emoji": { "id": null, "name": "😂", "animated": false } }
                ]
            },
            "games": {
                "games_by_players": [{ "game": { "id": "9101", "name": "League of Legends" } }],
                "new_games_by_players": [{ "game": { "id": "9102", "name": "Hades II" } }],
                "indie_games_by_players": [{ "game": { "id": "9103", "name": "Balatro" } }],
                "games_by_stream_watch_minutes": [{ "game": { "id": "9104", "name": "VALORANT" } }],
                "num_users_played_every_day": 142850
            }
        }
    })
}

#[cfg(feature = "capture")]
impl Root {
    /// Capture harness driver (`checkpoint-2026 <subcommand>`).
    pub(crate) fn script_checkpoint_2026(&mut self, arg: &str, cx: &mut Context<Self>) -> String {
        let parts: Vec<&str> = arg.split_whitespace().collect();
        match parts.as_slice() {
            ["enable"] => {
                self.stores.experiments.set_override(EXP_MAIN, Some(1));
                self.stores.experiments.set_override(EXP_INTRO, Some(1));
                self.stores.experiments.set_override(EXP_CARDS, Some(1));
                self.prefetch_checkpoint_coachmark(cx);
                cx.notify();
                "checkpoint experiments enabled".to_owned()
            }
            ["disable"] => {
                self.stores.experiments.set_override(EXP_MAIN, Some(0));
                self.stores.experiments.set_override(EXP_INTRO, Some(0));
                self.stores.experiments.set_override(EXP_CARDS, Some(0));
                self.checkpoint_2026 = None;
                self.checkpoint_relaunch_coachmark = false;
                self.rebuild_rows();
                cx.notify();
                "checkpoint experiments disabled".to_owned()
            }
            ["close"] => {
                self.finalize_close_checkpoint_2026(cx);
                "checkpoint closed".to_owned()
            }
            ["relaunch-coachmark"] => {
                self.stores.experiments.set_override(EXP_MAIN, Some(1));
                self.stores.experiments.set_override(EXP_INTRO, Some(1));
                self.dismiss_profile_content(DISMISS_INTRO);
                self.checkpoint_2026 = None;
                self.checkpoint_relaunch_coachmark = true;
                cx.notify();
                "checkpoint relaunch coachmark shown".to_owned()
            }
            ["inject-cards"] => {
                let Some(cid) = self.channel else {
                    return "no active channel".to_owned();
                };
                self.stores.experiments.set_override(EXP_MAIN, Some(1));
                self.stores.experiments.set_override(EXP_CARDS, Some(1));
                let author = self
                    .stores
                    .current_user
                    .as_ref()
                    .map(|u| u.id)
                    .unwrap_or(1);
                let base_id = self
                    .stores
                    .messages
                    .get(&cid)
                    .and_then(|msgs| msgs.last())
                    .map(|m| m.id)
                    .unwrap_or(1_550_000_000_000_000_000);
                self.checkpoint_relaunch_coachmark = false;
                let cards = [
                    (
                        base_id + 1,
                        json!({
                            "type": 20,
                            "id": 1,
                            "checkpoint_data": {
                                "version": 1,
                                "card_color_palette": 1,
                                "character": { "base": 1, "face": 8, "outfit": 2, "hat": 3, "shoes": 2, "wearable": 1, "aura": 2 },
                                "stats": {
                                    "total_voice_minutes": 4820,
                                    "num_messages_sent": 14392,
                                    "num_emojis_sent": 3891,
                                    "total_days_played": 214,
                                    "top_guild": { "guild_id": "1001", "guild_name": "gravecord fixture", "guild_icon": null },
                                    "top_guild_num_days_interacted": 248,
                                    "top_emoji": { "emoji_id": null, "emoji_name": "🔥" },
                                    "top_game": { "application_id": "2001", "application_name": "Hades II", "application_image_id": null },
                                    "power_level": 4280,
                                    "power_level_percentile": 83.0
                                }
                            }
                        }),
                    ),
                    (
                        base_id + 2,
                        json!({
                            "type": 20,
                            "id": 2,
                            "checkpoint_data": {
                                "version": 0,
                                "card_id": 2,
                                "num_messages_sent": 9821,
                                "total_voice_minutes": 1860,
                                "num_emojis_sent": 2104,
                                "top_emoji": { "emoji_id": null, "emoji_name": "🎉" },
                                "top_game": { "application_id": "2002", "application_name": "Balatro", "application_image_id": null },
                                "top_guild": { "guild_id": "1001", "guild_name": "gravecord fixture" },
                                "power_level": 3100,
                                "power_level_percentile": 72.0
                            }
                        }),
                    ),
                ];
                let mut wanted_imgs = Vec::new();
                for (mid, comp_json) in cards {
                    let msg_json = json!({
                        "id": mid.to_string(),
                        "channel_id": cid.to_string(),
                        "author": { "id": author.to_string(), "username": "onugeccen" },
                        "content": "",
                        "timestamp": "2026-12-04T18:00:00.000000+00:00",
                        "components": [comp_json]
                    });
                    wanted_imgs.extend(Self::checkpoint_card_wanted_images(
                        &comp_json["checkpoint_data"],
                    ));
                    self.stores.dispatch("MESSAGE_CREATE", &msg_json);
                }
                for (k, u) in wanted_imgs {
                    if self.images.get(&k).is_none() {
                        self.want_image(k, u, cx);
                    }
                }
                self.rebuild_rows();
                cx.notify();
                "checkpoint V2026 and V2025 share cards injected".to_owned()
            }
            ["fixture"] => {
                let body = realistic_checkpoint_fixture();
                self.open_checkpoint_with_body(&body, cx);
                "checkpoint fixture opened (home)".to_owned()
            }
            ["slide", target] | [target] => {
                if self.checkpoint_2026.is_none() {
                    let body = realistic_checkpoint_fixture();
                    self.open_checkpoint_with_body(&body, cx);
                }
                let slide = match *target {
                    "home" => CheckpointSlide::Home,
                    "unavailable" => {
                        if let Some(cp) = self.checkpoint_2026.as_mut() {
                            cp.availability = CheckpointAvailability::NoCharacter;
                        }
                        CheckpointSlide::CharacterUnavailable
                    }
                    "intro" => CheckpointSlide::Introduction,
                    "voice" => CheckpointSlide::VoiceStats,
                    "voice_face" => CheckpointSlide::VoiceFace,
                    "messages" => CheckpointSlide::MessagesStats,
                    "messages_outfit" => CheckpointSlide::MessagesOutfit,
                    "servers" => CheckpointSlide::ServersStats,
                    "top_server" => CheckpointSlide::TopServerStats,
                    "servers_headwear" => CheckpointSlide::ServersHeadwear,
                    "emoji" => CheckpointSlide::EmojiStats,
                    "emoji_shoes" => CheckpointSlide::EmojiShoes,
                    "games" => CheckpointSlide::GamesStats,
                    "games_wearable" => CheckpointSlide::GamesWearable,
                    "game_time" => CheckpointSlide::GameTimeStats,
                    "game_time_aura" => CheckpointSlide::GameTimeAura,
                    "squad_transition" => CheckpointSlide::SquadTransition,
                    "squad" => CheckpointSlide::Squad,
                    "sidekick" => CheckpointSlide::Sidekick,
                    "finalize" => CheckpointSlide::FinalizeCharacter,
                    "summary" => CheckpointSlide::Summary,
                    "share" => CheckpointSlide::Share,
                    "beam_out" => {
                        self.goto_checkpoint_slide(CheckpointSlide::FinalizeCharacter, cx);
                        if let Some(cp) = self.checkpoint_2026.as_mut() {
                            cp.beam_out_started_ms = Some(motion::now());
                        }
                        cx.notify();
                        return "checkpoint beam_out started".to_owned();
                    }
                    other => return format!("unknown checkpoint slide: {other}"),
                };
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.highest_stage_reached = CheckpointStage::Summary as usize;
                    cp.traits = CheckpointTraits {
                        base: 1,
                        face: 8,
                        outfit: 2,
                        hat: 3,
                        shoes: 2,
                        wearable: 1,
                        aura: 2,
                    };
                }
                self.goto_checkpoint_slide(slide, cx);
                format!("checkpoint opened ({target})")
            }
            _ => {
                let body = realistic_checkpoint_fixture();
                self.open_checkpoint_with_body(&body, cx);
                "checkpoint opened (home)".to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_gates_and_end_conditions_follow_official_experiments_and_bits() {
        // Guild rail button + intro coachmark (`193408.K`, `338803.$L`)
        assert!(should_show_rail(true, false));
        assert!(!should_show_rail(false, false));
        assert!(!should_show_rail(true, true));
        assert!(!should_show_rail(false, true));

        // Avatar relaunch coachmark (`913417.ec`)
        assert!(should_show_relaunch(true, true, false, true, false));
        assert!(!should_show_relaunch(false, true, false, true, false));
        assert!(!should_show_relaunch(true, false, false, true, false));
        assert!(!should_show_relaunch(true, true, true, true, false));
        assert!(!should_show_relaunch(true, true, false, false, false));
        assert!(!should_show_relaunch(true, true, false, true, true));

        // Chat share cards (`713235.tm`): V2025 always renders; V2026 strictly requires experiment.
        assert!(card_version_allowed(Some(0), false));
        assert!(card_version_allowed(Some(0), true));
        assert!(!card_version_allowed(Some(1), false));
        assert!(card_version_allowed(Some(1), true));
        assert!(!card_version_allowed(Some(2), true));
        assert!(!card_version_allowed(None, true));
    }

    #[test]
    fn slide_filtering_matches_official_847011_rules() {
        // Full personal data
        let body = realistic_checkpoint_fixture();
        let full_stats = CheckpointStats::from_response(&body);
        let slides = active_slides(
            CheckpointFlow::SharedData,
            &full_stats,
            false,
            CheckpointAvailability::Full,
        );
        assert!(slides.contains(&CheckpointSlide::Introduction));
        assert!(slides.contains(&CheckpointSlide::TopServerStats));
        assert!(slides.contains(&CheckpointSlide::SquadTransition));
        assert!(slides.contains(&CheckpointSlide::Squad));
        assert!(slides.contains(&CheckpointSlide::Sidekick));
        assert!(slides.contains(&CheckpointSlide::FinalizeCharacter));
        assert!(slides.contains(&CheckpointSlide::Share));
        assert!(!slides.contains(&CheckpointSlide::VoiceIntro));
        assert!(!slides.contains(&CheckpointSlide::CharacterUnavailable));

        // Zero personal voice/messages inserts intro bridge slides (`847011.p5`)
        let mut partial = full_stats.clone();
        partial.voice_minutes = 0;
        partial.messages_sent = 0;
        partial.guilds.clear();
        let partial_slides = active_slides(
            CheckpointFlow::SharedData,
            &partial,
            false,
            CheckpointAvailability::Full,
        );
        assert!(partial_slides.contains(&CheckpointSlide::VoiceIntro));
        assert!(partial_slides.contains(&CheckpointSlide::MessagesIntro));
        assert!(partial_slides.contains(&CheckpointSlide::ServersIntro));
        assert!(!partial_slides.contains(&CheckpointSlide::TopServerStats));

        // NoSharedData (privacy off / stats == null) skips squad, top server, sidekick, share
        let no_data = CheckpointStats::default();
        let no_shared_slides = active_slides(
            CheckpointFlow::NoSharedData,
            &no_data,
            false,
            CheckpointAvailability::Full,
        );
        assert!(no_shared_slides.contains(&CheckpointSlide::Introduction));
        assert!(no_shared_slides.contains(&CheckpointSlide::Summary));
        assert!(!no_shared_slides.contains(&CheckpointSlide::TopServerStats));
        assert!(!no_shared_slides.contains(&CheckpointSlide::Squad));
        assert!(!no_shared_slides.contains(&CheckpointSlide::Sidekick));
        assert!(!no_shared_slides.contains(&CheckpointSlide::Share));

        // Availability != Full skips creator lab slides and inserts CharacterUnavailable
        let no_char_slides = active_slides(
            CheckpointFlow::SharedData,
            &full_stats,
            false,
            CheckpointAvailability::NoCharacter,
        );
        assert!(no_char_slides.contains(&CheckpointSlide::CharacterUnavailable));
        assert!(!no_char_slides.contains(&CheckpointSlide::Introduction));
        assert!(!no_char_slides.contains(&CheckpointSlide::VoiceFace));
        assert!(!no_char_slides.contains(&CheckpointSlide::FinalizeCharacter));
    }

    #[test]
    fn parses_official_flat_v2026_card_wire_shape_819648() {
        let flat = json!({
            "total_voice_minutes": 185,
            "num_messages_sent": 4201,
            "num_emojis_sent": 512,
            "total_days_played": 99,
            "top_guild": {
                "guild_id": "12345",
                "guild_name": "My Server",
                "guild_icon": "abc"
            },
            "top_guild_num_days_interacted": 77,
            "top_emoji": {
                "emoji_id": "555555",
                "emoji_name": "party"
            },
            "top_game": {
                "application_id": "999",
                "application_name": "Hades II",
                "application_image_id": "img1"
            },
            "power_level": 1200,
            "power_level_percentile": 65.0
        });
        let parsed = ParsedCardStats::from_json(&flat).expect("parses flat wire stats");
        assert_eq!(parsed.total_voice_minutes, 185);
        assert_eq!(parsed.num_messages_sent, 4201);
        assert_eq!(parsed.num_emojis_sent, 512);
        assert_eq!(parsed.total_days_played, 99);
        assert_eq!(parsed.top_guild_name.as_deref(), Some("My Server"));
        assert_eq!(parsed.top_guild_days, 77);
        assert_eq!(parsed.top_emoji_id.as_deref(), Some("555555"));
        assert_eq!(parsed.top_emoji_name.as_deref(), Some("party"));
        assert_eq!(parsed.top_game_name.as_deref(), Some("Hades II"));
        assert_eq!(format_card_voice(185), "3h");
        assert_eq!(format_card_voice(45), "45m");
        assert_eq!(format_card_voice(0), "0 minutes");
    }

    #[test]
    fn nitro_locked_and_percentile_unlocks_match_official_rules() {
        let stats = CheckpointStats::from_response(&realistic_checkpoint_fixture());
        // Voice percentile is 84.0 => Default, Common (0), Rare (70), Epic (80) unlocked; Ultra (95) locked.
        let epic = FACES.iter().find(|o| o.rarity == Some(Rarity::Epic)).unwrap();
        let ultra = FACES.iter().find(|o| o.rarity == Some(Rarity::Ultra)).unwrap();
        let nitro = FACES.iter().find(|o| o.rarity == Some(Rarity::Nitro)).unwrap();
        assert_eq!(trait_status(TraitTab::Face, epic, &stats, false), TraitStatus::Unlocked);
        assert_eq!(trait_status(TraitTab::Face, ultra, &stats, false), TraitStatus::Locked);
        assert_eq!(trait_status(TraitTab::Face, nitro, &stats, false), TraitStatus::NitroLocked);
        assert_eq!(trait_status(TraitTab::Face, nitro, &stats, true), TraitStatus::Unlocked);

        // Equipped Nitro face blocks non-Nitro save with face-specific toast
        let traits = CheckpointTraits {
            face: nitro.id,
            ..Default::default()
        };
        assert_eq!(first_nitro_locked_tab(&traits, &stats, false), Some(TraitTab::Face));
        assert_eq!(first_nitro_locked_tab(&traits, &stats, true), None);
        assert!(!nitro_locked_toast_for(TraitTab::Face).is_empty());

        // Auto-select highest unlocked non-Nitro picks Epic (not Nitro, not locked Ultra)
        let best = highest_unlocked_option(TraitTab::Face, &stats, false).unwrap();
        let best_opt = FACES.iter().find(|o| o.id == best).unwrap();
        assert_eq!(best_opt.rarity, Some(Rarity::Epic));
    }

    #[test]
    fn rest_requests_and_bgm_mapping_match_official_snapshot() {
        assert!(matches!(
            get_checkpoint_request(),
            Request::Rest { method, route, .. } if method == reqwest::Method::GET && route == "/checkpoint"
        ));
        assert!(matches!(
            save_character_request(&CheckpointTraits::default()),
            Request::Rest { method, route, .. } if method == reqwest::Method::PUT && route == "/checkpoint/character"
        ));
        assert!(matches!(
            reset_checkpoint_request(),
            Request::Rest { method, route, .. } if method == reqwest::Method::POST && route == "/checkpoint/reset"
        ));
        assert!(matches!(
            share_checkpoint_request(123, CheckpointCardType::CharacterOnly),
            Request::Rest { route, body: Some(b), .. }
                if route == "/channels/123/messages" && b["checkpoint_card_type"] == 1
        ));
        assert_eq!(bgm_url_for_slide(CheckpointSlide::Home), AUDIO_BGM_HOME);
        assert_eq!(bgm_url_for_slide(CheckpointSlide::VoiceStats), AUDIO_BGM_VOICE_MESSAGES);
        assert_eq!(bgm_url_for_slide(CheckpointSlide::ServersStats), AUDIO_BGM_SERVERS_EMOJI);
        assert_eq!(bgm_url_for_slide(CheckpointSlide::GamesStats), AUDIO_BGM_GAMES_SQUAD);
        assert_eq!(bgm_url_for_slide(CheckpointSlide::FinalizeCharacter), AUDIO_BGM_FINALIZE);
        assert_eq!(bgm_url_for_slide(CheckpointSlide::Summary), AUDIO_BGM_SUMMARY);
        assert_eq!(format_v2025_voice(120), "2 hours");
        assert_eq!(format_v2025_voice(45), "45 minutes");
        assert_eq!(format_peak_hour(0), "12:00AM UTC");
        assert_eq!(format_peak_hour(20), "8:00PM UTC");
        assert_eq!(CheckpointPrefs::default().volume, 1.0);
        assert!(!CheckpointPrefs::default().muted);
    }

    #[cfg(feature = "capture")]
    #[test]
    fn account_popout_entry_respects_experiment_and_renders_with_overlay_surface() {
        std::thread::Builder::new()
            .stack_size(128 << 20)
            .spawn(|| {
                let mut app = gpui::TestAppContext::single();
                let (requests, _queue) = crate::net::request_channel();
                let (updates, _) = tokio::sync::mpsc::unbounded_channel();
                let (root, cx) = app.add_window_view(|_, cx| Root::new(requests, updates, cx));
                // 1. Disabled by default: account popout entry & user profile popout card return None.
                root.update(cx, |root, cx| {
                    root.stores.experiments.set_override(EXP_MAIN, Some(0));
                    let me_id = root.stores.current_user.as_ref().map(|u| u.id).unwrap_or(1);
                    let palette = root.profile_palette(me_id, None, false);
                    assert!(
                        root.checkpoint_status_menu_card(
                            &palette,
                            false,
                            rgba(0x2b2d31ff),
                            rgba(0x00000000),
                            cx
                        )
                        .is_none()
                    );
                    assert!(
                        root.checkpoint_user_profile_popout_card(&palette, cx)
                            .is_none()
                    );
                    // 2. Enabled: renders inside the themed overlay card surface + user profile card.
                    root.stores.experiments.set_override(EXP_MAIN, Some(1));
                    assert!(
                        root.checkpoint_status_menu_card(
                            &palette,
                            false,
                            rgba(0x2b2d31ff),
                            rgba(0x00000000),
                            cx
                        )
                        .is_some()
                    );
                    assert!(
                        root.checkpoint_user_profile_popout_card(&palette, cx)
                            .is_some()
                    );
                    // 3. Clicking triggers fetch-before-open (sets checkpoint_fetching = true, layer not open yet).
                    root.open_checkpoint_2026(true, false, false, cx);
                    assert!(root.checkpoint_fetching);
                    assert!(root.checkpoint_2026.is_none());
                    // 4. Error response clears fetching and does NOT open the layer.
                    assert!(root.handle_checkpoint_response(
                        KEY_GET,
                        &json!({ "_error": "500" }),
                        cx
                    ));
                    assert!(!root.checkpoint_fetching);
                    assert!(root.checkpoint_2026.is_none());
                });
                cx.refresh().unwrap();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[cfg(feature = "capture")]
    #[test]
    fn checkpoint_slide_opens_navigates_and_draws_in_capture_window() {
        std::thread::Builder::new()
            .stack_size(128 << 20)
            .spawn(|| {
                let mut app = gpui::TestAppContext::single();
                let (requests, _queue) = crate::net::request_channel();
                let (updates, _) = tokio::sync::mpsc::unbounded_channel();
                let (root, cx) = app.add_window_view(|_, cx| Root::new(requests, updates, cx));
                root.update(cx, |root, cx| {
                    let body = realistic_checkpoint_fixture();
                    assert!(root.handle_checkpoint_response(KEY_GET, &body, cx));
                    assert_eq!(
                        root.checkpoint_2026.as_ref().map(|c| c.slide),
                        Some(CheckpointSlide::Home)
                    );
                    root.checkpoint_advance(cx);
                    assert_eq!(
                        root.checkpoint_2026.as_ref().map(|c| c.slide),
                        Some(CheckpointSlide::Introduction)
                    );
                    root.goto_checkpoint_slide(CheckpointSlide::EmojiStats, cx);
                    assert_eq!(
                        root.checkpoint_2026.as_ref().map(|c| c.slide),
                        Some(CheckpointSlide::EmojiStats)
                    );
                });
                // Draw frame with animated clock frozen at t=0 and t=500ms, ensuring zero panics.
                motion::freeze(Some(0.0));
                cx.refresh().unwrap();
                motion::freeze(Some(500.0));
                cx.refresh().unwrap();
                motion::freeze(None);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
