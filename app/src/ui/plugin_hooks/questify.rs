//! Questify UI hooks (Equicord `src/equicordplugins/questify`, GPL-3.0-or-later).

use super::super::motion::Transitions as _;
use super::super::tooltip::{Body, Tip};
use super::super::{Root, color, icon};
use super::plugin_notifications::{Action, Notification};
use crate::plugins::State;
use crate::plugins::questify::{
    HideSettings, ID, IncludedTypes, QuestButtonAction, QuestButtonDisplay, QuestButtonIndicator,
    QuestStatus, QuestSubsort, QuestTileGradient, Rgb, TileTheme, UiSettings,
    completed_quest_notification_text, count_included_unclaimed_quests, find_new_excluded_ids,
    find_new_included_quests, format_claim_deadline, format_hidden_statuses, format_orbs_balance,
    format_quest_order, get_quest_status, move_status_in_order, new_excluded_notification_text,
    new_quests_notification_text, normalize_quest_name, parse_hidden_statuses, parse_quest_order,
    sort_claimed_quests, sort_quests, toggle_hidden_status,
};
use dc_state::quests::{ClaimedQuest, Filter, Quest, SortMethod};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, deferred, div,
    prelude::*, px, rgba,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashSet;
use std::time::{Duration, Instant};

const STORAGE_IGNORED_KEY: &str = "plugin-questify-ignored-ids";
const STORAGE_LAST_SORT_KEY: &str = "plugin-questify-last-sort";
const STORAGE_LAST_FILTERS_KEY: &str = "plugin-questify-last-filters";

#[derive(Default)]
struct Runtime {
    loaded: bool,
    ignored_ids: Vec<String>,
    last_sort: Option<String>,
    last_filters: Vec<String>,
    button_menu: Option<(f32, f32)>,
    notified_completed: HashSet<String>,
    auto_fetch_started: bool,
    last_auto_fetch: Option<Instant>,
}

thread_local! {
    static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default());
}

fn ensure_loaded(rt: &mut Runtime) {
    if rt.loaded {
        return;
    }
    rt.loaded = true;
    if let Some(arr) = crate::storage::get(STORAGE_IGNORED_KEY).and_then(|v| v.as_array().cloned())
    {
        rt.ignored_ids = arr
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    rt.last_sort =
        crate::storage::get(STORAGE_LAST_SORT_KEY).and_then(|v| v.as_str().map(str::to_owned));
    if let Some(arr) =
        crate::storage::get(STORAGE_LAST_FILTERS_KEY).and_then(|v| v.as_array().cloned())
    {
        rt.last_filters = arr
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
}

fn persist_ignored(ids: &[String]) {
    if !crate::storage::is_capture_run() {
        crate::storage::set(STORAGE_IGNORED_KEY, json!(ids));
    }
}

pub(in crate::ui) fn ignored_ids() -> Vec<String> {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        rt.ignored_ids.clone()
    })
}

pub(in crate::ui) fn is_ignored(quest_id: &str) -> bool {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        rt.ignored_ids.iter().any(|id| id == quest_id)
    })
}

pub(in crate::ui) fn add_ignored(quest_id: &str) {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        if !rt.ignored_ids.iter().any(|id| id == quest_id) {
            rt.ignored_ids.push(quest_id.to_owned());
            persist_ignored(&rt.ignored_ids);
        }
    });
}

pub(in crate::ui) fn remove_ignored(quest_id: &str) {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        let before = rt.ignored_ids.len();
        rt.ignored_ids.retain(|id| id != quest_id);
        if rt.ignored_ids.len() != before {
            persist_ignored(&rt.ignored_ids);
        }
    });
}

pub(in crate::ui) fn reset_ignored() {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        if !rt.ignored_ids.is_empty() {
            rt.ignored_ids.clear();
            persist_ignored(&rt.ignored_ids);
        }
    });
}

pub(in crate::ui) fn validate_ignored(quests: &[Quest], excluded: &[String]) {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        let before = rt.ignored_ids.len();
        rt.ignored_ids
            .retain(|id| quests.iter().any(|q| &q.id == id) || excluded.iter().any(|ex| ex == id));
        if rt.ignored_ids.len() != before {
            persist_ignored(&rt.ignored_ids);
        }
    });
}

pub(in crate::ui) fn ignore_all_unclaimed(quests: &[Quest], excluded: &[String], now_ms: i64) {
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        let existing: HashSet<String> = rt.ignored_ids.iter().cloned().collect();
        let mut next = Vec::new();
        let mut seen = HashSet::new();
        for quest in quests {
            if (existing.contains(&quest.id)
                || get_quest_status(quest, &rt.ignored_ids, now_ms, false)
                    == QuestStatus::Unclaimed)
                && seen.insert(quest.id.clone())
            {
                next.push(quest.id.clone());
            }
        }
        for id in excluded {
            if existing.contains(id) && seen.insert(id.clone()) {
                next.push(id.clone());
            }
        }
        rt.ignored_ids = next;
        persist_ignored(&rt.ignored_ids);
    });
}

pub(in crate::ui) fn read_hide_in(state: &State) -> Option<HideSettings> {
    if crate::plugins::bypassed() || !state.is_on(ID) {
        return None;
    }
    Some(HideSettings {
        disable_quests_everything: state.value(ID, "disableQuestsEverything") == Value::Bool(true),
        disable_relocation_notices: state.value(ID, "disableRelocationNotices")
            == Value::Bool(true),
        disable_sponsored_banner: state.value(ID, "disableSponsoredBanner") == Value::Bool(true),
        disable_account_panel_promo: state.value(ID, "disableAccountPanelPromo")
            == Value::Bool(true),
        disable_account_panel_quest_progress: state.value(ID, "disableAccountPanelQuestProgress")
            == Value::Bool(true),
        disable_orbs_and_quests_badges: state.value(ID, "disableOrbsAndQuestsBadges")
            == Value::Bool(true),
    })
}

fn non_empty_string(value: Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn vol_of(state: &State, key: &str) -> u8 {
    state
        .value(ID, key)
        .as_f64()
        .unwrap_or(100.)
        .round()
        .clamp(0., 100.) as u8
}

pub(in crate::ui) fn read_ui_in(state: &State) -> Option<UiSettings> {
    let hide = read_hide_in(state)?;
    let badge_decimal = state
        .value(ID, "questButtonBadgeColor")
        .as_f64()
        .unwrap_or(2_842_239.)
        .round()
        .clamp(0., 16_777_215.) as u32;
    let interval = state
        .value(ID, "questFetchInterval")
        .as_f64()
        .unwrap_or(2700.)
        .round()
        .max(0.) as u64;

    Some(UiSettings {
        hide,
        prevent_video_quests_pausing: state.value(ID, "preventVideoQuestsPausing")
            == Value::Bool(true),
        button_display: QuestButtonDisplay::parse(
            state
                .value(ID, "questButtonDisplay")
                .as_str()
                .unwrap_or("always"),
        ),
        button_included_types: IncludedTypes::from_value(
            &state.value(ID, "questButtonIncludedTypes"),
        ),
        button_indicator: QuestButtonIndicator::parse(
            state
                .value(ID, "questButtonIndicator")
                .as_str()
                .unwrap_or("both"),
        ),
        button_badge_color: Rgb::from_decimal(badge_decimal),
        button_left_action: QuestButtonAction::parse(
            state
                .value(ID, "questButtonLeftClickAction")
                .as_str()
                .unwrap_or("open-quests"),
            QuestButtonAction::OpenQuests,
        ),
        button_middle_action: QuestButtonAction::parse(
            state
                .value(ID, "questButtonMiddleClickAction")
                .as_str()
                .unwrap_or("plugin-settings"),
            QuestButtonAction::PluginSettings,
        ),
        button_right_action: QuestButtonAction::parse(
            state
                .value(ID, "questButtonRightClickAction")
                .as_str()
                .unwrap_or("context-menu"),
            QuestButtonAction::ContextMenu,
        ),
        notify_on_quest_complete: state.value(ID, "notifyOnQuestComplete") == Value::Bool(true),
        quest_completed_alert_sound: non_empty_string(state.value(ID, "questCompletedAlertSound")),
        quest_completed_alert_volume: vol_of(state, "questCompletedAlertVolume"),
        notify_on_new_quests: state.value(ID, "notifyOnNewQuests") == Value::Bool(true),
        new_quest_alert_sound: non_empty_string(state.value(ID, "newQuestAlertSound")),
        new_quest_alert_volume: vol_of(state, "newQuestAlertVolume"),
        notify_on_new_excluded_quests: state.value(ID, "notifyOnNewExcludedQuests")
            == Value::Bool(true),
        new_excluded_quest_alert_sound: non_empty_string(
            state.value(ID, "newExcludedQuestAlertSound"),
        ),
        new_excluded_quest_alert_volume: vol_of(state, "newExcludedQuestAlertVolume"),
        quest_fetch_interval_secs: interval,
        tile_unclaimed_color: state
            .value(ID, "questTileUnclaimedColor")
            .as_str()
            .and_then(Rgb::parse_setting),
        tile_claimed_color: state
            .value(ID, "questTileClaimedColor")
            .as_str()
            .and_then(Rgb::parse_setting),
        tile_ignored_color: state
            .value(ID, "questTileIgnoredColor")
            .as_str()
            .and_then(Rgb::parse_setting),
        tile_expired_color: state
            .value(ID, "questTileExpiredColor")
            .as_str()
            .and_then(Rgb::parse_setting),
        tile_gradient: QuestTileGradient::parse(
            state
                .value(ID, "questTileGradient")
                .as_str()
                .unwrap_or("intense"),
        ),
        tile_preload: state.value(ID, "questTilePreload") == Value::Bool(true),
        quest_order: parse_quest_order(
            state
                .value(ID, "questOrder")
                .as_str()
                .unwrap_or("UNCLAIMED,CLAIMED,IGNORED,EXPIRED"),
        ),
        hidden_statuses: parse_hidden_statuses(
            state
                .value(ID, "hiddenQuestStatuses")
                .as_str()
                .unwrap_or(""),
        ),
        unclaimed_subsort: QuestSubsort::parse(
            state
                .value(ID, "unclaimedSubsort")
                .as_str()
                .unwrap_or("Expiring ASC"),
            QuestSubsort::ExpiringAsc,
        ),
        claimed_subsort: QuestSubsort::parse(
            state
                .value(ID, "claimedSubsort")
                .as_str()
                .unwrap_or("Claimed DESC"),
            QuestSubsort::ClaimedDesc,
        ),
        ignored_subsort: QuestSubsort::parse(
            state
                .value(ID, "ignoredSubsort")
                .as_str()
                .unwrap_or("Recent DESC"),
            QuestSubsort::RecentDesc,
        ),
        expired_subsort: QuestSubsort::parse(
            state
                .value(ID, "expiredSubsort")
                .as_str()
                .unwrap_or("Expiring DESC"),
            QuestSubsort::ExpiringDesc,
        ),
        remember_sort: state.value(ID, "rememberQuestPageSort") == Value::Bool(true),
        remember_filters: state.value(ID, "rememberQuestPageFilters") == Value::Bool(true),
    })
}

fn current_ui() -> Option<UiSettings> {
    crate::plugins::with(read_ui_in)
}

fn check_hide(pred: impl FnOnce(HideSettings) -> bool) -> bool {
    let active = crate::plugins::with(read_hide_in).is_some_and(pred);
    if active {
        crate::plugins::note(ID);
    }
    active
}

pub(in crate::ui) fn active() -> bool {
    let on = current_ui().is_some_and(|s| !s.hide.disable_quests_everything);
    if on {
        crate::plugins::note(ID);
    }
    on
}

pub(in crate::ui) fn disables_everything() -> bool {
    check_hide(|s| s.disable_quests_everything)
}

pub(in crate::ui) fn hides_home_quests_tab() -> bool {
    check_hide(HideSettings::hides_home_quests_tab)
}

pub(in crate::ui) fn hides_discovery_quests_tab() -> bool {
    check_hide(HideSettings::hides_discovery_quests_tab)
}

pub(in crate::ui) fn hides_sponsored_banner() -> bool {
    check_hide(HideSettings::hides_sponsored_banner)
}

pub(in crate::ui) fn blocks_quest_fetch() -> bool {
    check_hide(HideSettings::blocks_quest_fetch)
}

pub(in crate::ui) fn hides_profile_badge(badge_id: &str) -> bool {
    check_hide(|s| s.hides_profile_badge(badge_id))
}

pub(in crate::ui) fn hides_entire_quest_bar() -> bool {
    check_hide(HideSettings::hides_entire_quest_bar)
}

pub(in crate::ui) fn allows_account_panel_quest(is_progress: bool) -> bool {
    let Some(settings) = crate::plugins::with(read_hide_in) else {
        return true;
    };
    let allowed = settings.allows_account_panel_quest(is_progress);
    if !allowed {
        crate::plugins::note(ID);
    }
    allowed
}

pub(in crate::ui) fn prevents_video_pausing() -> bool {
    let on = current_ui()
        .is_some_and(|s| !s.hide.disable_quests_everything && s.prevent_video_quests_pausing);
    if on {
        crate::plugins::note(ID);
    }
    on
}

pub(in crate::ui) fn formats_orbs_balance(balance: u64) -> String {
    if active() {
        format_orbs_balance(balance)
    } else {
        balance.to_string()
    }
}

pub(in crate::ui) fn normalized_bar_title(quest: &Quest) -> Option<String> {
    if active() {
        Some(normalize_quest_name(&quest.config.quest_name))
    } else {
        None
    }
}

pub(in crate::ui) fn claim_deadline_text(quest: &Quest) -> Option<String> {
    if active() {
        format_claim_deadline(quest)
    } else {
        None
    }
}

pub(in crate::ui) fn tile_theme_for(quest: &Quest, now_ms: i64) -> Option<TileTheme> {
    let settings = current_ui()?;
    if settings.hide.disable_quests_everything {
        return None;
    }
    let ignored = ignored_ids();
    let theme = settings.tile_theme(quest, &ignored, now_ms)?;
    crate::plugins::note(ID);
    Some(theme)
}

pub(in crate::ui) fn sort_visible_quests<'a>(
    quests: &[&'a Quest],
    apply_questify_sort: bool,
    now_ms: i64,
) -> Option<Vec<&'a Quest>> {
    let settings = current_ui()?;
    if settings.hide.disable_quests_everything {
        return None;
    }
    crate::plugins::note(ID);
    let ignored = ignored_ids();
    Some(sort_quests(
        quests,
        &settings,
        &ignored,
        now_ms,
        apply_questify_sort,
    ))
}

pub(in crate::ui) fn sort_claimed<'a>(
    claimed: &[&'a ClaimedQuest],
) -> Option<Vec<&'a ClaimedQuest>> {
    let settings = current_ui()?;
    if settings.hide.disable_quests_everything {
        return None;
    }
    crate::plugins::note(ID);
    Some(sort_claimed_quests(claimed, settings.claimed_subsort))
}

pub(in crate::ui) fn should_preload_assets() -> bool {
    let on = current_ui().is_some_and(|s| !s.hide.disable_quests_everything && s.tile_preload);
    if on {
        crate::plugins::note(ID);
    }
    on
}

/// Restores saved sort choice when opening the Quests page.
/// Returns `(questify_sort, stock_sort)`.
pub(in crate::ui) fn initial_sort_choice() -> Option<(bool, SortMethod)> {
    let settings = current_ui()?;
    if settings.hide.disable_quests_everything {
        return None;
    }
    crate::plugins::note(ID);
    if !settings.remember_sort {
        return Some((true, SortMethod::Suggested));
    }
    let saved = RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        rt.last_sort.clone()
    });
    match saved.as_deref() {
        None | Some("questify") => Some((true, SortMethod::Suggested)),
        Some("suggested") => Some((false, SortMethod::Suggested)),
        Some("most_recent") => Some((false, SortMethod::MostRecent)),
        Some("expiring_soon") => Some((false, SortMethod::ExpiringSoon)),
        Some("recently_enrolled") => Some((false, SortMethod::RecentlyEnrolled)),
        Some(_) => Some((true, SortMethod::Suggested)),
    }
}

pub(in crate::ui) fn remember_sort_choice(questify_sort: bool, sort: SortMethod) {
    let wire = if questify_sort {
        "questify"
    } else {
        sort.wire()
    };
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        rt.last_sort = Some(wire.to_owned());
    });
    if !crate::storage::is_capture_run() {
        crate::storage::set(STORAGE_LAST_SORT_KEY, Value::from(wire));
    }
}

pub(in crate::ui) fn initial_filter_choices() -> Option<Vec<Filter>> {
    let settings = current_ui()?;
    if settings.hide.disable_quests_everything || !settings.remember_filters {
        return None;
    }
    crate::plugins::note(ID);
    let saved = RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        rt.last_filters.clone()
    });
    Some(
        saved
            .iter()
            .filter_map(|wire| Filter::from_wire(wire))
            .collect(),
    )
}

pub(in crate::ui) fn remember_filter_choices(filters: &[Filter]) {
    let wires: Vec<String> = filters.iter().map(|f| f.wire().to_owned()).collect();
    RUNTIME.with(|cell| {
        let mut rt = cell.borrow_mut();
        ensure_loaded(&mut rt);
        rt.last_filters = wires.clone();
    });
    if !crate::storage::is_capture_run() {
        crate::storage::set(STORAGE_LAST_FILTERS_KEY, json!(wires));
    }
}

fn play_alert_sound(sound: Option<&str>, volume: u8) {
    let Some(name) = sound.filter(|s| !s.is_empty()) else {
        return;
    };
    let vol = (f32::from(volume) / 100.0).clamp(0.0, 1.0);
    let _ = crate::sounds::play_with(name, vol, dc_voice::sound::Output::Default);
}

impl Root {
    fn questify_badge_count(&self, settings: &UiSettings) -> usize {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let ignored = ignored_ids();
        count_included_unclaimed_quests(&self.quests.store.quests, &ignored, settings, now_ms)
    }

    /// True when the Home button should not appear selected while on Quests because the Quest button is shown.
    pub(in crate::ui) fn questify_disguises_home_button(&self) -> bool {
        let Some(settings) = current_ui() else {
            return false;
        };
        let count = self.questify_badge_count(&settings);
        let disguises = settings.disguises_home_button(count, self.quests_active());
        if disguises {
            crate::plugins::note(ID);
        }
        disguises
    }

    fn questify_run_button_action(
        &mut self,
        action: QuestButtonAction,
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        match action {
            QuestButtonAction::OpenQuests => self.open_quests(cx),
            QuestButtonAction::PluginSettings => self.open_plugin_settings(ID, cx),
            QuestButtonAction::ContextMenu => {
                RUNTIME.with(|cell| {
                    let mut rt = cell.borrow_mut();
                    rt.button_menu = if rt.button_menu.is_some() {
                        None
                    } else {
                        Some(anchor)
                    };
                });
                cx.notify();
            }
            QuestButtonAction::Nothing => {}
        }
    }

    /// Server-rail Quest button inserted right above Read All Notifications (`QuestButton`).
    pub(in crate::ui) fn questify_rail_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = current_ui()?;
        let badge_count = self.questify_badge_count(&settings);
        let selected = self.quests_active();
        if !settings.show_quest_button(badge_count, selected) {
            return None;
        }
        crate::plugins::note(ID);

        let show_pill = badge_count > 0 && settings.button_indicator.shows_pill();
        let show_badge = badge_count > 0 && settings.button_indicator.shows_badge();
        let badge_rgb = settings.button_badge_color;
        let badge_bg = rgba(badge_rgb.to_rgba(0xff));
        let badge_fg = if badge_rgb.is_darkish(0.5) {
            color("--white")
        } else {
            rgba(0x0000_00ff)
        };
        let left_action = settings.button_left_action;
        let middle_action = settings.button_middle_action;
        let right_action = settings.button_right_action;

        let tile = div()
            .id("questify-rail-button")
            .relative()
            .flex_none()
            .size(px(40.))
            .rounded(px(12.))
            .bg(if selected {
                color("--background-brand")
            } else {
                color("--background-mod-subtle")
            })
            .hover(|style| style.bg(color("--background-brand")))
            .rule(super::super::motion::Rule::CircleIconButton)
            .flex()
            .items_center()
            .justify_center()
            .child(icon(
                "home_quests",
                22.,
                if selected {
                    "--white"
                } else {
                    "--text-default"
                },
            ))
            .when(show_badge, |el| {
                let text_count = if badge_count > 99 {
                    "99+".to_owned()
                } else {
                    badge_count.to_string()
                };
                el.child(
                    div()
                        .absolute()
                        .bottom(px(-2.))
                        .right(px(-2.))
                        .min_w(px(16.))
                        .h(px(16.))
                        .px(px(4.))
                        .rounded_full()
                        .bg(badge_bg)
                        .border_2()
                        .border_color(color("--background-base-lowest"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .line_height(px(12.))
                        .font_weight(FontWeight(700.))
                        .text_color(badge_fg)
                        .child(text_count),
                )
            });

        let interactive = self
            .with_tip(
                "questify-rail-tip",
                Tip::rail(Body::Heading("Quests".into())),
                tile,
                cx,
            )
            .cursor_pointer()
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                let p = ev.position();
                this.questify_run_button_action(
                    left_action,
                    (f32::from(p.x) + 12., f32::from(p.y)),
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let p = ev.position;
                    this.questify_run_button_action(
                        middle_action,
                        (f32::from(p.x) + 12., f32::from(p.y)),
                        cx,
                    );
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let p = ev.position;
                    this.questify_run_button_action(
                        right_action,
                        (f32::from(p.x) + 12., f32::from(p.y)),
                        cx,
                    );
                }),
            );

        Some(
            div()
                .relative()
                .w(px(72.))
                .h(px(40.))
                .flex_none()
                .flex()
                .justify_center()
                .child(super::super::motion::rail::pill(
                    "questify", selected, show_pill,
                ))
                .child(interactive)
                .into_any_element(),
        )
    }

    /// Context menu popout for the Questify rail button (`QuestButtonContextMenu`).
    pub(in crate::ui) fn questify_button_menu_layer(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (ax, ay) = RUNTIME.with(|cell| cell.borrow().button_menu)?;
        let settings = current_ui()?;
        if settings.hide.disable_quests_everything {
            return None;
        }
        let badge_count = self.questify_badge_count(&settings);
        let ignored_count = ignored_ids().len();
        let mark_all_disabled = badge_count == 0;
        let reset_disabled = ignored_count == 0;

        let menu_w = 210.0_f32;
        let left = ax.min((self.viewport.0 - menu_w - 12.).max(8.)).max(8.);
        let top = ay.min((self.viewport.1 - 180.).max(8.)).max(8.);

        let row = |id: &'static str, label: &'static str, disabled: bool| {
            div()
                .id(id)
                .w_full()
                .px(px(8.))
                .py(px(7.))
                .rounded(px(4.))
                .text_size(px(14.))
                .line_height(px(18.))
                .font_weight(FontWeight(500.))
                .when(disabled, |d| {
                    d.opacity(0.45).text_color(color("--text-muted"))
                })
                .when(!disabled, |d| {
                    d.cursor_pointer()
                        .text_color(color("--interactive-text-default"))
                        .hover(|s| s.bg(color("--brand-500")).text_color(color("--white")))
                })
                .child(label)
        };

        Some(
            deferred(
                div()
                    .id("questify-button-menu-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| {
                            RUNTIME.with(|cell| cell.borrow_mut().button_menu = None);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|_, _, _, cx| {
                            RUNTIME.with(|cell| cell.borrow_mut().button_menu = None);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id("questify-button-menu")
                            .occlude()
                            .absolute()
                            .left(px(left))
                            .top(px(top))
                            .w(px(menu_w))
                            .p(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(color("--border-subtle"))
                            .bg(color("--background-surface-high"))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                row(
                                    "questify-menu-mark-all-ignored",
                                    "Mark All Ignored",
                                    mark_all_disabled,
                                )
                                .when(!mark_all_disabled, |el| {
                                    el.on_click(cx.listener(|this, _, _, cx| {
                                        let now = chrono::Utc::now().timestamp_millis();
                                        ignore_all_unclaimed(
                                            &this.quests.store.quests,
                                            &this.quests.store.excluded_quests,
                                            now,
                                        );
                                        RUNTIME.with(|cell| cell.borrow_mut().button_menu = None);
                                        cx.notify();
                                    }))
                                }),
                            )
                            .child(
                                row(
                                    "questify-menu-reset-ignored",
                                    "Reset Ignored List",
                                    reset_disabled,
                                )
                                .when(!reset_disabled, |el| {
                                    el.on_click(cx.listener(|_, _, _, cx| {
                                        reset_ignored();
                                        RUNTIME.with(|cell| cell.borrow_mut().button_menu = None);
                                        cx.notify();
                                    }))
                                }),
                            )
                            .child(
                                row("questify-menu-fetch-quests", "Fetch Quests", false).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        RUNTIME.with(|cell| cell.borrow_mut().button_menu = None);
                                        this.questify_fetch_quests_now(cx);
                                    }),
                                ),
                            ),
                    ),
            )
            .with_priority(96)
            .into_any_element(),
        )
    }

    /// Triggers an immediate `/quests/@me` refresh for Questify.
    pub(in crate::ui) fn questify_fetch_quests_now(&mut self, cx: &mut Context<Self>) {
        if blocks_quest_fetch() {
            return;
        }
        self.requested.remove("quests:current");
        self.fetched.remove("quests:current");
        self.requested.insert("quests:current".to_owned());
        let _ = self.requests.send(crate::net::Request::Fetch {
            key: "quests:current".to_owned(),
            route: dc_state::quests::CURRENT_ROUTE.to_owned(),
        });
        self.quests.store.begin_current();
        cx.notify();
    }

    /// Starts the periodic Quest auto-fetch loop once when Questify is enabled (skipped in capture/inert runs).
    pub(in crate::ui) fn questify_ensure_auto_fetch(&mut self, cx: &mut Context<Self>) {
        if crate::storage::is_capture_run() || crate::inert::on() {
            return;
        }
        let Some(settings) = current_ui() else {
            return;
        };
        if settings.clamped_fetch_interval_secs().is_none() {
            return;
        }
        let should_spawn = RUNTIME.with(|cell| {
            let mut rt = cell.borrow_mut();
            if rt.auto_fetch_started {
                false
            } else {
                rt.auto_fetch_started = true;
                rt.last_auto_fetch = Some(Instant::now());
                true
            }
        });
        if !should_spawn {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        let Some(settings) = current_ui() else {
                            RUNTIME.with(|cell| cell.borrow_mut().auto_fetch_started = false);
                            return false;
                        };
                        let Some(interval) = settings.clamped_fetch_interval_secs() else {
                            RUNTIME.with(|cell| cell.borrow_mut().auto_fetch_started = false);
                            return false;
                        };
                        let due = RUNTIME.with(|cell| {
                            cell.borrow()
                                .last_auto_fetch
                                .is_none_or(|t| t.elapsed() >= Duration::from_secs(interval))
                        });
                        if due {
                            RUNTIME.with(|cell| {
                                cell.borrow_mut().last_auto_fetch = Some(Instant::now());
                            });
                            this.questify_fetch_quests_now(cx);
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

    /// Runs after `GET /quests/@me` applies into `QuestStore`: validates ignored IDs and alerts on new Quests.
    pub(in crate::ui) fn questify_on_quests_fetched(
        &mut self,
        prev_ids: &HashSet<String>,
        prev_excluded: &HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = current_ui() else {
            return;
        };
        if settings.hide.disable_quests_everything {
            return;
        }
        crate::plugins::note(ID);
        validate_ignored(
            &self.quests.store.quests,
            &self.quests.store.excluded_quests,
        );
        self.questify_ensure_auto_fetch(cx);

        let now_ms = chrono::Utc::now().timestamp_millis();
        let ignored = ignored_ids();
        let new_quests = find_new_included_quests(
            prev_ids,
            &self.quests.store.quests,
            &ignored,
            &settings,
            now_ms,
        );
        if !new_quests.is_empty() {
            if settings.notify_on_new_quests
                && let Some((title, body)) = new_quests_notification_text(&new_quests)
            {
                self.plugin_notify(
                    Notification {
                        title,
                        body,
                        icon: None,
                        action: Action::OpenQuests,
                    },
                    true,
                    cx,
                );
            }
            play_alert_sound(
                settings.new_quest_alert_sound.as_deref(),
                settings.new_quest_alert_volume,
            );
        }

        if settings.notify_on_new_excluded_quests
            || settings.new_excluded_quest_alert_sound.is_some()
        {
            let new_excluded =
                find_new_excluded_ids(prev_excluded, &self.quests.store.excluded_quests);
            if !new_excluded.is_empty() {
                if settings.notify_on_new_excluded_quests
                    && let Some((title, body)) = new_excluded_notification_text(&new_excluded)
                {
                    self.plugin_notify(
                        Notification {
                            title,
                            body,
                            icon: None,
                            action: Action::OpenQuests,
                        },
                        true,
                        cx,
                    );
                }
                play_alert_sound(
                    settings.new_excluded_quest_alert_sound.as_deref(),
                    settings.new_excluded_quest_alert_volume,
                );
            }
        }
    }

    /// Runs after `QUESTS_USER_STATUS_UPDATE`: alerts when a Quest newly reaches completion (unclaimed).
    pub(in crate::ui) fn questify_on_user_status_update(
        &mut self,
        data: &Value,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = current_ui() else {
            return;
        };
        if settings.hide.disable_quests_everything {
            return;
        }
        validate_ignored(
            &self.quests.store.quests,
            &self.quests.store.excluded_quests,
        );
        let status = &data["user_status"];
        let Some(quest_id) = status["quest_id"].as_str() else {
            return;
        };
        let claimed = status["claimed_at"].as_str().is_some();
        let Some(completed_raw) = status["completed_at"].as_str() else {
            return;
        };
        if claimed {
            return;
        }
        let recently_completed = chrono::DateTime::parse_from_rfc3339(completed_raw)
            .ok()
            .is_some_and(|dt| {
                let age_ms = chrono::Utc::now().timestamp_millis() - dt.timestamp_millis();
                age_ms <= 5_000
            });
        if !recently_completed {
            return;
        }
        let first_time = RUNTIME.with(|cell| {
            cell.borrow_mut()
                .notified_completed
                .insert(quest_id.to_owned())
        });
        if !first_time {
            return;
        }
        crate::plugins::note(ID);
        if settings.notify_on_quest_complete {
            let quest_name = self
                .quests
                .store
                .quests
                .iter()
                .find(|q| q.id == quest_id)
                .map_or("Quest", |q| q.config.quest_name.as_str());
            let (title, body) = completed_quest_notification_text(quest_name);
            self.plugin_notify(
                Notification {
                    title,
                    body,
                    icon: None,
                    action: Action::OpenQuests,
                },
                true,
                cx,
            );
        }
        play_alert_sound(
            settings.quest_completed_alert_sound.as_deref(),
            settings.quest_completed_alert_volume,
        );
    }

    /// Prepends Questify's own items (Mark/Unmark as Ignored, Copy Quest ID) to a Quest tile's context menu.
    pub(in crate::ui) fn questify_tile_menu_items(
        &self,
        quest_id: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !active() {
            return Vec::new();
        }
        let ignored = is_ignored(quest_id);
        let qid_ignore = quest_id.to_owned();
        let qid_copy = quest_id.to_owned();

        let item = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .w_full()
                .px(px(8.))
                .py(px(7.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(color("--brand-500")).text_color(color("--white")))
                .text_size(px(14.))
                .line_height(px(18.))
                .font_weight(FontWeight(500.))
                .text_color(color("--interactive-text-default"))
                .child(label)
        };

        vec![
            item(
                "questify-tile-toggle-ignore",
                if ignored {
                    "Unmark as Ignored"
                } else {
                    "Mark as Ignored"
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.quests.menus.menu = None;
                if ignored {
                    remove_ignored(&qid_ignore);
                } else {
                    add_ignored(&qid_ignore);
                }
                cx.notify();
            }))
            .into_any_element(),
            item("questify-tile-copy-id", "Copy Quest ID")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.quests.menus.menu = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(qid_copy.clone()));
                    this.put_app_toast("Copied Quest ID.".to_owned(), true, cx);
                }))
                .into_any_element(),
            div()
                .my(px(4.))
                .h(px(1.))
                .bg(color("--border-subtle"))
                .into_any_element(),
        ]
    }

    /// Custom section on the Questify plugin card: live Quest Button preview, Status Order editor,
    /// Ignored Quests controls, and Fetch Quests action.
    pub(in crate::ui) fn questify_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = crate::plugins::with(read_ui_in).unwrap_or_default();
        let disabled = settings.hide.disable_quests_everything;
        let ignored_count = ignored_ids().len();
        let badge_rgb = settings.button_badge_color;
        let badge_bg = rgba(badge_rgb.to_rgba(0xff));
        let badge_fg = if badge_rgb.is_darkish(0.5) {
            color("--white")
        } else {
            rgba(0x0000_00ff)
        };
        let order = settings.quest_order.clone();
        let hidden = settings.hidden_statuses.clone();

        let status_rows: Vec<AnyElement> = order
            .iter()
            .enumerate()
            .map(|(idx, status)| {
                let status = *status;
                let is_hidden = hidden.contains(&status);
                let order_up = order.clone();
                let order_down = order.clone();
                let hidden_toggle = hidden.clone();
                let btn = |id: String, label: &'static str, active_btn: bool| {
                    div()
                        .id(SharedString::from(id))
                        .px(px(8.))
                        .h(px(26.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(color("--border-subtle"))
                        .bg(color(if active_btn {
                            "--control-primary-background-default"
                        } else {
                            "--control-secondary-background-default"
                        }))
                        .hover(|s| {
                            s.bg(color(if active_btn {
                                "--control-primary-background-hover"
                            } else {
                                "--control-secondary-background-hover"
                            }))
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .font_weight(FontWeight(600.))
                        .text_color(color(if active_btn {
                            "--control-primary-text-default"
                        } else {
                            "--control-secondary-text-default"
                        }))
                        .child(label)
                };
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(color("--background-base-lower"))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight(700.))
                                    .text_color(color("--text-muted"))
                                    .child(format!("{}.", idx + 1)),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight(600.))
                                    .text_color(color(if is_hidden {
                                        "--text-muted"
                                    } else {
                                        "--text-strong"
                                    }))
                                    .child(status.label()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                btn(format!("questify-order-up-{}", status.wire()), "Up", false)
                                    .when(!disabled && idx > 0, |el| {
                                        el.on_click(cx.listener(move |_, _, _, cx| {
                                            let next = move_status_in_order(&order_up, status, -1);
                                            let wire = format_quest_order(&next);
                                            crate::plugins::update(|st| {
                                                st.set_value(ID, "questOrder", &Value::from(wire));
                                            });
                                            cx.notify();
                                        }))
                                    }),
                            )
                            .child(
                                btn(
                                    format!("questify-order-down-{}", status.wire()),
                                    "Down",
                                    false,
                                )
                                .when(
                                    !disabled && idx + 1 < order.len(),
                                    |el| {
                                        el.on_click(cx.listener(move |_, _, _, cx| {
                                            let next = move_status_in_order(&order_down, status, 1);
                                            let wire = format_quest_order(&next);
                                            crate::plugins::update(|st| {
                                                st.set_value(ID, "questOrder", &Value::from(wire));
                                            });
                                            cx.notify();
                                        }))
                                    },
                                ),
                            )
                            .child(
                                btn(
                                    format!("questify-order-hide-{}", status.wire()),
                                    if is_hidden { "Hidden" } else { "Visible" },
                                    is_hidden,
                                )
                                .when(!disabled, |el| {
                                    el.on_click(cx.listener(move |_, _, _, cx| {
                                        let next = toggle_hidden_status(&hidden_toggle, status);
                                        let wire = format_hidden_statuses(&next);
                                        crate::plugins::update(|st| {
                                            st.set_value(
                                                ID,
                                                "hiddenQuestStatuses",
                                                &Value::from(wire),
                                            );
                                        });
                                        cx.notify();
                                    }))
                                }),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(disabled, |d| d.opacity(0.55))
            // Quest Button live preview
            .child(
                div()
                    .w_full()
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(color("--background-base-lower"))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight(600.))
                                    .text_color(color("--text-strong"))
                                    .child("Quest Button Preview"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(color("--text-muted"))
                                    .child(format!("Ignored Quests: {ignored_count}")),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .size(px(40.))
                            .rounded(px(12.))
                            .bg(color("--background-mod-subtle"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("home_quests", 22., "--text-default"))
                            .when(settings.button_indicator.shows_badge(), |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(-2.))
                                        .right(px(-2.))
                                        .min_w(px(16.))
                                        .h(px(16.))
                                        .px(px(4.))
                                        .rounded_full()
                                        .bg(badge_bg)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight(700.))
                                        .text_color(badge_fg)
                                        .child("3"),
                                )
                            }),
                    ),
            )
            // Status Order editor
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--text-strong"))
                            .child("Quest Status Order & Visibility"),
                    )
                    .children(status_rows),
            )
            // Quick actions row
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("questify-settings-fetch-now")
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(6.))
                            .bg(color("--control-secondary-background-default"))
                            .hover(|s| s.bg(color("--control-secondary-background-hover")))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--control-secondary-text-default"))
                            .child("Fetch Quests Now")
                            .when(!disabled, |el| {
                                el.on_click(cx.listener(|this, _, _, cx| {
                                    this.questify_fetch_quests_now(cx);
                                }))
                            }),
                    )
                    .child(
                        div()
                            .id("questify-settings-reset-ignored")
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(6.))
                            .bg(color("--control-secondary-background-default"))
                            .when(ignored_count == 0, |d| d.opacity(0.5))
                            .when(ignored_count > 0, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(color("--control-secondary-background-hover")))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        reset_ignored();
                                        cx.notify();
                                    }))
                            })
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--control-secondary-text-default"))
                            .child("Reset Ignored List"),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_state_returns_none_and_on_state_reads_defaults() {
        assert!(read_hide_in(&State::default()).is_none());
        assert!(read_ui_in(&State::default()).is_none());
        let mut st = State::default();
        st.set_enabled(ID, true);
        let ui = read_ui_in(&st).expect("enabled");
        assert_eq!(ui, UiSettings::default());
        st.set_value(ID, "disableOrbsAndQuestsBadges", &Value::Bool(true));
        let updated = read_hide_in(&st).expect("enabled");
        assert!(updated.hides_profile_badge("quest_completed"));
        assert!(updated.hides_profile_badge("orb_profile_badge"));
    }

    #[test]
    fn keyed_boolean_map_imports_quest_button_included_types() {
        let mut st = State::default();
        st.set_enabled(ID, true);
        st.set_value(
            ID,
            "questButtonIncludedTypes",
            &json!({ "WATCH_VIDEO": false, "4": true }),
        );
        let ui = read_ui_in(&st).expect("enabled");
        assert_eq!(
            ui.button_included_types.tasks.get("WATCH_VIDEO"),
            Some(&false)
        );
        assert_eq!(
            ui.button_included_types.tasks.get("PLAY_ON_DESKTOP"),
            Some(&true)
        );
        assert_eq!(ui.button_included_types.rewards.get(&4), Some(&true));
    }
}
