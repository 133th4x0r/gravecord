//! Checkpoint 2026 full-screen interactive year-in-review overlay, guild-rail entrypoint,
//! coachmark popouts, account popout item, and shared chat card renderer.
//!
//! Server-driven visibility and auto-expiry match official Discord build 688956 (`142617`, `193408`,
//! `338803`, `407905`, `719718`, `796104`, `817379`, `878358`, `103254`):
//! - Guild rail button + coachmark: `2026-11-checkpoint-intro` variant 1 AND `BUILD_A_BEAR_INTRO` (875) undismissed.
//! - Account popout item + launcher: `2026-09-build-a-bear` variant 1.
//! - Avatar relaunch coachmark: `BUILD_A_BEAR_RELAUNCH_COACHMARK` (913) after closing Checkpoint post-intro dismiss.
//! - Chat share cards: `2026-09-build-a-bear-cards` variant 1 (or any V2026 component type 20).

use super::checkpoint_data::{
    self as data, AURAS, BASES, COACHMARK_GRAPHIC_KEY, COACHMARK_GRAPHIC_URL, DISMISS_INTRO,
    DISMISS_RELAUNCH, EXP_CARDS, EXP_INTRO, EXP_MAIN, FACES, HATS, OUTFITS, Rarity, SHOES,
    TraitOption, WEARABLES, cp_fmt, cp_str, palette_for_id, palette_id_for_base,
    wearable_behind_body,
};
use super::motion;
use super::tooltip::{Body, Tip};
use super::{Root, color, icon};
use crate::net::Request;
use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, IntoElement, MouseButton, ObjectFit, SharedString,
    deferred, div, hsla, img, linear_color_stop, linear_gradient, point, prelude::*, px, rgba,
};
use serde_json::{Value, json};

const CYAN_PRIMARY: u32 = 0x34e2f1ff;
const CYAN_DARK: u32 = 0x1482a7ff;
const CYAN_CARD_BG: u32 = 0x04363abf;
const CHECKPOINT_WHITE: u32 = 0xdfdfdfff;

pub(crate) const KEY_GET: &str = "checkpoint:get";
pub(crate) const KEY_COMPLETE: &str = "checkpoint:complete";
pub(crate) const KEY_RESET: &str = "checkpoint:reset";
pub(crate) const KEY_SHARE: &str = "checkpoint:share";
pub(crate) const KEY_SIDEKICK_DM_CHANNEL: &str = "checkpoint:sidekick-dm-channel";
pub(crate) const KEY_SIDEKICK_DM_SEND: &str = "checkpoint:sidekick-dm-send";

/// Ordered Checkpoint 2026 slides (`201779`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CheckpointSlide {
    #[default]
    Home,
    Voice,
    Messages,
    Servers,
    Emoji,
    Games,
    GameTime,
    Squad,
    Character,
    Summary,
    Share,
}

impl CheckpointSlide {
    pub(crate) const ALL: [Self; 11] = [
        Self::Home,
        Self::Voice,
        Self::Messages,
        Self::Servers,
        Self::Emoji,
        Self::Games,
        Self::GameTime,
        Self::Squad,
        Self::Character,
        Self::Summary,
        Self::Share,
    ];

    pub(crate) fn index(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0)
    }

    pub(crate) fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub(crate) fn prev(self) -> Option<Self> {
        self.index()
            .checked_sub(1)
            .and_then(|i| Self::ALL.get(i).copied())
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

/// Customization category tabs on Finalize (`503235.v7`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TraitTab {
    #[default]
    Base,
    OutfitColor,
    Face,
    Outfit,
    Hat,
    Shoes,
    Wearable,
    Aura,
}

impl TraitTab {
    fn label_key(self) -> &'static str {
        match self {
            Self::Base => "bbQzr1",
            Self::OutfitColor => "Yzaoit",
            Self::Face => "QQsnUi",
            Self::Outfit => "R4kQz6",
            Self::Hat => "ZUGgI7",
            Self::Shoes => "Yt3O/L",
            Self::Wearable => "KrhX/b",
            Self::Aura => "35nXwl",
        }
    }
}

/// Numeric character traits sent to `POST /checkpoint/complete` (`817379.XI`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
            base: 1, // ICY
            face: 1, // CHILL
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
        if !v.is_object() {
            return None;
        }
        Some(Self {
            base: v["base"].as_u64().unwrap_or(1) as u32,
            face: v["face"].as_u64().unwrap_or(1) as u32,
            outfit: v["outfit"].as_u64().unwrap_or(0) as u32,
            hat: v["hat"].as_u64().unwrap_or(0) as u32,
            shoes: v["shoes"].as_u64().unwrap_or(0) as u32,
            wearable: v["wearable"].as_u64().unwrap_or(0) as u32,
            aura: v["aura"].as_u64().unwrap_or(0) as u32,
        })
    }

    pub(crate) fn to_json(self) -> Value {
        json!({
            "base": self.base,
            "shoes": self.shoes,
            "outfit": self.outfit,
            "face": self.face,
            "hat": self.hat,
            "wearable": self.wearable,
            "aura": self.aura,
        })
    }

    pub(crate) fn selected_for(&self, tab: TraitTab) -> u32 {
        match tab {
            TraitTab::Base => self.base,
            TraitTab::Face => self.face,
            TraitTab::Outfit => outfit_group_of(self.outfit),
            TraitTab::OutfitColor => self.outfit,
            TraitTab::Hat => self.hat,
            TraitTab::Shoes => self.shoes,
            TraitTab::Wearable => self.wearable,
            TraitTab::Aura => self.aura,
        }
    }

    pub(crate) fn set_for(&mut self, tab: TraitTab, id: u32) {
        match tab {
            TraitTab::Base => self.base = id,
            TraitTab::Face => self.face = id,
            TraitTab::Outfit => self.outfit = id,
            TraitTab::OutfitColor => self.outfit = id,
            TraitTab::Hat => self.hat = id,
            TraitTab::Shoes => self.shoes = id,
            TraitTab::Wearable => self.wearable = id,
            TraitTab::Aura => self.aura = id,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct GuildStatEntry {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub days_interacted: u64,
    pub days_percentile: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct EmojiStatEntry {
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct GameStatEntry {
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PersonEntry {
    pub id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
}

impl PersonEntry {
    pub(crate) fn display_name(&self) -> &str {
        self.global_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.username)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SidekickStat {
    pub user: PersonEntry,
    pub messages: u64,
    pub voice_minutes: u64,
}

/// Parsed user + global stats from `GET /checkpoint` (`407905`).
#[derive(Clone, Debug, Default)]
pub(crate) struct CheckpointStats {
    pub username: String,
    pub has_personal: bool,
    pub voice_minutes: u64,
    pub voice_percentile: Option<f64>,
    pub messages_sent: u64,
    pub messages_percentile: Option<f64>,
    pub guilds: Vec<GuildStatEntry>,
    pub emojis_sent: u64,
    pub emojis_percentile: Option<f64>,
    pub emojis: Vec<EmojiStatEntry>,
    pub games_played: u64,
    pub games_percentile: Option<f64>,
    pub games: Vec<GameStatEntry>,
    pub days_played: u64,
    pub days_played_percentile: Option<f64>,
    pub sidekick: Option<SidekickStat>,
    pub squad: Vec<PersonEntry>,
    pub power_level: u64,
    // Global fallbacks when `stats == null` (`407905._R`).
    pub global_peak_hour_utc: Option<u64>,
    pub global_words_sent: u64,
    pub global_emojis_sent: u64,
    pub global_users_played_every_day: u64,
}

impl CheckpointStats {
    pub(crate) fn from_response(body: &Value, username: String) -> Self {
        let mut out = Self {
            username,
            ..Self::default()
        };
        let stats = &body["stats"];
        if stats.is_object() {
            out.has_personal = true;
            out.voice_minutes = stats["voice"]["total_voice_minutes"]
                .as_f64()
                .map(|v| v.round().max(0.0) as u64)
                .unwrap_or(0);
            out.voice_percentile = stats["voice"]["total_voice_minutes_percentile"].as_f64();
            out.messages_sent = stats["messages"]["num_messages_sent"]
                .as_f64()
                .map(|v| v.round().max(0.0) as u64)
                .unwrap_or(0);
            out.messages_percentile = stats["messages"]["num_messages_sent_percentile"].as_f64();
            if let Some(arr) = stats["guilds"]["guilds"].as_array() {
                for g in arr {
                    let guild = &g["guild"];
                    out.guilds.push(GuildStatEntry {
                        id: guild["id"].as_str().unwrap_or_default().to_owned(),
                        name: guild["name"].as_str().unwrap_or_default().to_owned(),
                        icon: guild["icon"].as_str().map(str::to_owned),
                        days_interacted: g["num_days_interacted"]
                            .as_f64()
                            .unwrap_or(0.0)
                            .round() as u64,
                        days_percentile: g["num_days_interacted_percentile"].as_f64(),
                    });
                }
            }
            out.emojis_sent = stats["emojis"]["num_emojis_sent"]
                .as_f64()
                .map(|v| v.round().max(0.0) as u64)
                .unwrap_or(0);
            out.emojis_percentile = stats["emojis"]["num_emojis_sent_percentile"].as_f64();
            if let Some(arr) = stats["emojis"]["emojis"].as_array() {
                for e in arr {
                    out.emojis.push(EmojiStatEntry {
                        name: e["name"].as_str().unwrap_or_default().to_owned(),
                    });
                }
            }
            out.games_played = stats["games"]["total_games_played"]
                .as_f64()
                .map(|v| v.round().max(0.0) as u64)
                .unwrap_or(0);
            out.games_percentile = stats["games"]["total_games_played_percentile"].as_f64();
            out.days_played = stats["games"]["total_days_played"]
                .as_f64()
                .map(|v| v.round().max(0.0) as u64)
                .unwrap_or(0);
            out.days_played_percentile = stats["games"]["total_days_played_percentile"].as_f64();
            if let Some(arr) = stats["games"]["games"].as_array() {
                for g in arr {
                    let game = &g["game"];
                    out.games.push(GameStatEntry {
                        name: game["name"].as_str().unwrap_or_default().to_owned(),
                    });
                }
            }
            if stats["sidekick"].is_object() && stats["sidekick"]["user"].is_object() {
                let u = &stats["sidekick"]["user"];
                out.sidekick = Some(SidekickStat {
                    user: parse_person(u),
                    messages: stats["sidekick"]["num_messages_sent"]
                        .as_f64()
                        .unwrap_or(0.0)
                        .round() as u64,
                    voice_minutes: stats["sidekick"]["num_voice_minutes"]
                        .as_f64()
                        .unwrap_or(0.0)
                        .round() as u64,
                });
            }
            if let Some(arr) = stats["users"].as_array() {
                for entry in arr {
                    let u = if entry["user"].is_object() {
                        &entry["user"]
                    } else {
                        entry
                    };
                    if u["id"].is_string() {
                        out.squad.push(parse_person(u));
                    }
                }
            }
            out.power_level = stats["power"]["power_level"]
                .as_f64()
                .unwrap_or(0.0)
                .round() as u64;
        }
        let global = &body["global_stats"];
        if global.is_object() {
            out.global_peak_hour_utc = global["voice"]["peak_hour_utc"].as_u64();
            out.global_words_sent = global["messages"]["num_words_sent"].as_u64().unwrap_or(0);
            out.global_emojis_sent = global["emojis"]["num_emojis_sent"].as_u64().unwrap_or(0);
            out.global_users_played_every_day = global["games"]["num_users_played_every_day"]
                .as_u64()
                .unwrap_or(0);
        }
        out
    }

    pub(crate) fn percentile_for_tab(&self, tab: TraitTab) -> Option<f64> {
        if !self.has_personal {
            return None;
        }
        match tab {
            TraitTab::Face => self.voice_percentile,
            TraitTab::Outfit | TraitTab::OutfitColor => self.messages_percentile,
            TraitTab::Hat => self.guilds.first().and_then(|g| g.days_percentile),
            TraitTab::Shoes => self.emojis_percentile,
            TraitTab::Wearable => self.games_percentile,
            TraitTab::Aura => self.days_played_percentile,
            TraitTab::Base => None,
        }
    }
}

fn parse_person(u: &Value) -> PersonEntry {
    PersonEntry {
        id: u["id"].as_str().unwrap_or_default().to_owned(),
        username: u["username"].as_str().unwrap_or_default().to_owned(),
        global_name: u["global_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        avatar: u["avatar"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

/// Top percent (`407905.bD`): returns `Some(1..=50)` when `percentile >= 50`.
pub(crate) fn top_percent(percentile: Option<f64>) -> Option<u32> {
    let p = percentile?;
    if p < 50.0 {
        None
    } else {
        Some((100.0 - p).ceil().max(1.0) as u32)
    }
}

/// Active state for Checkpoint 2026 (`Checkpoint2026Store`, module 719718).
pub(crate) struct CheckpointState {
    pub slide: CheckpointSlide,
    pub muted: bool,
    pub loading: bool,
    pub fetch_failed: bool,
    pub saving: bool,
    pub has_nitro: bool,
    pub card_type: CheckpointCardType,
    pub active_finalize_tab: TraitTab,
    pub stats: CheckpointStats,
    pub traits: CheckpointTraits,
    pub saved_character: Option<CheckpointTraits>,
    pub sidekick_dm_sent: bool,
    pub sidekick_dm_sending: bool,
    pub share_target_channel: Option<dc_state::Id>,
    pub share_forwarded: bool,
    pub share_sending: bool,
}

impl Default for CheckpointState {
    fn default() -> Self {
        Self {
            slide: CheckpointSlide::Home,
            muted: false,
            loading: false,
            fetch_failed: false,
            saving: false,
            has_nitro: false,
            card_type: CheckpointCardType::Default,
            active_finalize_tab: TraitTab::Base,
            stats: CheckpointStats::default(),
            traits: CheckpointTraits::default(),
            saved_character: None,
            sidekick_dm_sent: false,
            sidekick_dm_sending: false,
            share_target_channel: None,
            share_forwarded: false,
            share_sending: false,
        }
    }
}

fn outfit_group_of(id: u32) -> u32 {
    OUTFITS
        .iter()
        .find(|o| o.id == id)
        .map(|o| o.outfit_group)
        .unwrap_or(id)
}

fn options_for_tab(tab: TraitTab, current_outfit: u32) -> Vec<&'static TraitOption> {
    match tab {
        TraitTab::Base => BASES.iter().collect(),
        TraitTab::Face => FACES.iter().collect(),
        TraitTab::Outfit => OUTFITS.iter().filter(|o| o.id == o.outfit_group).collect(),
        TraitTab::OutfitColor => {
            let group = outfit_group_of(current_outfit);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionStatus {
    Unlocked,
    Locked,
    NitroLocked,
}

fn option_status(
    tab: TraitTab,
    opt: &TraitOption,
    stats: &CheckpointStats,
    has_nitro: bool,
    saved: Option<&CheckpointTraits>,
) -> OptionStatus {
    if let Some(s) = saved
        && s.selected_for(tab) == opt.id
    {
        return OptionStatus::Unlocked;
    }
    let Some(rarity) = opt.rarity else {
        return OptionStatus::Unlocked;
    };
    match rarity {
        Rarity::Default => OptionStatus::Unlocked,
        Rarity::Nitro => {
            if has_nitro {
                OptionStatus::Unlocked
            } else {
                OptionStatus::NitroLocked
            }
        }
        _ => {
            let min_p = rarity.min_percentile().unwrap_or(0.0);
            match stats.percentile_for_tab(tab) {
                Some(p) if p >= min_p => OptionStatus::Unlocked,
                _ => OptionStatus::Locked,
            }
        }
    }
}

fn layer_url_for(list: &[TraitOption], id: u32) -> Option<&'static str> {
    list.iter()
        .find(|o| o.id == id)
        .map(|o| o.layer_url)
        .filter(|u| !u.is_empty())
}

fn layer_key(kind: &str, id: u32) -> String {
    format!("cp-layer:{kind}:{id}")
}

fn thumb_key(kind: &str, id: u32) -> String {
    format!("cp-thumb:{kind}:{id}")
}

fn tab_kind(tab: TraitTab) -> &'static str {
    match tab {
        TraitTab::Base => "base",
        TraitTab::Face => "face",
        TraitTab::Outfit | TraitTab::OutfitColor => "outfit",
        TraitTab::Hat => "hat",
        TraitTab::Shoes => "shoes",
        TraitTab::Wearable => "wearable",
        TraitTab::Aura => "aura",
    }
}

/// Ordered `(image_key, url)` layers for a Checkpoint 2026 character (`377529.Vi` / `377529.u4`).
pub(crate) fn character_layers(traits: &CheckpointTraits) -> Vec<(String, &'static str)> {
    let mut order: Vec<(&str, u32, &[TraitOption])> = if wearable_behind_body(traits.wearable) {
        vec![
            ("wearable", traits.wearable, WEARABLES),
            ("base", traits.base, BASES),
            ("outfit", traits.outfit, OUTFITS),
            ("shoes", traits.shoes, SHOES),
            ("face", traits.face, FACES),
            ("hat", traits.hat, HATS),
            ("aura", traits.aura, AURAS),
        ]
    } else {
        vec![
            ("base", traits.base, BASES),
            ("outfit", traits.outfit, OUTFITS),
            ("shoes", traits.shoes, SHOES),
            ("wearable", traits.wearable, WEARABLES),
            ("face", traits.face, FACES),
            ("hat", traits.hat, HATS),
            ("aura", traits.aura, AURAS),
        ]
    };
    let mut out = Vec::with_capacity(order.len());
    for (kind, id, table) in order.drain(..) {
        if let Some(url) = layer_url_for(table, id) {
            out.push((layer_key(kind, id), url));
        }
    }
    out
}

/// Module 796104 (`GET /checkpoint`).
pub(crate) fn fetch_checkpoint_request() -> Request {
    Request::Rest {
        key: Some(KEY_GET.to_owned()),
        method: reqwest::Method::GET,
        route: "/checkpoint".to_owned(),
        body: None,
    }
}

/// Module 796104 (`POST /checkpoint/complete`).
pub(crate) fn complete_checkpoint_request(traits: &CheckpointTraits) -> Request {
    Request::Rest {
        key: Some(KEY_COMPLETE.to_owned()),
        method: reqwest::Method::POST,
        route: "/checkpoint/complete".to_owned(),
        body: Some(traits.to_json()),
    }
}

/// Module 796104 (`DELETE /checkpoint/reset`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn reset_checkpoint_request() -> Request {
    Request::Rest {
        key: Some(KEY_RESET.to_owned()),
        method: reqwest::Method::DELETE,
        route: "/checkpoint/reset".to_owned(),
        body: None,
    }
}

/// Module 796104 (`jA`) + `138399`: shares a Checkpoint card to a channel via `checkpoint_card_type`.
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

fn format_number(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out.chars().rev().collect()
}

fn format_duration_short(minutes: u64) -> String {
    if minutes >= 60 {
        let h = minutes / 60;
        let m = minutes % 60;
        if m == 0 {
            format!("{}h", format_number(h))
        } else {
            format!("{}h {}m", format_number(h), m)
        }
    } else {
        format!("{minutes}m")
    }
}

impl Root {
    /// Server-driven Checkpoint 2026 feature gate (`2026-09-build-a-bear` == variant 1).
    pub(crate) fn checkpoint_main_enabled(&self) -> bool {
        self.stores.experiments.variant(EXP_MAIN) == Some(1)
    }

    /// Server-driven Guild Rail entrypoint gate (`2026-11-checkpoint-intro` == variant 1 AND bit 875 undismissed).
    pub(crate) fn checkpoint_rail_visible(&self) -> bool {
        self.stores.experiments.variant(EXP_INTRO) == Some(1)
            && !self.stores.content_dismissed(DISMISS_INTRO)
    }

    /// Server-driven Checkpoint 2026 chat share cards gate (`2026-09-build-a-bear-cards` == variant 1).
    pub(crate) fn checkpoint_cards_enabled(&self) -> bool {
        self.stores.experiments.variant(EXP_CARDS) == Some(1)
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

    /// Requests all character layer PNGs + active tab thumbnails for the open Checkpoint experience.
    fn request_checkpoint_assets(&mut self, cx: &mut Context<Self>) {
        let Some(cp) = self.checkpoint_2026.as_ref() else {
            return;
        };
        let mut wanted: Vec<(String, String)> = character_layers(&cp.traits)
            .into_iter()
            .map(|(k, u)| (k, u.to_owned()))
            .collect();
        let active_tab = match cp.slide {
            CheckpointSlide::Voice => Some(TraitTab::Face),
            CheckpointSlide::Messages => Some(TraitTab::Outfit),
            CheckpointSlide::Servers => Some(TraitTab::Hat),
            CheckpointSlide::Emoji => Some(TraitTab::Shoes),
            CheckpointSlide::Games => Some(TraitTab::Wearable),
            CheckpointSlide::GameTime => Some(TraitTab::Aura),
            CheckpointSlide::Character => Some(cp.active_finalize_tab),
            _ => None,
        };
        if let Some(tab) = active_tab {
            let kind = tab_kind(tab);
            for opt in options_for_tab(tab, cp.traits.outfit) {
                if !opt.thumb_url.is_empty() {
                    wanted.push((thumb_key(kind, opt.id), format!("{}?width=128&height=128", opt.thumb_url)));
                }
            }
        }
        if let Some(g) = cp.stats.guilds.first()
            && let Some(icon_hash) = g.icon.as_deref()
            && !g.id.is_empty()
        {
            wanted.push((
                format!("cp-guild:{}", g.id),
                format!(
                    "https://cdn.discordapp.com/icons/{}/{icon_hash}.webp?size=128",
                    g.id
                ),
            ));
        }
        if let Some(sk) = cp.stats.sidekick.as_ref()
            && let Some(av) = sk.user.avatar.as_deref()
            && !sk.user.id.is_empty()
        {
            wanted.push((
                format!("cp-user:{}", sk.user.id),
                format!(
                    "https://cdn.discordapp.com/avatars/{}/{av}.webp?size=128",
                    sk.user.id
                ),
            ));
        }
        for u in cp.stats.squad.iter().take(4) {
            if let Some(av) = u.avatar.as_deref()
                && !u.id.is_empty()
            {
                wanted.push((
                    format!("cp-user:{}", u.id),
                    format!(
                        "https://cdn.discordapp.com/avatars/{}/{av}.webp?size=128",
                        u.id
                    ),
                ));
            }
        }
        for (k, url) in wanted {
            if self.images.get(&k).is_none() {
                self.want_image(k, url, cx);
            }
        }
    }

    /// Launches Checkpoint 2026 (`103254.a3`): marks `BUILD_A_BEAR_INTRO` dismissed, fetches `GET /checkpoint`,
    /// and opens the full-screen experience.
    pub(crate) fn open_checkpoint_2026(&mut self, cx: &mut Context<Self>) {
        if !self.stores.content_dismissed(DISMISS_INTRO) {
            self.dismiss_profile_content(DISMISS_INTRO);
        }
        self.checkpoint_relaunch_coachmark = false;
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
            .unwrap_or_default();
        let has_nitro = self.premium_wire().unwrap_or(0) > 0;
        let default_channel = self
            .channel
            .or_else(|| self.stores.private_channels.first().map(|c| c.id));
        let mut state = CheckpointState {
            loading: true,
            has_nitro,
            share_target_channel: default_channel,
            ..CheckpointState::default()
        };
        state.stats.username = username;
        self.checkpoint_2026 = Some(state);
        self.request_checkpoint_assets(cx);
        let _ = self.requests.send(fetch_checkpoint_request());
        cx.notify();
    }

    /// Closes Checkpoint 2026 and triggers the avatar relaunch coachmark (bit 913) if eligible (`193408` / `eo`).
    pub(crate) fn close_checkpoint_2026(&mut self) -> bool {
        let was_open = self.checkpoint_2026.take().is_some();
        if was_open
            && self.stores.experiments.variant(EXP_INTRO) == Some(1)
            && self.stores.content_dismissed(DISMISS_INTRO)
            && !self.stores.content_dismissed(DISMISS_RELAUNCH)
        {
            self.checkpoint_relaunch_coachmark = true;
        }
        was_open
    }

    /// Handles REST responses for `checkpoint:*` keys.
    pub(crate) fn handle_checkpoint_response(
        &mut self,
        key: &str,
        body: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let (ok, inner) = super::unwrap_rest_response(body);
        match key {
            KEY_GET => {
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
                    .unwrap_or_default();
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.loading = false;
                    if ok {
                        cp.fetch_failed = false;
                        cp.stats = CheckpointStats::from_response(inner, username);
                        if let Some(saved) = CheckpointTraits::from_json(&inner["character"]) {
                            cp.traits = saved;
                            cp.saved_character = Some(saved);
                            if cp.slide == CheckpointSlide::Home {
                                cp.slide = CheckpointSlide::Summary;
                            }
                        }
                    } else {
                        cp.fetch_failed = true;
                    }
                }
                self.request_checkpoint_assets(cx);
                cx.notify();
                true
            }
            KEY_COMPLETE => {
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.saving = false;
                    if ok {
                        cp.saved_character = Some(cp.traits);
                        if cp.slide == CheckpointSlide::Character {
                            cp.slide = CheckpointSlide::Summary;
                        }
                    } else {
                        self.put_app_toast(dc_intl::t("fEptJP").to_owned(), false, cx);
                    }
                }
                cx.notify();
                true
            }
            KEY_RESET => {
                if ok && let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.saved_character = None;
                    cp.traits = CheckpointTraits::default();
                    cp.slide = CheckpointSlide::Home;
                }
                cx.notify();
                true
            }
            KEY_SHARE => {
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.share_sending = false;
                    if ok {
                        cp.share_forwarded = true;
                        self.show_success_toast(dc_intl::t("kwmYkt").to_owned(), cx);
                    } else {
                        self.put_app_toast(dc_intl::t("iufib1").to_owned(), false, cx);
                    }
                }
                cx.notify();
                true
            }
            KEY_SIDEKICK_DM_CHANNEL => {
                if ok
                    && let Some(cid) = inner["id"].as_str().and_then(|s| s.parse::<u64>().ok())
                {
                    let msg = if data::is_turkish() {
                        "Checkpoint 2026'da yardımcım sensin!"
                    } else {
                        "You were my Checkpoint 2026 sidekick!"
                    };
                    let nonce = dc_proto::pin::nonce_at(
                        chrono::Utc::now().timestamp_millis().max(0) as u64,
                    );
                    let _ = self.requests.send(Request::Rest {
                        key: Some(KEY_SIDEKICK_DM_SEND.to_owned()),
                        method: reqwest::Method::POST,
                        route: format!("/channels/{cid}/messages"),
                        body: Some(json!({ "content": msg, "nonce": nonce, "tts": false })),
                    });
                } else {
                    if let Some(cp) = self.checkpoint_2026.as_mut() {
                        cp.sidekick_dm_sending = false;
                    }
                    self.put_app_toast(dc_intl::t("fEptJP").to_owned(), false, cx);
                }
                cx.notify();
                true
            }
            KEY_SIDEKICK_DM_SEND => {
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.sidekick_dm_sending = false;
                    if ok {
                        cp.sidekick_dm_sent = true;
                        self.show_success_toast(dc_intl::t("fjcCk5").to_owned(), cx);
                    } else {
                        self.put_app_toast(dc_intl::t("fEptJP").to_owned(), false, cx);
                    }
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Guild rail entrypoint button (`CheckpointGuildsBarEntrypoint`, module `193408` `K` + `269640`).
    /// Placed directly under Home when `2026-11-checkpoint-intro` == 1 and bit 875 is undismissed.
    pub(crate) fn checkpoint_rail_tile(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.checkpoint_rail_visible() {
            return None;
        }
        let coachmark_shown = self.checkpoint_coachmark_active();
        let row_key = "checkpoint-intro";
        let button = div()
            .id("checkpoint-intro")
            .relative()
            .size(px(40.))
            .rounded_full()
            .overflow_hidden()
            .bg(rgba(CYAN_PRIMARY))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            // Exact `.introButton_5W92_n` diagonal sheen: black corners fading to glowing cyan middle.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        135.,
                        linear_color_stop(rgba(0x000000e6), 0.0),
                        linear_color_stop(rgba(0x00000055), 0.52),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        315.,
                        linear_color_stop(rgba(0x000000e6), 0.0),
                        linear_color_stop(rgba(0x00000000), 0.52),
                    )),
            )
            .hover(|s| s.bg(rgba(CYAN_PRIMARY)))
            .child(self.anchor_probe("checkpoint-intro-btn"))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("checkpoint", 22., "--white")),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_checkpoint_2026(cx);
            }));

        let wrapped: AnyElement = if coachmark_shown {
            button.into_any_element()
        } else {
            self.with_tip(
                "checkpoint-intro",
                Tip::rail(Body::Heading(cp_str("8hclXY").into())),
                button,
                cx,
            )
            .into_any_element()
        };

        Some(
            div()
                .relative()
                .w(px(72.))
                .h(px(40.))
                .flex_none()
                .flex()
                .justify_center()
                .child(motion::rail::pill(row_key, false, false))
                .child(motion::hover_probe(motion::rail::hover_key(row_key)))
                .child(wrapped)
                .into_any_element(),
        )
    }

    fn checkpoint_coachmark_active(&self) -> bool {
        self.checkpoint_rail_visible()
            && self.settings.is_none()
            && self.checkpoint_2026.is_none()
            && self.status_popout.is_none()
            && self.full_profile.is_none()
            && self.settings_extra.gift.modal.is_none()
            && self.rest_captcha.is_none()
            && self.overlay_modal_count() == 0
    }

    /// Official coachmark popout beside the guild rail button (`193408` `L.A`).
    pub(crate) fn checkpoint_coachmark_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.checkpoint_coachmark_active() {
            return None;
        }
        let anchor = *self.tip_anchors.borrow().get("checkpoint-intro-btn")?;
        let left = f32::from(anchor.origin.x + anchor.size.width) + 12.;
        let top = (f32::from(anchor.origin.y) - 18.).max(36.);
        let graphic = self.images.get(COACHMARK_GRAPHIC_KEY).cloned();

        Some(
            deferred(
                div()
                    .id("checkpoint-coachmark-layer")
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .flex()
                    .items_start()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Left-pointing caret aligned with the rail button center.
                    .child(
                        div()
                            .mt(px(30.))
                            .w(px(8.))
                            .h(px(14.))
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(
                                div()
                                    .size(px(10.))
                                    .bg(color("--background-surface-higher"))
                                    .border_l_1()
                                    .border_b_1()
                                    .border_color(color("--border-subtle"))
                                    .rounded(px(2.)),
                            ),
                    )
                    .child(
                        div()
                            .id("checkpoint-coachmark-card")
                            .relative()
                            .ml(px(-4.))
                            .w(px(272.))
                            .p(px(20.))
                            .rounded(px(12.))
                            .bg(color("--background-surface-higher"))
                            .border_1()
                            .border_color(color("--border-subtle"))
                            .shadow(vec![BoxShadow {
                                color: hsla(0., 0., 0., 0.36),
                                offset: point(px(0.), px(8.)),
                                blur_radius: px(24.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(12.))
                            // Top-right close X -> dismisses bit 875 on Discord
                            .child(
                                div()
                                    .id("checkpoint-coachmark-close")
                                    .absolute()
                                    .top(px(10.))
                                    .right(px(10.))
                                    .size(px(28.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(color("--background-mod-subtle")))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("modal_close", 16., "--interactive-icon-default"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_profile_content(DISMISS_INTRO);
                                        cx.notify();
                                    })),
                            )
                            // Wireframe character illustration
                            .child(if let Some(pic) = graphic {
                                img(pic)
                                    .w(px(176.))
                                    .h(px(112.))
                                    .mt(px(4.))
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element()
                            } else {
                                div()
                                    .mt(px(8.))
                                    .size(px(88.))
                                    .rounded_full()
                                    .bg(rgba(0x34e2f122))
                                    .border_2()
                                    .border_color(rgba(CYAN_PRIMARY))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("checkpoint", 40., "--white"))
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .line_height(px(23.))
                                    .font_weight(FontWeight(700.))
                                    .text_color(color("--text-strong"))
                                    .text_center()
                                    .child(cp_str("tgYaeZ")),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .line_height(px(19.))
                                    .text_color(color("--text-muted"))
                                    .text_center()
                                    .child(cp_str("BFc4lY")),
                            )
                            .child(
                                div()
                                    .id("checkpoint-coachmark-launch")
                                    .mt(px(4.))
                                    .w_full()
                                    .h(px(38.))
                                    .rounded(px(8.))
                                    .bg(color("--control-primary-background-default"))
                                    .hover(|s| s.bg(color("--control-primary-background-hover")))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight(600.))
                                    .text_color(color("--white"))
                                    .child(cp_str("UjtEWE"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_checkpoint_2026(cx);
                                    })),
                            ),
                    ),
            )
            .with_priority(15)
            .into_any_element(),
        )
    }

    /// Avatar relaunch coachmark (`BUILD_A_BEAR_RELAUNCH_COACHMARK = 913`) shown above the bottom-left
    /// user panel after closing Checkpoint 2026.
    pub(crate) fn checkpoint_relaunch_coachmark_layer(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.checkpoint_relaunch_coachmark
            || self.stores.experiments.variant(EXP_INTRO) != Some(1)
            || !self.stores.content_dismissed(DISMISS_INTRO)
            || self.stores.content_dismissed(DISMISS_RELAUNCH)
            || self.checkpoint_2026.is_some()
            || self.settings.is_some()
            || self.status_popout.is_some()
            || self.full_profile.is_some()
            || self.settings_extra.gift.modal.is_some()
            || self.rest_captcha.is_some()
            || self.overlay_modal_count() > 0
        {
            return None;
        }
        Some(
            deferred(
                div()
                    .id("checkpoint-relaunch-coachmark")
                    .absolute()
                    .left(px(12.))
                    .bottom(px(74.))
                    .w(px(272.))
                    .p(px(16.))
                    .rounded(px(12.))
                    .bg(color("--background-surface-higher"))
                    .border_1()
                    .border_color(color("--border-subtle"))
                    .shadow(vec![BoxShadow {
                        color: hsla(0., 0., 0., 0.36),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                    .font_weight(FontWeight(700.))
                                    .text_color(color("--text-strong"))
                                    .child(cp_str("gY1STb")),
                            )
                            .child(
                                div()
                                    .id("checkpoint-relaunch-close")
                                    .size(px(24.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(color("--background-mod-subtle")))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("modal_close", 14., "--interactive-icon-default"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.checkpoint_relaunch_coachmark = false;
                                        this.dismiss_profile_content(DISMISS_RELAUNCH);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(color("--text-muted"))
                            .child(cp_str("Vlu+rH")),
                    )
                    .child(
                        div()
                            .id("checkpoint-relaunch-cta")
                            .mt(px(4.))
                            .w_full()
                            .h(px(34.))
                            .rounded(px(8.))
                            .bg(color("--control-primary-background-default"))
                            .hover(|s| s.bg(color("--control-primary-background-hover")))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--white"))
                            .child(cp_str("e3fPDg"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checkpoint_relaunch_coachmark = false;
                                this.dismiss_profile_content(DISMISS_RELAUNCH);
                                this.open_checkpoint_2026(cx);
                            })),
                    ),
            )
            .with_priority(15)
            .into_any_element(),
        )
    }

    /// Account popout Checkpoint 2026 item (`CheckpointUserStatusMenuItem`, module `993382` `tt`).
    /// Shown when `2026-09-build-a-bear` == 1.
    pub(crate) fn checkpoint_status_menu_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.checkpoint_main_enabled() {
            return None;
        }
        Some(
            div()
                .id("status-checkpoint-2026")
                .w_full()
                .p(px(10.))
                .rounded(px(8.))
                .bg(color("--background-surface-higher"))
                .hover(|s| s.bg(color("--background-mod-subtle")))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .size(px(32.))
                        .rounded_full()
                        .bg(rgba(CYAN_PRIMARY))
                        .overflow_hidden()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .bg(linear_gradient(
                                    135.,
                                    linear_color_stop(rgba(0x000000cc), 0.0),
                                    linear_color_stop(rgba(0x00000044), 0.6),
                                )),
                        )
                        .child(
                            div()
                                .relative()
                                .child(icon("checkpoint", 18., "--white")),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .line_height(px(18.))
                                .font_weight(FontWeight(600.))
                                .text_color(color("--text-strong"))
                                .child(cp_str("8hclXY")),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .text_color(color("--text-muted"))
                                .child(cp_str("BFc4lY")),
                        ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.status_popout = None;
                    this.open_checkpoint_2026(cx);
                }))
                .into_any_element(),
        )
    }

    /// Renders a Checkpoint 2026 layered character from official Discord CDN PNGs (`461872`, `377529`).
    pub(crate) fn render_checkpoint_character(
        &self,
        traits: &CheckpointTraits,
        size: f32,
    ) -> AnyElement {
        let layers = character_layers(traits);
        let mut stage = div()
            .relative()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center();
        let mut any_loaded = false;
        for (key, _) in &layers {
            if let Some(pic) = self.images.get(key).cloned() {
                any_loaded = true;
                stage = stage.child(
                    img(pic)
                        .absolute()
                        .inset_0()
                        .size(px(size))
                        .object_fit(ObjectFit::Contain),
                );
            }
        }
        if !any_loaded {
            stage = stage.child(
                div()
                    .size(px(size * 0.45))
                    .rounded_full()
                    .bg(rgba(0x34e2f122))
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("checkpoint", size * 0.2, "--white")),
            );
        }
        stage.into_any_element()
    }

    /// Renders a shared `CHECKPOINT_CARD` (component type 20) in chat (`878358`).
    pub(crate) fn render_checkpoint_card_component(
        &self,
        data_val: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette_id = data_val["card_color_palette"]
            .as_u64()
            .or_else(|| {
                data_val["character"]["base"]
                    .as_u64()
                    .map(|b| palette_id_for_base(b as u32) as u64)
            })
            .unwrap_or(1) as u32;
        let palette = palette_for_id(palette_id);
        let character = CheckpointTraits::from_json(&data_val["character"]);
        let stats_obj = &data_val["stats"];
        let has_stats = stats_obj.is_object();
        let can_launch = self.checkpoint_main_enabled();

        let mut stat_rows: Vec<(&'static str, String)> = Vec::new();
        if has_stats {
            if let Some(v) = stats_obj["voice"]["total_voice_minutes"].as_f64() {
                stat_rows.push(("voice", format_duration_short(v.round().max(0.0) as u64)));
            }
            if let Some(m) = stats_obj["messages"]["num_messages_sent"].as_f64() {
                stat_rows.push(("messages", format_number(m.round().max(0.0) as u64)));
            }
            if let Some(g) = stats_obj["guilds"]["guilds"]
                .as_array()
                .and_then(|a| a.first())
                && let Some(name) = g["guild"]["name"].as_str().filter(|s| !s.is_empty())
            {
                stat_rows.push(("server", name.to_owned()));
            }
            if let Some(d) = stats_obj["games"]["total_days_played"].as_f64() {
                stat_rows.push(("games", format!("{}d", d.round().max(0.0) as u64)));
            }
        }

        let mut card = div()
            .w(px(if character.is_some() && has_stats {
                440.
            } else {
                268.
            }))
            .rounded(px(14.))
            .overflow_hidden()
            .bg(rgba(palette.primary))
            .border_2()
            .border_color(rgba(palette.shadow))
            .flex()
            .flex_col();

        let mut body = div()
            .p(px(14.))
            .flex()
            .items_center()
            .gap(px(14.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgba(palette.secondary), 0.0),
                linear_color_stop(rgba(palette.primary), 1.0),
            ));

        if let Some(ch) = character {
            body = body.child(self.render_checkpoint_character(&ch, 160.));
        }
        if !stat_rows.is_empty() {
            let mut col = div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(6.));
            for (kind, val) in stat_rows {
                let ic = match kind {
                    "voice" => "voice_mic",
                    "messages" => "channel_text",
                    "server" => "discover_compass",
                    _ => "bot_game_controller",
                };
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(13.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgba(0x0b0e14ff))
                        .child(icon(ic, 14., "--black"))
                        .child(div().truncate().child(val)),
                );
            }
            body = body.child(col);
        }

        let mut footer = div()
            .px(px(14.))
            .py(px(8.))
            .bg(rgba(0x00000022))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight(800.))
                    .text_color(rgba(0x0b0e14ff))
                    .child(icon("checkpoint", 16., "--black"))
                    .child(cp_str("8hclXY")),
            );

        if can_launch {
            footer = footer.child(
                div()
                    .id("cp-card-launch")
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(rgba(0x0b0e1422))
                    .hover(|s| s.bg(rgba(0x0b0e1444)))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .font_weight(FontWeight(700.))
                    .text_color(rgba(0x0b0e14ff))
                    .child(cp_str("UjtEWE"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_checkpoint_2026(cx);
                    })),
            );
        }

        card = card.child(body).child(footer);
        card.into_any_element()
    }

    /// Requests PNG layer assets for a `CHECKPOINT_CARD` in chat (`components::wanted`).
    pub(crate) fn checkpoint_card_wanted_images(data_val: &Value) -> Vec<(String, String)> {
        let Some(traits) = CheckpointTraits::from_json(&data_val["character"]) else {
            return Vec::new();
        };
        character_layers(&traits)
            .into_iter()
            .map(|(k, u)| (k, u.to_owned()))
            .collect()
    }

    /// Full-screen Checkpoint 2026 interactive layer (`103254`).
    pub(crate) fn checkpoint_2026_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.checkpoint_2026.as_ref()?;
        let slide = state.slide;
        let idx = slide.index();
        let palette = match slide {
            CheckpointSlide::Summary | CheckpointSlide::Share => {
                palette_for_id(palette_id_for_base(state.traits.base))
            }
            _ => palette_for_id(1),
        };
        let accent = palette.primary;

        let blocked = [
            TraitTab::Face,
            TraitTab::Outfit,
            TraitTab::Hat,
            TraitTab::Shoes,
            TraitTab::Wearable,
            TraitTab::Aura,
        ]
        .into_iter()
        .any(|tab| {
            let sel_id = state.traits.selected_for(tab);
            options_for_tab(tab, state.traits.outfit)
                .into_iter()
                .find(|o| o.id == sel_id)
                .is_some_and(|o| {
                    option_status(
                        tab,
                        o,
                        &state.stats,
                        state.has_nitro,
                        state.saved_character.as_ref(),
                    ) != OptionStatus::Unlocked
                })
        });

        let center_stage: AnyElement = if state.loading {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .child(icon("checkpoint", 48., "--white"))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgba(CYAN_PRIMARY))
                        .child(cp_str("8hclXY")),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(rgba(0xdfdfdfaa))
                        .child(if data::is_turkish() {
                            "Verilerin derleniyor..."
                        } else {
                            "Compiling data..."
                        }),
                )
                .into_any_element()
        } else {
            match slide {
                CheckpointSlide::Home => self.render_cp_home(state, cx),
                CheckpointSlide::Voice => self.render_cp_stat_and_trait(
                    state,
                    cp_str("3/T12E"),
                    if state.stats.has_personal {
                        format_number(state.stats.voice_minutes)
                    } else {
                        state
                            .stats
                            .global_peak_hour_utc
                            .map(|h| format!("{h:02}:00 UTC"))
                            .unwrap_or_else(|| "0".to_owned())
                    },
                    top_percent(state.stats.voice_percentile),
                    if state.stats.has_personal {
                        if let Some(p) = top_percent(state.stats.voice_percentile) {
                            cp_fmt("5vpcvA", &[("percent", &p.to_string())])
                        } else {
                            cp_str("Y3poDW").to_owned()
                        }
                    } else {
                        cp_str("huiTne").to_owned()
                    },
                    TraitTab::Face,
                    cx,
                ),
                CheckpointSlide::Messages => self.render_cp_stat_and_trait(
                    state,
                    dc_intl::t("OIgYlQ"),
                    format_number(if state.stats.has_personal {
                        state.stats.messages_sent
                    } else {
                        state.stats.global_words_sent
                    }),
                    top_percent(state.stats.messages_percentile),
                    if state.stats.has_personal {
                        cp_str("7ycqkx").to_owned()
                    } else {
                        cp_str("Fyr+NW").to_owned()
                    },
                    TraitTab::Outfit,
                    cx,
                ),
                CheckpointSlide::Servers => {
                    let top_guild = state.stats.guilds.first();
                    let val = top_guild
                        .map(|g| format_number(g.days_interacted))
                        .unwrap_or_else(|| "0".to_owned());
                    let sub = match top_guild {
                        Some(g) if !g.name.is_empty() => format!(
                            "{} • {}",
                            g.name,
                            cp_fmt("nLCUQ4", &[("numDays", &g.days_interacted.to_string())])
                        ),
                        _ => cp_str("TTkbUY").to_owned(),
                    };
                    self.render_cp_stat_and_trait(
                        state,
                        cp_str("M+a+t1"),
                        val,
                        top_guild.and_then(|g| top_percent(g.days_percentile)),
                        sub,
                        TraitTab::Hat,
                        cx,
                    )
                }
                CheckpointSlide::Emoji => {
                    let top_em = state
                        .stats
                        .emojis
                        .first()
                        .map(|e| e.name.as_str())
                        .unwrap_or("");
                    let sub = if let Some(p) = top_percent(state.stats.emojis_percentile) {
                        cp_fmt("I1qKWG", &[("percent", &p.to_string())])
                    } else if !top_em.is_empty() {
                        format!("{} ({top_em})", cp_str("NFptic"))
                    } else {
                        cp_str("y8Sr8J").to_owned()
                    };
                    self.render_cp_stat_and_trait(
                        state,
                        cp_str("ZTDCIv"),
                        format_number(if state.stats.has_personal {
                            state.stats.emojis_sent
                        } else {
                            state.stats.global_emojis_sent
                        }),
                        top_percent(state.stats.emojis_percentile),
                        sub,
                        TraitTab::Shoes,
                        cx,
                    )
                }
                CheckpointSlide::Games => {
                    let top_game = state
                        .stats
                        .games
                        .first()
                        .map(|g| g.name.as_str())
                        .unwrap_or("");
                    let sub = if !top_game.is_empty() {
                        format!("{top_game} • {}", cp_str("ZHs2bR"))
                    } else {
                        cp_str("ZHs2bR").to_owned()
                    };
                    self.render_cp_stat_and_trait(
                        state,
                        cp_str("HM2fjf"),
                        format_number(state.stats.games_played),
                        top_percent(state.stats.games_percentile),
                        sub,
                        TraitTab::Wearable,
                        cx,
                    )
                }
                CheckpointSlide::GameTime => {
                    let val = if state.stats.has_personal {
                        format_number(state.stats.days_played)
                    } else {
                        format_number(state.stats.global_users_played_every_day)
                    };
                    let sub = if let Some(p) = top_percent(state.stats.days_played_percentile) {
                        cp_fmt(
                            "4FXB/m",
                            &[
                                ("numDays", &state.stats.days_played.to_string()),
                                ("percent", &p.to_string()),
                            ],
                        )
                    } else if state.stats.has_personal {
                        cp_fmt("iCKjh6", &[("numDays", &state.stats.days_played.to_string())])
                    } else {
                        cp_fmt(
                            "N32w+2",
                            &[(
                                "numUsers",
                                &format_number(state.stats.global_users_played_every_day),
                            )],
                        )
                    };
                    self.render_cp_stat_and_trait(
                        state,
                        if state.stats.has_personal {
                            cp_str("4N5p4D")
                        } else {
                            cp_str("dx4+NI")
                        },
                        val,
                        top_percent(state.stats.days_played_percentile),
                        sub,
                        TraitTab::Aura,
                        cx,
                    )
                }
                CheckpointSlide::Squad => self.render_cp_squad(state, cx),
                CheckpointSlide::Character => self.render_cp_finalize(state, cx),
                CheckpointSlide::Summary => self.render_cp_summary(state, palette),
                CheckpointSlide::Share => self.render_cp_share(state, palette, cx),
            }
        };

        let primary_label = match slide {
            CheckpointSlide::Home => dc_intl::t("I0v0Qv"),
            CheckpointSlide::Character => dc_intl::t("R3BPH+"),
            CheckpointSlide::Summary => dc_intl::t("RDE0Sc"),
            CheckpointSlide::Share => dc_intl::t("i4jeWR"),
            _ => dc_intl::t("PDTjLN"),
        };

        Some(
            deferred(
                div()
                    .id("checkpoint-2026-overlay")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x000000ff))
                    .child(div().absolute().inset_0().bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba((palette.gradient_start & 0xffffff00) | 0x88), 0.),
                        linear_color_stop(rgba(0x000000ff), 0.78),
                    )))
                    // Top-left Checkpoint 2026 badge
                    .child(
                        div()
                            .absolute()
                            .top(px(28.))
                            .left(px(32.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon("checkpoint", 22., "--white"))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight(800.))
                                    .text_color(rgba(accent))
                                    .child(cp_str("8hclXY").to_uppercase()),
                            ),
                    )
                    // Top-right Mute + Close
                    .child(
                        div()
                            .absolute()
                            .top(px(28.))
                            .right(px(28.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("checkpoint-mute-btn")
                                    .size(px(40.))
                                    .rounded(px(8.))
                                    .border_2()
                                    .border_color(rgba(accent))
                                    .bg(rgba(0x04363aff))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .aria_label(SharedString::from(if state.muted {
                                        dc_intl::t("YqAjXy")
                                    } else {
                                        dc_intl::t("w4m945")
                                    }))
                                    .child(icon(
                                        if state.muted {
                                            "sound_no_emoji"
                                        } else {
                                            "sound_speaker"
                                        },
                                        18.,
                                        "--white",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                                            cp.muted = !cp.muted;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("checkpoint-close-btn")
                                    .size(px(40.))
                                    .rounded(px(8.))
                                    .border_2()
                                    .border_color(rgba(accent))
                                    .bg(rgba(0x04363aff))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .aria_label(SharedString::from(dc_intl::t("cpT0Cq")))
                                    .child(icon("modal_close", 18., "--white"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_checkpoint_2026();
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Center slide stage
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(px(48.))
                            .pt(px(76.))
                            .pb(px(92.))
                            .child(center_stage),
                    )
                    // Bottom navigation bar + step dots
                    .child(
                        div()
                            .absolute()
                            .bottom(px(28.))
                            .left(px(32.))
                            .right(px(32.))
                            .h(px(48.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(if slide.prev().is_some() {
                                div()
                                    .id("checkpoint-back-btn")
                                    .h(px(44.))
                                    .px(px(16.))
                                    .rounded(px(8.))
                                    .border_2()
                                    .border_color(rgba(accent))
                                    .bg(rgba(0x04363aff))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon("clips_back", 16., "--white"))
                                    .child(
                                        div()
                                            .text_size(px(15.))
                                            .font_weight(FontWeight(700.))
                                            .text_color(rgba(CHECKPOINT_WHITE))
                                            .child(if slide == CheckpointSlide::Summary {
                                                cp_str("Iyyy9s")
                                            } else {
                                                dc_intl::t("13/7kX")
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(cp) = this.checkpoint_2026.as_mut()
                                            && let Some(prev) = cp.slide.prev()
                                        {
                                            cp.slide = prev;
                                        }
                                        this.request_checkpoint_assets(cx);
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            } else {
                                div().w(px(96.)).into_any_element()
                            })
                            .child(div().flex().items_center().gap(px(8.)).children(
                                CheckpointSlide::ALL.iter().enumerate().map(|(i, &s)| {
                                    let active = i == idx;
                                    let passed = i < idx;
                                    div()
                                        .id(SharedString::from(format!("checkpoint-dot-{i}")))
                                        .size(px(18.))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            div()
                                                .size(if active { px(10.) } else { px(7.) })
                                                .rounded_full()
                                                .bg(if active {
                                                    rgba(accent)
                                                } else if passed {
                                                    rgba(CYAN_DARK)
                                                } else {
                                                    rgba(0xffffff44)
                                                }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(cp) = this.checkpoint_2026.as_mut() {
                                                cp.slide = s;
                                            }
                                            this.request_checkpoint_assets(cx);
                                            cx.notify();
                                        }))
                                }),
                            ))
                            .child(
                                div()
                                    .id("checkpoint-next-btn")
                                    .h(px(44.))
                                    .px(px(18.))
                                    .rounded(px(8.))
                                    .border_2()
                                    .border_color(rgba(accent))
                                    .bg(rgba(accent))
                                    .when(
                                        (slide == CheckpointSlide::Character && blocked)
                                            || state.saving
                                            || state.loading,
                                        |d| d.opacity(0.5),
                                    )
                                    .when(
                                        !((slide == CheckpointSlide::Character && blocked)
                                            || state.saving
                                            || state.loading),
                                        |d| d.cursor_pointer(),
                                    )
                                    .flex()
                                    .items_center()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight(700.))
                                    .text_color(rgba(0x000000ff))
                                    .child(primary_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let mut close = false;
                                        let mut send_complete = None;
                                        if let Some(cp) = this.checkpoint_2026.as_mut() {
                                            if cp.loading || cp.saving {
                                                return;
                                            }
                                            if cp.slide == CheckpointSlide::Character {
                                                cp.saving = true;
                                                send_complete = Some(cp.traits);
                                            } else if let Some(next) = cp.slide.next() {
                                                cp.slide = next;
                                            } else {
                                                close = true;
                                            }
                                        }
                                        if let Some(traits) = send_complete {
                                            let _ = this
                                                .requests
                                                .send(complete_checkpoint_request(&traits));
                                        }
                                        if close {
                                            this.close_checkpoint_2026();
                                        } else {
                                            this.request_checkpoint_assets(cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    fn render_cp_home(&self, state: &CheckpointState, _cx: &mut Context<Self>) -> AnyElement {
        let greeting = cp_fmt("xhZ23b", &[("username", &state.stats.username)]);
        let intro = if state.stats.has_personal {
            cp_str("7YmUVu")
        } else {
            cp_str("Fyr+NW")
        };
        div()
            .w(px(640.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(16.))
            .child(self.render_checkpoint_character(&state.traits, 200.))
            .child(
                div()
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgba(CYAN_PRIMARY))
                    .text_size(px(12.))
                    .font_weight(FontWeight(700.))
                    .text_color(rgba(CYAN_PRIMARY))
                    .child(cp_str("8hclXY").to_uppercase()),
            )
            .child(
                div()
                    .text_size(px(34.))
                    .line_height(px(40.))
                    .font_weight(FontWeight(800.))
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .text_center()
                    .child(greeting),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .text_color(rgba(0xdfdfdfcc))
                    .text_center()
                    .child(intro),
            )
            .when(!state.stats.has_personal && !state.loading, |d| {
                d.child(
                    div()
                        .max_w(px(480.))
                        .text_size(px(13.))
                        .text_color(rgba(0xdfdfdf88))
                        .text_center()
                        .child(cp_str("2GRr6H")),
                )
            })
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(12.))
                    .text_color(rgba(0xdfdfdf77))
                    .text_center()
                    .child(cp_str("hcNhyq")),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_cp_stat_and_trait(
        &self,
        state: &CheckpointState,
        label: &str,
        value: String,
        top_pct: Option<u32>,
        subtitle: String,
        tab: TraitTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .max_w(px(940.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(32.))
            // Left: live 7-layer character preview
            .child(
                div()
                    .w(px(280.))
                    .p(px(20.))
                    .rounded(px(16.))
                    .bg(rgba(CYAN_CARD_BG))
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(self.render_checkpoint_character(&state.traits, 224.)),
            )
            // Right: Stat card + trait picker
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .p(px(24.))
                    .rounded(px(16.))
                    .bg(rgba(CYAN_CARD_BG))
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight(700.))
                                    .text_color(rgba(CYAN_PRIMARY))
                                    .child(label.to_uppercase()),
                            )
                            .when_some(top_pct, |d, pct| {
                                d.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(rgba(CYAN_PRIMARY))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight(800.))
                                        .text_color(rgba(0x000000ff))
                                        .child(cp_fmt("fOGKA4", &[("percent", &pct.to_string())])),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(44.))
                            .line_height(px(48.))
                            .font_weight(FontWeight(800.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(value),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(rgba(0xdfdfdfcc))
                            .child(subtitle),
                    )
                    .child(self.render_trait_grid(state, tab, cx)),
            )
            .into_any_element()
    }

    fn render_trait_grid(
        &self,
        state: &CheckpointState,
        tab: TraitTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let opts = options_for_tab(tab, state.traits.outfit);
        let selected_id = state.traits.selected_for(tab);
        let kind = tab_kind(tab);
        let earned_count = opts
            .iter()
            .filter(|o| {
                o.rarity.is_some()
                    && option_status(
                        tab,
                        o,
                        &state.stats,
                        state.has_nitro,
                        state.saved_character.as_ref(),
                    ) == OptionStatus::Unlocked
            })
            .count();
        let total_count = opts.iter().filter(|o| o.rarity.is_some()).count();
        let active_opt = opts.iter().find(|o| o.id == selected_id).copied();

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight(700.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(format!(
                                "{} ({earned_count}/{total_count})",
                                cp_str(tab.label_key())
                            )),
                    )
                    .when_some(active_opt, |d, opt| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight(600.))
                                        .text_color(rgba(CHECKPOINT_WHITE))
                                        .child(opt.display_name()),
                                )
                                .when_some(opt.rarity, |rbox, r| {
                                    rbox.child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(r.color_rgba()))
                                            .text_size(px(10.))
                                            .font_weight(FontWeight(800.))
                                            .text_color(rgba(0x000000ff))
                                            .child(cp_str(r.label_key()).to_uppercase()),
                                    )
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(opts.into_iter().map(|opt| {
                        let status = option_status(
                            tab,
                            opt,
                            &state.stats,
                            state.has_nitro,
                            state.saved_character.as_ref(),
                        );
                        let is_selected = opt.id == selected_id;
                        let is_locked = status == OptionStatus::Locked;
                        let is_nitro_locked = status == OptionStatus::NitroLocked;
                        let oid = opt.id;
                        let pic = self.images.get(&thumb_key(kind, oid)).cloned();

                        div()
                            .id(SharedString::from(format!("cp-opt-{kind}-{oid}")))
                            .relative()
                            .size(px(54.))
                            .rounded(px(10.))
                            .border_2()
                            .border_color(if is_selected {
                                rgba(CYAN_PRIMARY)
                            } else {
                                rgba(0xffffff22)
                            })
                            .bg(if is_selected {
                                rgba(0x34e2f133)
                            } else {
                                rgba(0x00000066)
                            })
                            .when(is_locked || is_nitro_locked, |d| d.opacity(0.45))
                            .when(!is_locked, |d| d.cursor_pointer())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if let Some(p) = pic {
                                img(p)
                                    .size(px(44.))
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element()
                            } else {
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight(700.))
                                    .text_color(rgba(CHECKPOINT_WHITE))
                                    .text_center()
                                    .px(px(2.))
                                    .child(opt.display_name())
                                    .into_any_element()
                            })
                            .when_some(opt.rarity, |tile, r| {
                                tile.child(
                                    div()
                                        .absolute()
                                        .bottom(px(3.))
                                        .right(px(3.))
                                        .size(px(8.))
                                        .rounded_full()
                                        .bg(rgba(r.color_rgba())),
                                )
                            })
                            .when(!is_locked, |tile| {
                                tile.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                                        cp.traits.set_for(tab, oid);
                                    }
                                    this.request_checkpoint_assets(cx);
                                    cx.notify();
                                }))
                            })
                    })),
            )
            .into_any_element()
    }

    fn render_cp_squad(&self, state: &CheckpointState, cx: &mut Context<Self>) -> AnyElement {
        let sk = state.stats.sidekick.as_ref();
        let sk_name = sk
            .map(|s| s.user.display_name().to_owned())
            .unwrap_or_else(|| "—".to_owned());
        let sk_id = sk.map(|s| s.user.id.clone()).unwrap_or_default();
        let sent = state.sidekick_dm_sent;
        let sending = state.sidekick_dm_sending;
        let dm_label = if sent {
            dc_intl::t("fjcCk5").to_owned()
        } else {
            let formatted = dc_intl::format("0ZQw/X", &[("name", sk_name.as_str().into())]);
            if formatted.is_empty() {
                dc_intl::t("oeb1vg").to_owned()
            } else {
                formatted
            }
        };

        div()
            .w(px(600.))
            .p(px(28.))
            .rounded(px(16.))
            .bg(rgba(CYAN_CARD_BG))
            .border_2()
            .border_color(rgba(CYAN_PRIMARY))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight(700.))
                    .text_color(rgba(CYAN_PRIMARY))
                    .child(cp_str("OSo1fB").to_uppercase()),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .text_color(rgba(0xdfdfdfcc))
                    .text_center()
                    .child(cp_str("6RSp5q")),
            )
            .when(!state.stats.squad.is_empty(), |col| {
                col.child(div().flex().items_center().gap(px(14.)).children(
                    state.stats.squad.iter().take(4).map(|u| {
                        let pic = self.images.get(&format!("cp-user:{}", u.id)).cloned();
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.))
                            .child(if let Some(p) = pic {
                                img(p)
                                    .size(px(48.))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(rgba(CYAN_PRIMARY))
                                    .into_any_element()
                            } else {
                                div()
                                    .size(px(48.))
                                    .rounded_full()
                                    .bg(rgba(0x00000088))
                                    .border_2()
                                    .border_color(rgba(CYAN_PRIMARY))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight(700.))
                                    .text_color(rgba(CHECKPOINT_WHITE))
                                    .child(
                                        u.display_name()
                                            .chars()
                                            .next()
                                            .unwrap_or('?')
                                            .to_uppercase()
                                            .to_string(),
                                    )
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgba(CHECKPOINT_WHITE))
                                    .child(u.display_name().to_owned()),
                            )
                    }),
                ))
            })
            .when_some(sk, |col, sidekick| {
                let sk_uid = sk_id.clone();
                col.child(
                    div()
                        .mt(px(6.))
                        .text_size(px(13.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgba(CYAN_PRIMARY))
                        .child(cp_str("X4EiRH").to_uppercase()),
                )
                .child(
                    div()
                        .text_size(px(30.))
                        .font_weight(FontWeight(800.))
                        .text_color(rgba(CHECKPOINT_WHITE))
                        .child(format!("@{sk_name}")),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(rgba(0xdfdfdfcc))
                        .child(format!(
                            "{} {} • {} {}",
                            format_number(sidekick.messages),
                            dc_intl::t("OIgYlQ"),
                            format_duration_short(sidekick.voice_minutes),
                            cp_str("3/T12E")
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .pt(px(6.))
                        .child(
                            div()
                                .id("checkpoint-sidekick-dm")
                                .h(px(38.))
                                .px(px(14.))
                                .rounded(px(8.))
                                .bg(rgba(CYAN_PRIMARY))
                                .when(sent || sending || sk_uid.is_empty(), |d| d.opacity(0.6))
                                .when(!sent && !sending && !sk_uid.is_empty(), |d| {
                                    d.cursor_pointer()
                                })
                                .flex()
                                .items_center()
                                .text_size(px(13.))
                                .font_weight(FontWeight(700.))
                                .text_color(rgba(0x000000ff))
                                .child(dm_label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if sk_uid.is_empty() {
                                        return;
                                    }
                                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                                        if cp.sidekick_dm_sent || cp.sidekick_dm_sending {
                                            return;
                                        }
                                        cp.sidekick_dm_sending = true;
                                    }
                                    let _ = this.requests.send(Request::Rest {
                                        key: Some(KEY_SIDEKICK_DM_CHANNEL.to_owned()),
                                        method: reqwest::Method::POST,
                                        route: "/users/@me/channels".to_owned(),
                                        body: Some(json!({ "recipient_id": sk_uid })),
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("checkpoint-gift-nitro")
                                .h(px(38.))
                                .px(px(14.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(CYAN_PRIMARY))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(icon("nitro_wheel", 15., "--white"))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight(600.))
                                        .text_color(rgba(CHECKPOINT_WHITE))
                                        .child(dc_intl::t("Ve9Ge6")),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_checkpoint_2026();
                                    this.open_nitro(cx);
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_cp_finalize(&self, state: &CheckpointState, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs = vec![TraitTab::Base];
        if state.traits.outfit != 0 {
            tabs.push(TraitTab::OutfitColor);
        }
        tabs.extend([
            TraitTab::Face,
            TraitTab::Outfit,
            TraitTab::Hat,
            TraitTab::Shoes,
            TraitTab::Wearable,
            TraitTab::Aura,
        ]);
        let active_tab = if tabs.contains(&state.active_finalize_tab) {
            state.active_finalize_tab
        } else {
            TraitTab::Base
        };

        div()
            .w_full()
            .max_w(px(940.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(32.))
            .child(
                div()
                    .w(px(300.))
                    .p(px(20.))
                    .rounded(px(16.))
                    .bg(rgba(CYAN_CARD_BG))
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(self.render_checkpoint_character(&state.traits, 250.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .p(px(24.))
                    .rounded(px(16.))
                    .bg(rgba(CYAN_CARD_BG))
                    .border_2()
                    .border_color(rgba(CYAN_PRIMARY))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight(800.))
                            .text_color(rgba(CHECKPOINT_WHITE))
                            .child(cp_str("q2nj/Z")),
                    )
                    .child(div().flex().flex_wrap().gap(px(6.)).children(
                        tabs.into_iter().map(|tab| {
                            let sel = tab == active_tab;
                            div()
                                .id(SharedString::from(format!("cp-tab-{:?}", tab)))
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(if sel {
                                    rgba(CYAN_PRIMARY)
                                } else {
                                    rgba(0xffffff33)
                                })
                                .bg(if sel {
                                    rgba(0x34e2f133)
                                } else {
                                    rgba(0x00000055)
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .font_weight(FontWeight(700.))
                                .text_color(rgba(CHECKPOINT_WHITE))
                                .child(cp_str(tab.label_key()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                                        cp.active_finalize_tab = tab;
                                    }
                                    this.request_checkpoint_assets(cx);
                                    cx.notify();
                                }))
                        }),
                    ))
                    .child(self.render_trait_grid(state, active_tab, cx)),
            )
            .into_any_element()
    }

    fn render_cp_summary(
        &self,
        state: &CheckpointState,
        palette: data::CardPalette,
    ) -> AnyElement {
        div()
            .w(px(680.))
            .p(px(28.))
            .rounded(px(18.))
            .bg(rgba(palette.primary))
            .border_2()
            .border_color(rgba(palette.shadow))
            .flex()
            .items_center()
            .gap(px(24.))
            .child(self.render_checkpoint_character(&state.traits, 230.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight(800.))
                            .text_color(rgba(0x0b0e14bb))
                            .child(cp_str("s4qVni").to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight(800.))
                            .text_color(rgba(0x0b0e14ff))
                            .child(cp_str("ASrTAc")),
                    )
                    .child(if state.stats.has_personal {
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(summary_stat_tile(
                                dc_intl::t("OIgYlQ"),
                                format_number(state.stats.messages_sent),
                            ))
                            .child(summary_stat_tile(
                                cp_str("3/T12E"),
                                format_duration_short(state.stats.voice_minutes),
                            ))
                            .child(summary_stat_tile(
                                cp_str("ZTDCIv"),
                                format_number(state.stats.emojis_sent),
                            ))
                            .child(summary_stat_tile(
                                cp_str("HM2fjf"),
                                format_number(state.stats.games_played),
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(14.))
                            .text_color(rgba(0x0b0e14cc))
                            .child(cp_str("GL+yOs"))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_cp_share(
        &self,
        state: &CheckpointState,
        palette: data::CardPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_card = state.card_type;
        let card_opts = [
            (CheckpointCardType::Default, cp_str("DZQzJn")),
            (CheckpointCardType::CharacterOnly, cp_str("tUU3fe")),
            (CheckpointCardType::StatsOnly, cp_str("e2UHGT")),
        ];
        // Pick up to 6 recent DM or active channels so the user can share straight to chat!
        let mut dests: Vec<(dc_state::Id, String)> = Vec::new();
        if let Some(cid) = self.channel {
            let label = self
                .stores
                .guilds
                .iter()
                .flat_map(|guild| &guild.channels)
                .find(|c| c.id == cid)
                .map(|c| format!("#{}", c.name))
                .or_else(|| {
                    self.stores
                        .private_channels
                        .iter()
                        .find(|dm| dm.id == cid)
                        .and_then(|dm| {
                            self.stores
                                .dm_recipient(dm)
                                .map(|u| format!("@{}", u.display_name()))
                                .or_else(|| dm.name.clone())
                        })
                })
                .unwrap_or_else(|| format!("Channel {cid}"));
            dests.push((cid, label));
        }
        for dm in self.stores.private_channels.iter().take(5) {
            if dests.iter().any(|(id, _)| *id == dm.id) {
                continue;
            }
            let name = self
                .stores
                .dm_recipient(dm)
                .map(|u| format!("@{}", u.display_name()))
                .or_else(|| dm.name.clone())
                .unwrap_or_else(|| format!("DM {}", dm.id));
            dests.push((dm.id, name));
        }
        let target_ch = state.share_target_channel.or_else(|| dests.first().map(|(id, _)| *id));

        div()
            .w(px(620.))
            .p(px(28.))
            .rounded(px(16.))
            .bg(rgba(CYAN_CARD_BG))
            .border_2()
            .border_color(rgba(palette.primary))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight(800.))
                    .text_color(rgba(CHECKPOINT_WHITE))
                    .child(dc_intl::t("RDE0Sc")),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(rgba(0xdfdfdfcc))
                    .child(cp_str("KXDPot")),
            )
            .child(div().flex().gap(px(8.)).children(card_opts.into_iter().map(
                |(ct, lbl)| {
                    let sel = active_card == ct;
                    div()
                        .id(SharedString::from(format!("cp-share-card-{}", ct.wire())))
                        .h(px(32.))
                        .px(px(12.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if sel {
                            rgba(palette.primary)
                        } else {
                            rgba(0xffffff33)
                        })
                        .bg(if sel {
                            rgba(0x34e2f133)
                        } else {
                            rgba(0x00000055)
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgba(CHECKPOINT_WHITE))
                        .child(lbl)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(cp) = this.checkpoint_2026.as_mut() {
                                cp.card_type = ct;
                                cp.share_forwarded = false;
                            }
                            cx.notify();
                        }))
                },
            )))
            .when(!dests.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(6.))
                        .children(dests.into_iter().map(|(cid, name)| {
                            let sel = target_ch == Some(cid);
                            div()
                                .id(SharedString::from(format!("cp-share-dest-{cid}")))
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(if sel {
                                    rgba(palette.primary)
                                } else {
                                    rgba(0xffffff22)
                                })
                                .bg(if sel {
                                    rgba(0x34e2f133)
                                } else {
                                    rgba(0x00000066)
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .text_color(rgba(CHECKPOINT_WHITE))
                                .child(name)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(cp) = this.checkpoint_2026.as_mut() {
                                        cp.share_target_channel = Some(cid);
                                        cp.share_forwarded = false;
                                    }
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(
                div()
                    .id("checkpoint-forward-card")
                    .h(px(40.))
                    .px(px(20.))
                    .rounded(px(8.))
                    .bg(rgba(palette.primary))
                    .when(target_ch.is_none() || state.share_sending, |d| d.opacity(0.5))
                    .when(target_ch.is_some() && !state.share_sending, |d| {
                        d.cursor_pointer()
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("clips_share", 16., "--black"))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight(700.))
                            .text_color(rgba(0x000000ff))
                            .child(if state.share_forwarded {
                                dc_intl::t("kwmYkt")
                            } else {
                                dc_intl::t("I3ltXO")
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let Some(cid) = target_ch else { return };
                        let card_type = if let Some(cp) = this.checkpoint_2026.as_mut() {
                            if cp.share_sending {
                                return;
                            }
                            cp.share_sending = true;
                            cp.card_type
                        } else {
                            return;
                        };
                        let _ = this
                            .requests
                            .send(share_checkpoint_request(cid, card_type));
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    #[cfg(feature = "capture")]
    pub(crate) fn script_checkpoint_2026(&mut self, arg: &str, cx: &mut Context<Self>) -> String {
        match arg.trim() {
            "close" => {
                self.close_checkpoint_2026();
                cx.notify();
                "checkpoint closed".to_owned()
            }
            "summary" => {
                self.open_checkpoint_2026(cx);
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.loading = false;
                    cp.slide = CheckpointSlide::Summary;
                }
                cx.notify();
                "checkpoint opened (summary)".to_owned()
            }
            "squad" => {
                self.open_checkpoint_2026(cx);
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.loading = false;
                    cp.slide = CheckpointSlide::Squad;
                }
                cx.notify();
                "checkpoint opened (squad)".to_owned()
            }
            _ => {
                self.open_checkpoint_2026(cx);
                if let Some(cp) = self.checkpoint_2026.as_mut() {
                    cp.loading = false;
                }
                "checkpoint opened (home)".to_owned()
            }
        }
    }
}

fn summary_stat_tile(label: &str, value: String) -> AnyElement {
    div()
        .w(px(164.))
        .p(px(12.))
        .rounded(px(10.))
        .bg(rgba(0x0b0e1422))
        .border_1()
        .border_color(rgba(0x0b0e1433))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(22.))
                .font_weight(FontWeight(800.))
                .text_color(rgba(0x0b0e14ff))
                .child(value),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight(700.))
                .text_color(rgba(0x0b0e14bb))
                .child(label.to_uppercase()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_925433_slides_intl_and_requests() {
        for key in [
            "0ZQw/X", "13/7kX", "7hB4kg", "I0v0Qv", "I3ltXO", "K3lovD", "OIgYlQ", "PDTjLN",
            "PoWNfe", "R3BPH+", "RDE0Sc", "URyqtP", "Ve9Ge6", "YqAjXy", "cpT0Cq", "fjcCk5",
            "i4jeWR", "kwmYkt", "oeb1vg", "sMOuuS", "w4m945",
        ] {
            assert!(dc_intl::has_key(key), "missing 925433 key {key}");
        }
        assert_eq!(CheckpointSlide::Home.next(), Some(CheckpointSlide::Voice));
        assert_eq!(CheckpointSlide::Home.prev(), None);
        assert_eq!(CheckpointSlide::Share.next(), None);
        assert!(matches!(
            fetch_checkpoint_request(),
            Request::Rest { route, .. } if route == "/checkpoint"
        ));
        assert!(matches!(
            complete_checkpoint_request(&CheckpointTraits::default()),
            Request::Rest { route, body: Some(b), .. }
                if route == "/checkpoint/complete" && b["base"] == 1 && b["face"] == 1
        ));
        assert!(matches!(
            reset_checkpoint_request(),
            Request::Rest { route, .. } if route == "/checkpoint/reset"
        ));
        assert!(matches!(
            share_checkpoint_request(123, CheckpointCardType::CharacterOnly),
            Request::Rest { route, body: Some(b), .. }
                if route == "/channels/123/messages" && b["checkpoint_card_type"] == 1
        ));
    }

    #[test]
    fn checkpoint_character_layer_order_and_stats_parsing() {
        let normal = CheckpointTraits {
            base: 1,
            face: 1,
            outfit: 1,
            hat: 1,
            shoes: 1,
            wearable: 2, // stickers: front
            aura: 1,
        };
        let layers = character_layers(&normal);
        assert!(layers[0].0.starts_with("cp-layer:base:"));
        let wings = CheckpointTraits {
            wearable: 1, // angel wings: behind body
            ..normal
        };
        let wing_layers = character_layers(&wings);
        assert!(wing_layers[0].0.starts_with("cp-layer:wearable:"));

        let parsed = CheckpointStats::from_response(
            &json!({
                "stats": {
                    "voice": { "total_voice_minutes": 342.4, "total_voice_minutes_percentile": 84.0 },
                    "messages": { "num_messages_sent": 1500, "num_messages_sent_percentile": 96.0 },
                    "guilds": { "guilds": [{ "guild": { "id": "1", "name": "Test" }, "num_days_interacted": 120, "num_days_interacted_percentile": 72.0 }] },
                    "emojis": { "num_emojis_sent": 45, "num_emojis_sent_percentile": 40.0, "emojis": [] },
                    "games": { "total_games_played": 7, "total_games_played_percentile": 55.0, "games": [], "total_days_played": 60, "total_days_played_percentile": 91.0 },
                    "sidekick": null,
                    "users": [],
                    "power": { "power_level": 9001, "power_level_percentile": 99.0 }
                },
                "global_stats": {}
            }),
            "alice".to_owned(),
        );
        assert!(parsed.has_personal);
        assert_eq!(parsed.voice_minutes, 342);
        assert_eq!(top_percent(parsed.voice_percentile), Some(16));
        assert_eq!(top_percent(parsed.emojis_percentile), None);
        assert_eq!(parsed.guilds[0].name, "Test");
    }
}
