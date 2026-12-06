//! What the client lets go of when its windows leave the user's sight or the system runs short of memory, by the
//! official client's release table: each kind of held media is released for some reasons, either only what no window
//! draws or all of it. After the releases that follow the window being hidden, and after a critical one, every window is
//! drawn again, so no frame refers to something released. The heaps' free pages then go back to the system at once
//! (`heap_trim`).
//!
//! Kinds of the official table with no counterpart here are listed with what stands in for them, if anything: local
//! clips, chat placeholders and text previews have none; frame buffers and GPU frames belong to the renderer, whose
//! atlas tiles go with the decoded pictures they hold.

use super::Root;
use gpui::{App, Context, Entity, WeakEntity, Window, WindowVisibility};
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Why the caches are released, in the official order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// No window of the client is focused.
    Unfocused,
    /// The main window was minimised or hidden to the tray.
    Hidden,
    /// Still hidden [`HIDDEN_PURGE_AFTER`] after it was hidden.
    HiddenAgain,
    /// The system suspends while the window is shown or hidden. Not watched yet.
    SuspendShown,
    SuspendHidden,
    /// Under 10 % of physical memory available (`memory_pressure`).
    Moderate,
    /// Under 5 %.
    Critical,
}

/// How much of a kind goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// What no window draws.
    NotDrawn,
    /// Everything; what is on screen is made again when drawn.
    All,
}

/// The kinds of held media of the official release table, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    DecodedImages,
    SpriteComposites,
    KeptAnimationLoops,
    AnimationFiles,
    LocalClips,
    ChatPlaceholders,
    TextPreviews,
    FrameBuffers,
    GpuFrames,
}

use Mode::{All, NotDrawn};
use Reason::*;

/// The official table: for each kind, the reasons it is released for and how much.
const TABLE: [(Stage, &[(Reason, Mode)]); 9] = [
    (
        Stage::DecodedImages,
        &[
            (Unfocused, NotDrawn),
            (Hidden, NotDrawn),
            (SuspendShown, NotDrawn),
            (SuspendHidden, All),
            (Moderate, NotDrawn),
            (Critical, All),
        ],
    ),
    (
        Stage::SpriteComposites,
        &[
            (Hidden, All),
            (HiddenAgain, All),
            (SuspendHidden, All),
            (Critical, All),
        ],
    ),
    (
        Stage::KeptAnimationLoops,
        &[(Moderate, All), (Critical, All)],
    ),
    (
        Stage::AnimationFiles,
        &[
            (Unfocused, NotDrawn),
            (Hidden, NotDrawn),
            (HiddenAgain, NotDrawn),
            (SuspendShown, NotDrawn),
            (SuspendHidden, NotDrawn),
            (Critical, NotDrawn),
        ],
    ),
    (
        Stage::LocalClips,
        &[
            (Unfocused, All),
            (Hidden, All),
            (HiddenAgain, All),
            (Moderate, All),
            (Critical, All),
        ],
    ),
    (
        Stage::ChatPlaceholders,
        &[
            (Hidden, All),
            (HiddenAgain, All),
            (SuspendHidden, All),
            (Critical, All),
        ],
    ),
    (
        Stage::TextPreviews,
        &[(SuspendHidden, All), (Critical, All)],
    ),
    (
        Stage::FrameBuffers,
        &[
            (Unfocused, All),
            (Hidden, All),
            (HiddenAgain, All),
            (Critical, All),
        ],
    ),
    (
        Stage::GpuFrames,
        &[
            (Unfocused, NotDrawn),
            (Hidden, NotDrawn),
            (HiddenAgain, NotDrawn),
        ],
    ),
];

/// The kinds released for `reason`, with how much of each, in table order.
pub(crate) fn stages(reason: Reason) -> impl Iterator<Item = (Stage, Mode)> {
    TABLE.iter().filter_map(move |(stage, cells)| {
        cells
            .iter()
            .find(|(cell, _)| *cell == reason)
            .map(|(_, mode)| (*stage, *mode))
    })
}

/// Whether every window is drawn again after the release.
pub(crate) fn redraws(reason: Reason) -> bool {
    matches!(reason, Hidden | HiddenAgain | SuspendHidden | Critical)
}

/// Whether the stores that are fetched again on their own are trimmed too: once the window stayed hidden, and under
/// memory pressure.
pub(super) fn trims_stores(reason: Reason) -> bool {
    matches!(reason, HiddenAgain | Moderate | Critical)
}

/// Grace delay before a hidden window trims GPUI buffers and detaches its hidden swap chain.
/// Quick minimize/restore cycles cancel this cleanly; sustained hides still release GPU memory.
pub(super) const HIDDEN_DETACH_AFTER: Duration = Duration::from_secs(10);

/// A window still hidden this long after it was hidden is released again (`HiddenAgain`), its stores with it.
const HIDDEN_PURGE_AFTER: Duration = Duration::from_secs(300);
/// Shorter delay before `HiddenAgain` while a detected game is running (`30 s`).
const HIDDEN_PURGE_GAME_AFTER: Duration = Duration::from_secs(30);

/// Whether `reason` immediately releases prepared Lottie ASTs.
/// `Unfocused` defers to `lottie`'s own 10 s idle timer to avoid re-parse stutters on quick focus changes
/// or while visible `AlwaysAnimate` stickers play.
pub(super) fn releases_prepared_lottie(reason: Reason) -> bool {
    matches!(
        reason,
        Hidden | HiddenAgain | SuspendShown | SuspendHidden | Critical
    )
}

/// Whether `reason` trims GPUI layout/GPU buffers immediately. `Unfocused` relies on `memory_trim`'s
/// periodic quiet-idle loop, and `Hidden` schedules trimming after [`HIDDEN_DETACH_AFTER`].
pub(super) fn trims_gpui_immediately(reason: Reason) -> bool {
    matches!(
        reason,
        HiddenAgain | SuspendShown | SuspendHidden | Moderate | Critical
    )
}

/// Whether a scheduled hidden trim/detach task for `scheduled_hide` should still execute.
pub(super) fn should_run_hidden_detach(
    scheduled_hide: u64,
    current_hide: u64,
    shown: bool,
) -> bool {
    current_hide == scheduled_hide && !shown
}

/// Delay before a hidden window executes `HiddenAgain`.
pub(crate) fn hidden_purge_after(game_mode_active: bool) -> Duration {
    if game_mode_active {
        HIDDEN_PURGE_GAME_AFTER
    } else {
        HIDDEN_PURGE_AFTER
    }
}

pub(super) fn remaining_hidden_purge(
    hidden_at: Option<Instant>,
    now: Instant,
    game_mode_active: bool,
) -> Option<Duration> {
    let target = hidden_purge_after(game_mode_active);
    let elapsed = now.saturating_duration_since(hidden_at?);
    Some(target.saturating_sub(elapsed))
}

/// Whether `SpriteComposites` (nameplates and member avatar composites) are dropped for `reason`.
/// Immediate `Hidden` is kept intact so quick Alt-Tab never flashes uncomposed rows; sustained hides
/// (`HiddenAgain`) and `Critical` pressure release them and rebuild seamlessly on restore.
pub(crate) fn releases_sprite_composites(reason: Reason) -> bool {
    matches!(reason, HiddenAgain | Critical)
}

thread_local! {
    /// Counts the main window's hides, so a purge timer from an earlier hide does nothing.
    static HIDES: Cell<u64> = const { Cell::new(0) };
    /// The main window is shown: neither minimised nor hidden to the tray.
    static SHOWN: Cell<bool> = const { Cell::new(true) };
    /// When the main window entered `WindowVisibility::Hidden`, cleared when shown again.
    static HIDDEN_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Latest `HIDES` generation for which `HiddenAgain` already executed, preventing duplicate purges.
    static PURGED_HIDE: Cell<u64> = const { Cell::new(0) };
}

fn schedule_hidden_purge(weak: WeakEntity<Root>, hide: u64, delay: Duration, cx: &mut App) {
    if delay.is_zero() {
        cx.defer(move |cx| {
            if HIDES.get() != hide || PURGED_HIDE.get() == hide {
                return;
            }
            PURGED_HIDE.set(hide);
            let _ = weak.update(cx, |root, cx| root.release_memory(HiddenAgain, cx));
        });
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        if HIDES.get() != hide || PURGED_HIDE.get() == hide {
            return;
        }
        PURGED_HIDE.set(hide);
        let _ = weak.update(cx, |root, cx| root.release_memory(HiddenAgain, cx));
    })
    .detach();
}

fn detach_hidden_swap_chains(cx: &mut App) {
    // Spawn onto the next foreground turn so no window is mid-`update_window_erased`.
    cx.spawn(async move |cx| {
        cx.update(|cx| {
            for handle in cx.windows() {
                let _ = handle.update(cx, |_, window, _| window.release_hidden_swap_chain());
            }
            crate::heap_trim::wake();
        });
    })
    .detach();
}

fn schedule_hidden_trim_and_detach(hide: u64, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(HIDDEN_DETACH_AFTER).await;
        cx.update(|cx| {
            if !should_run_hidden_detach(hide, HIDES.get(), SHOWN.get()) {
                return;
            }
            super::memory_trim::trim_gpui_buffers(cx);
            for handle in cx.windows() {
                let _ = handle.update(cx, |_, window, _| window.release_hidden_swap_chain());
            }
            crate::heap_trim::wake();
        });
    })
    .detach();
}

/// No window of the client is focused.
pub(crate) fn client_unfocused(cx: &gpui::App) -> bool {
    super::voice_video::client_unfocused(cx)
}

/// Whether the releases run (a perf run can measure without them: `GRAVECORD_PERF_LEGACY=release`).
fn enabled() -> bool {
    #[cfg(feature = "capture")]
    if crate::perf::legacy("release") {
        return false;
    }
    true
}

/// Whether restoring from `Hidden` needs an explicit redraw (including unfocused `SW_SHOWNOACTIVATE`).
pub(super) fn should_notify_on_visibility(was_shown: bool, visibility: WindowVisibility) -> bool {
    !was_shown && visibility != WindowVisibility::Hidden
}

/// Releases on the main window's events: when no window of the client is focused any more, when the main window is
/// hidden and again when it stays hidden.
pub(crate) fn watch_window(root: &Entity<Root>, window: &mut Window) {
    let weak = root.downgrade();
    window
        .observe_window_visibility(move |visibility, _, cx| {
            let Some(root) = weak.upgrade() else {
                return;
            };
            let hide = HIDES.get() + 1;
            HIDES.set(hide);
            let visible = visibility != WindowVisibility::Hidden;
            super::motion::set_window_visible(visible);
            let was_shown = SHOWN.replace(visible);
            root.update(cx, |root, cx| {
                root.update_power_mode(cx);
                if should_notify_on_visibility(was_shown, visibility) {
                    cx.notify();
                }
            });
            if visible {
                HIDDEN_AT.set(None);
                return;
            }
            HIDDEN_AT.set(Some(Instant::now()));
            let game_running = root.update(cx, |root, cx| {
                root.release_memory(Hidden, cx);
                root.game_mode_active()
            });
            schedule_hidden_purge(
                root.downgrade(),
                hide,
                hidden_purge_after(game_running),
                cx,
            );
        })
        .detach();
}

/// Releases by the system's memory pressure (`memory_pressure`), in the main view `root_of` gives at the time. Started
/// once for the process.
pub(crate) fn watch_pressure(
    root_of: impl Fn(&App) -> Option<Entity<Root>> + 'static,
    cx: &mut App,
) {
    if !enabled() {
        return;
    }
    // A perf run on a busy machine can measure without the system's pressure: `GRAVECORD_PERF_LEGACY=pressure`.
    #[cfg(feature = "capture")]
    if crate::perf::legacy("pressure") {
        return;
    }
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut levels = crate::memory_pressure::start();
    cx.spawn(async move |cx| {
        while let Some(level) = levels.recv().await {
            let reason = match level {
                crate::memory_pressure::Level::Moderate => Moderate,
                crate::memory_pressure::Level::Critical => Critical,
                crate::memory_pressure::Level::Normal => continue,
            };
            cx.update(|cx| {
                if let Some(root) = root_of(cx) {
                    root.update(cx, |root, cx| root.release_memory(reason, cx));
                }
            });
        }
    })
    .detach();
}

impl Root {
    /// Releases what `reason` releases, then gives the heaps' free pages back.
    pub(crate) fn release_memory(&mut self, reason: Reason, cx: &mut Context<Self>) {
        if !enabled() {
            return;
        }
        tracing::debug!(?reason, "memory release");
        // Snapshot on-screen source image ids before `release_all` / sprite-composite drops clear active tables, so
        // `trim_memory_under_pressure` keeps currently visible encoded assets pinned while still freeing decoded pixels.
        let pre_release_protected = if trims_stores(reason) {
            super::image_cache::sync_painted();
            self.protected_image_ids()
        } else {
            std::collections::HashSet::new()
        };
        for (stage, mode) in stages(reason) {
            match (stage, mode) {
                // Losing focus arms the background sweep, which lets go of pictures not drawn once they were off
                // screen for its background idle time, rather than at the moment focus moves elsewhere.
                (Stage::DecodedImages, NotDrawn) if reason == Unfocused => {
                    super::image_cache::start(cx);
                }
                // The first frames GIF picker tiles keep while scrolled out of view are decoded pictures no window
                // draws.
                (Stage::DecodedImages, NotDrawn) => {
                    super::image_cache::release_not_drawn(cx);
                    self.release_off_screen_posters(cx);
                }
                (Stage::DecodedImages, All) => {
                    super::image_cache::release_all(cx);
                    self.release_off_screen_posters(cx);
                }
                // The composites of animated avatars, decorations and nameplates. Immediate `Hidden` keeps them warm so
                // quick Alt-Tab never flashes uncomposed rows; sustained hides (`HiddenAgain`) and `Critical` release
                // them while source bytes remain pinned in `Root::images` and animations re-download cleanly on restore.
                (Stage::SpriteComposites, _) => {
                    if releases_sprite_composites(reason) {
                        self.release_nameplates(cx);
                        self.release_member_avatars(cx);
                    }
                }
                (Stage::KeptAnimationLoops, _) => self.release_kept_loops(cx),
                (Stage::AnimationFiles, _) => {
                    super::lottie_icon::release_unused(cx);
                    if releases_prepared_lottie(reason) {
                        crate::lottie::release_prepared();
                    }
                    let now = std::time::Instant::now();
                    self.sticker_ui.player.borrow_mut().trim_idle(now);
                    self.profile_effects.borrow_mut().trim_idle(now);
                }
                (
                    Stage::LocalClips
                    | Stage::ChatPlaceholders
                    | Stage::TextPreviews
                    | Stage::FrameBuffers
                    | Stage::GpuFrames,
                    _,
                ) => {}
            }
        }
        if trims_stores(reason) {
            self.trim_memory_under_pressure(&pre_release_protected, cx);
        } else if reason == Hidden {
            super::image_cache::sync_painted();
            let protected = self.protected_image_ids();
            let tracked = super::image_cache::tracked_ids();
            self.evict_closed_surface_encoded(
                super::image_retry::now_ms(),
                0,
                &protected,
                &tracked,
            );
            let gone = self.images.take_gone_ids();
            if !gone.is_empty() {
                super::image_cache::forget_unpainted(&gone, cx);
            }
            self.images.shrink_sparse();
            super::image_retry::shrink_set_if_sparse(&mut self.requested);
        }
        if matches!(reason, Hidden | HiddenAgain | Moderate | Critical) {
            self.clear_go_live_thumbnails(cx);
            self.release_idle_paused_videos(true, cx);
            dc_media::trim_scratch();
        }
        let redraw = redraws(reason);
        let trim_now = trims_gpui_immediately(reason);
        let detach_now = reason == HiddenAgain;
        let schedule_hidden_detach = reason == Hidden;
        let hide = HIDES.get();
        // After the pictures released above have left the atlas (their drops are deferred too).
        cx.defer(move |cx| {
            if redraw {
                cx.refresh_windows();
            }
            if trim_now {
                super::memory_trim::trim_gpui_buffers(cx);
            }
            if detach_now {
                detach_hidden_swap_chains(cx);
            } else if schedule_hidden_detach {
                schedule_hidden_trim_and_detach(hide, cx);
            }
            crate::heap_trim::wake();
        });
    }

    /// Whether at least one detected game is currently running.
    pub(crate) fn game_mode_active(&self) -> bool {
        !self.detect.store.running_games().is_empty()
    }

    /// Shortens an active hidden-purge timer to [`HIDDEN_PURGE_GAME_AFTER`] when a game launches while hidden.
    pub(crate) fn on_game_mode_changed(&mut self, playing: bool, cx: &mut Context<Self>) {
        if !playing || SHOWN.get() || !enabled() {
            return;
        }
        let hide = HIDES.get();
        if PURGED_HIDE.get() == hide {
            return;
        }
        let Some(remaining) = remaining_hidden_purge(HIDDEN_AT.get(), Instant::now(), true) else {
            return;
        };
        schedule_hidden_purge(self.weak.clone(), hide, remaining, cx);
    }

    /// EcoQoS, priority class, and per-thread media policy while the client is in the background (`crate::power`).
    pub(crate) fn update_power_mode(&self, cx: &App) {
        let shown = SHOWN.get();
        let always_animate_shown = shown
            && super::plugin_hooks::always_animate_enabled()
            && !super::voice_video::is_fake_unfocused();
        let mode = power_mode(
            !client_unfocused(cx),
            always_animate_shown,
            self.call.is_some(),
            self.video_hub.borrow().media_playing(shown),
            dc_voice::voice_player::engine().status().playing,
            super::plugin_hooks::picture_in_picture::is_playing(),
            dc_clips::recorder().has_source(),
        );
        crate::power::apply(mode, cx);
    }
}

/// Power mode decision from window focus, visible `AlwaysAnimate` playback, active voice call, real-time media
/// playback (including `VoiceMessagesInBackground` and `PictureInPicture`), and active Clips recording.
fn power_mode(
    focused: bool,
    always_animate_shown: bool,
    voice_connected: bool,
    video_playing: bool,
    voice_message_playing: bool,
    pip_playing: bool,
    clips_recording: bool,
) -> crate::power::Mode {
    crate::power::mode(
        focused || always_animate_shown,
        voice_connected,
        video_playing || voice_message_playing || pip_playing || clips_recording,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moderate_frees_pictures_not_drawn_loops_and_clips() {
        let got: Vec<_> = stages(Moderate).collect();
        assert_eq!(
            got,
            vec![
                (Stage::DecodedImages, NotDrawn),
                (Stage::KeptAnimationLoops, All),
                (Stage::LocalClips, All),
            ]
        );
    }

    #[test]
    fn critical_frees_everything_but_gpu_frames() {
        let got: Vec<_> = stages(Critical).map(|(stage, _)| stage).collect();
        assert_eq!(got.len(), 8);
        assert!(!got.contains(&Stage::GpuFrames));
        assert!(stages(Critical).any(|cell| cell == (Stage::DecodedImages, All)));
    }

    #[test]
    fn unfocused_only_drops_what_is_not_drawn_among_pictures() {
        assert!(stages(Unfocused).any(|cell| cell == (Stage::DecodedImages, NotDrawn)));
        assert!(!stages(Unfocused).any(|(stage, _)| stage == Stage::SpriteComposites));
    }

    #[test]
    fn hidden_and_critical_redraw_unfocused_and_moderate_do_not() {
        assert!(redraws(Hidden));
        assert!(redraws(HiddenAgain));
        assert!(redraws(SuspendHidden));
        assert!(redraws(Critical));
        assert!(!redraws(Unfocused));
        assert!(!redraws(SuspendShown));
        assert!(!redraws(Moderate));
    }

    #[test]
    fn a_long_hide_and_pressure_trim_the_stores() {
        assert!(trims_stores(Moderate));
        assert!(trims_stores(Critical));
        assert!(trims_stores(HiddenAgain));
        assert!(!trims_stores(Hidden));
        assert!(!trims_stores(Unfocused));
    }

    #[test]
    fn restoring_from_hidden_requests_immediate_notify() {
        assert!(should_notify_on_visibility(false, WindowVisibility::Visible));
        assert!(!should_notify_on_visibility(false, WindowVisibility::Hidden));
        assert!(!should_notify_on_visibility(true, WindowVisibility::Visible));
        assert!(!should_notify_on_visibility(true, WindowVisibility::Hidden));
    }

    #[test]
    fn hidden_purge_uses_30s_delay_in_game_mode_and_300s_otherwise() {
        assert_eq!(hidden_purge_after(false), Duration::from_secs(300));
        assert_eq!(hidden_purge_after(true), Duration::from_secs(30));

        let hidden_at = Instant::now();
        assert_eq!(remaining_hidden_purge(None, hidden_at, true), None);
        assert_eq!(
            remaining_hidden_purge(Some(hidden_at), hidden_at + Duration::from_secs(10), true),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            remaining_hidden_purge(Some(hidden_at), hidden_at + Duration::from_secs(45), true),
            Some(Duration::ZERO)
        );
        assert_eq!(
            remaining_hidden_purge(Some(hidden_at), hidden_at + Duration::from_secs(45), false),
            Some(Duration::from_secs(255))
        );
    }

    #[test]
    fn sprite_composites_release_on_hidden_again_and_critical_only() {
        assert!(!releases_sprite_composites(Unfocused));
        assert!(!releases_sprite_composites(Hidden));
        assert!(releases_sprite_composites(HiddenAgain));
        assert!(!releases_sprite_composites(Moderate));
        assert!(releases_sprite_composites(Critical));
    }

    #[test]
    fn power_mode_covers_focus_idle_call_voice_messages_pip_and_clips() {
        use crate::power::Mode as PowerMode;

        // Focused always stays Full regardless of active call, media, or clip recording.
        assert_eq!(
            power_mode(true, false, false, false, false, false, false),
            PowerMode::Full
        );
        assert_eq!(
            power_mode(true, false, true, false, false, false, false),
            PowerMode::Full
        );
        assert_eq!(
            power_mode(true, false, false, true, true, true, true),
            PowerMode::Full
        );

        // Visible window with AlwaysAnimate stays Full even when unfocused.
        assert_eq!(
            power_mode(false, true, false, false, false, false, false),
            PowerMode::Full
        );

        // Background with nothing active (or hidden even with AlwaysAnimate ON) enters IdleBackground.
        assert_eq!(
            power_mode(false, false, false, false, false, false, false),
            PowerMode::IdleBackground
        );

        // Background with a voice call, active video, VoiceMessagesInBackground, PictureInPicture, or
        // standalone Clips recording uses BackgroundMedia (normal priority + per-thread opt-out).
        assert_eq!(
            power_mode(false, false, true, false, false, false, false),
            PowerMode::BackgroundMedia
        );
        assert_eq!(
            power_mode(false, false, false, true, false, false, false),
            PowerMode::BackgroundMedia
        );
        assert_eq!(
            power_mode(false, false, false, false, true, false, false),
            PowerMode::BackgroundMedia
        );
        assert_eq!(
            power_mode(false, false, false, false, false, true, false),
            PowerMode::BackgroundMedia
        );
        assert_eq!(
            power_mode(false, false, false, false, false, false, true),
            PowerMode::BackgroundMedia
        );
    }

    #[test]
    fn unfocused_defers_heavy_trims_and_hidden_uses_grace_delay() {
        assert!(!trims_gpui_immediately(Unfocused));
        assert!(!trims_gpui_immediately(Hidden));
        assert!(trims_gpui_immediately(HiddenAgain));
        assert!(trims_gpui_immediately(SuspendShown));
        assert!(trims_gpui_immediately(SuspendHidden));
        assert!(trims_gpui_immediately(Moderate));
        assert!(trims_gpui_immediately(Critical));

        assert!(!releases_prepared_lottie(Unfocused));
        assert!(releases_prepared_lottie(Hidden));
        assert!(releases_prepared_lottie(HiddenAgain));
        assert!(releases_prepared_lottie(SuspendShown));
        assert!(releases_prepared_lottie(SuspendHidden));
        assert!(releases_prepared_lottie(Critical));

        assert_eq!(HIDDEN_DETACH_AFTER, Duration::from_secs(10));
        assert!(should_run_hidden_detach(5, 5, false));
        // Restored before the grace timer fired: cancelled.
        assert!(!should_run_hidden_detach(5, 6, true));
        // Restored and hidden again before the first timer fired: superseded.
        assert!(!should_run_hidden_detach(5, 7, false));
        // Still reported shown for same generation: skipped.
        assert!(!should_run_hidden_detach(5, 5, true));
    }
}
