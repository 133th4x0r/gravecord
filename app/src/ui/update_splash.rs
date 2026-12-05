//! The official host's update splash (bootstrap `splash/index.html` and `index.css`, its markup and words from
//! `splashScreenPreload.js`, the window from `splashScreen.initSplash`): a 300 x 350 frameless window, centred, not
//! resizable, shown without taking focus (`showInactive`) and not at all when started minimized. The whole window
//! drags it (`-webkit-app-region: drag`). gravecord shows it while an update found at launch downloads and installs
//! (`updater::launch`); when the main window opens instead, the splash closes 100 ms after it, as `pageReady` does.
//!
//! Not as the official one: the 200 x 200 picture is `videos/connecting.webp`, a file of the official host that is not
//! bundled here. The slot shows the connecting screen's spinner (`crate::spinner`, the web client's `AppSpinner`, kept
//! from the CDN by an earlier session) when it is on disk, and stays empty otherwise. There is no `update-failure`
//! state with its retry countdown: a failed launch update opens the main window and leaves the update to the hourly
//! check. The status line has no `update-manually` layout (Linux only in the official host).

use super::SANS;
use crate::parity::Parity;
use crate::spinner::{self, Clip};
use crate::updater::launch::{Phase, Progress};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, FontWeight, IntoElement, MouseButton,
    Render, RenderImage, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div,
    img, prelude::*, px, rgb, rgba, size,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `windowConfig.width`.
pub const WIDTH: f32 = 300.;
/// `LOADING_WINDOW_HEIGHT` off macOS.
pub const HEIGHT: f32 = 350.;
/// `pageReady`: the splash closes this long after the main window is shown.
const CLOSE_AFTER_MAIN: Duration = Duration::from_millis(100);
/// How often the splash reads the launch's progress.
const POLL: Duration = Duration::from_millis(50);

/// `--account-grey`, the window and `#splash`.
const ACCOUNT_GREY: u32 = 0x282b30;
/// `--white`, `.splash-status`.
const WHITE: u32 = 0xffffff;
/// `--grey-3`, `.progress-bar .complete`.
const GREY_3: u32 = 0x737f8d;
/// `.progress-bar { background-color: rgba(255, 255, 255, 0.1) }`.
const BAR_TRACK: u32 = 0xffffff1a;

/// Laid out by Chromium from the official `index.css` and the preload's markup, at 300 x 350: the picture's line box
/// (the 200px picture on the baseline of the default 16px Times New Roman: 204px), and the status line
/// (`gg sans` 16px, `line-height: normal`: 21px). `.splash-inner` is then 200 x 243 at (50, 48.5).
const IMAGE_LINE: f32 = 204.;
const STATUS_LINE: f32 = 21.;
/// `.splash-inner`'s width: the picture's, which every line of it is centred in.
const INNER_WIDTH: f32 = 200.;

/// `SPLASH_UPDATE_STATE`'s status with its numbers, as the host sends them for one download and one install.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// `checking-for-updates`.
    Checking,
    /// `downloading-updates`: update `current` of `total`, and the percent done when known.
    Downloading {
        current: u32,
        total: u32,
        progress: Option<f32>,
    },
    /// `installing-updates`.
    Installing { current: u32, total: u32 },
    /// `launching`.
    Launching,
}

impl Status {
    /// The splash's status for where the launch stands: one update, downloaded then installed.
    pub fn from_phase(phase: Phase) -> Self {
        match phase {
            Phase::Checking => Self::Checking,
            Phase::Downloading { done, total } => Self::Downloading {
                current: 1,
                total: 1,
                progress: Some(if total == 0 {
                    0.
                } else {
                    (done.min(total) as f64 * 100. / total as f64) as f32
                }),
            },
            Phase::Installing | Phase::Quit => Self::Installing {
                current: 1,
                total: 1,
            },
            Phase::Start => Self::Launching,
        }
    }

    /// `getStatusText`.
    pub fn text(&self) -> String {
        match *self {
            Self::Installing { current: 0, .. } => "Installing updates\u{2026}".to_owned(),
            Self::Installing { current, total } => {
                format!("Installing update {current} of {total}\u{2026}")
            }
            Self::Downloading { current: 0, .. } => "Downloading updates\u{2026}".to_owned(),
            Self::Downloading { current, total, .. } => {
                format!("Downloading update {current} of {total}\u{2026}")
            }
            Self::Launching => "Starting\u{2026}".to_owned(),
            Self::Checking => "Checking for updates\u{2026}".to_owned(),
        }
    }

    /// `getProgressRows` for a single update: one bar while a download reports its percent, else none (the
    /// `progress-placeholder` keeps its place).
    pub fn progress(&self) -> Option<f32> {
        match *self {
            Self::Downloading { progress, .. } => progress.map(|value| value.clamp(0., 100.)),
            _ => None,
        }
    }

    /// The states the capture preview names (`--update-splash <state>`).
    #[cfg_attr(not(feature = "capture"), allow(dead_code))]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "checking" => Self::Checking,
            "downloading" => Self::Downloading {
                current: 1,
                total: 1,
                progress: Some(42.),
            },
            "installing" => Self::Installing {
                current: 1,
                total: 1,
            },
            "launching" => Self::Launching,
            _ => return None,
        })
    }
}

pub struct UpdateSplash {
    status: Status,
    clip: Option<Arc<Clip>>,
    shown: Option<(usize, Arc<RenderImage>)>,
    started: Instant,
}

impl UpdateSplash {
    fn new(status: Status) -> Self {
        Self {
            status,
            clip: None,
            shown: None,
            started: Instant::now(),
        }
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        if self.status != status {
            self.status = status;
            cx.notify();
        }
    }

    /// The spinner's frame for now, made into a picture when it changes; the one before is released.
    fn frame(&mut self, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        let clip = self.clip.clone()?;
        let at = (self.started.elapsed().as_secs_f32() * spinner::FPS) as usize
            % clip.frames.len().max(1);
        if let Some((shown, image)) = &self.shown
            && *shown == at
        {
            return Some(image.clone());
        }
        let buffer = image::RgbaImage::from_raw(clip.width, clip.height, clip.bgra(at))?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some((_, old)) = self.shown.replace((at, image.clone())) {
            cx.drop_image(old, Some(window));
        }
        Some(image)
    }
}

impl Render for UpdateSplash {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame(window, cx);
        if frame.is_some() {
            window.request_animation_frame();
        }
        let progress: AnyElement = match self.status.progress() {
            // `.progress`: the 180 x 8 bar, centred, 10px below the status.
            Some(percent) => div()
                .parity("update-splash-progress")
                .w_full()
                .mt(px(10.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .parity("update-splash-progress-bar")
                        .w(px(180.))
                        .h(px(8.))
                        .rounded(px(4.))
                        .bg(rgba(BAR_TRACK))
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(percent / 100.))
                                .rounded(px(4.))
                                .bg(rgb(GREY_3))
                                .shadow(vec![
                                    gpui::BoxShadow {
                                        color: gpui::rgba(0x0000001a).into(),
                                        offset: gpui::point(px(0.), px(2.)),
                                        blur_radius: px(4.),
                                        spread_radius: px(0.),
                                        inset: false,
                                    },
                                    gpui::BoxShadow {
                                        color: gpui::rgba(0xffffff1a).into(),
                                        offset: gpui::point(px(0.), px(1.)),
                                        blur_radius: px(0.),
                                        spread_radius: px(0.),
                                        inset: true,
                                    },
                                ]),
                        ),
                )
                .into_any_element(),
            // `.progress-placeholder`: 8px tall, 10px below the status.
            None => div()
                .parity("update-splash-placeholder")
                .w_full()
                .mt(px(10.))
                .h(px(8.))
                .into_any_element(),
        };
        div()
            .parity("update-splash")
            .size_full()
            .bg(rgb(ACCOUNT_GREY))
            .flex()
            .items_center()
            .justify_center()
            .pb(px(10.))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(
                div()
                    .parity("update-splash-inner")
                    .w(px(INNER_WIDTH))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .parity("update-splash-image")
                            .size(px(200.))
                            .flex_none()
                            .children(frame.map(|frame| img(frame).size(px(200.)))),
                    )
                    // The rest of the picture's line box, below its baseline.
                    .child(div().h(px(IMAGE_LINE - 200.)).flex_none())
                    .child(
                        // `.splash-text { position: relative; top: -30px }`.
                        div()
                            .relative()
                            .top(px(-30.))
                            .w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .parity("update-splash-status")
                                    .w_full()
                                    .h(px(STATUS_LINE))
                                    .font_family(SANS)
                                    .text_size(px(16.))
                                    .line_height(px(STATUS_LINE))
                                    .font_weight(FontWeight(500.))
                                    .font_features(super::voice_message::tnum())
                                    .text_color(rgb(WHITE))
                                    .text_center()
                                    .whitespace_nowrap()
                                    .child(self.status.text()),
                            )
                            .child(progress),
                    ),
            )
    }
}

/// Opens the splash in `status`. Fonts join before its first paint.
fn open(
    cx: &mut App,
    status: Status,
    show: bool,
    fonts: &RefCell<Option<std::thread::JoinHandle<anyhow::Result<()>>>>,
    spinner_clip: bool,
) -> Option<WindowHandle<UpdateSplash>> {
    let bounds = Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                // `<title>Discord Updater</title>`, with the app's name.
                title: Some("gravecord Updater".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            focus: false,
            show,
            is_resizable: false,
            app_id: Some("gravecord".into()),
            ..Default::default()
        },
        |_, cx| {
            crate::join_fonts(fonts);
            cx.new(|_| UpdateSplash::new(status))
        },
    );
    let window = match opened {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the update splash did not open");
            return None;
        }
    };
    if spinner_clip {
        let task = cx
            .background_executor()
            .spawn(async { spinner::load_cached() });
        cx.spawn(async move |cx| {
            if let Some(clip) = task.await {
                let clip = Arc::new(clip);
                let _ = window.update(cx, |view, _, cx| {
                    view.clip = Some(clip);
                    cx.notify();
                });
            }
        })
        .detach();
    }
    Some(window)
}

/// Shows the splash while the launch update runs: quits once the setup is started, or opens the main window
/// (`open_main`) when there is nothing to install after all, closing the splash after it.
pub(crate) fn run(
    cx: &mut App,
    progress: Arc<Progress>,
    show: bool,
    fonts: &RefCell<Option<std::thread::JoinHandle<anyhow::Result<()>>>>,
    restore: crate::RestoreTarget,
    open_main: Box<dyn FnOnce(&mut App)>,
) {
    let Some(window) = open(cx, Status::from_phase(progress.phase()), show, fonts, true) else {
        // No splash: the update goes on without one.
        wait_without_window(cx, progress, open_main);
        return;
    };
    *restore.borrow_mut() = Some((window.into(), None));
    // Closing the splash before the main window opens ends the app, as the official `closed` handler does.
    let launched = Rc::new(Cell::new(false));
    let closed_before = launched.clone();
    let splash_id = window.window_id();
    cx.on_window_closed(move |cx, closed| {
        if closed == splash_id && !closed_before.get() {
            cx.quit();
        }
    })
    .detach();
    let mut open_main = Some(open_main);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            let phase = progress.phase();
            let _ = window.update(cx, |view, _, cx| {
                view.set_status(Status::from_phase(phase), cx)
            });
            match phase {
                Phase::Start => {
                    launched.set(true);
                    if let Some(open_main) = open_main.take() {
                        cx.update(open_main);
                    }
                    cx.background_executor().timer(CLOSE_AFTER_MAIN).await;
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                    break;
                }
                Phase::Quit => {
                    cx.update(|cx| cx.quit());
                    break;
                }
                Phase::Checking | Phase::Downloading { .. } | Phase::Installing => {}
            }
        }
    })
    .detach();
}

/// The launch update without a splash window (it could not open): the same ending.
fn wait_without_window(
    cx: &mut App,
    progress: Arc<Progress>,
    open_main: Box<dyn FnOnce(&mut App)>,
) {
    let mut open_main = Some(open_main);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            match progress.phase() {
                Phase::Start => {
                    if let Some(open_main) = open_main.take() {
                        cx.update(open_main);
                    }
                    break;
                }
                Phase::Quit => {
                    cx.update(|cx| cx.quit());
                    break;
                }
                _ => {}
            }
        }
    })
    .detach();
}

/// `--update-splash <state>`: the state a capture preview shows.
#[cfg(feature = "capture")]
pub(crate) fn preview_status(args: impl Iterator<Item = String>) -> Option<Status> {
    let args: Vec<String> = args.collect();
    let at = args.iter().position(|arg| arg == "--update-splash")?;
    Status::named(args.get(at + 1)?)
}

/// Shows the splash in `status` with no updater behind it, and with `--capture <png>` saves it and quits.
#[cfg(feature = "capture")]
pub(crate) fn preview(
    cx: &mut App,
    status: Status,
    capture: Option<(std::path::PathBuf, u64)>,
    fonts: &RefCell<Option<std::thread::JoinHandle<anyhow::Result<()>>>>,
) {
    let Some(window) = open(cx, status, true, fonts, false) else {
        cx.quit();
        return;
    };
    let Some((path, settle_ms)) = capture else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(settle_ms))
            .await;
        cx.update(|cx| {
            crate::write_capture(cx, window.into(), &path);
            cx.quit();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_uses_the_hosts_words() {
        assert_eq!(Status::Checking.text(), "Checking for updates\u{2026}");
        assert_eq!(Status::Launching.text(), "Starting\u{2026}");
        let downloading = Status::Downloading {
            current: 1,
            total: 1,
            progress: None,
        };
        assert_eq!(downloading.text(), "Downloading update 1 of 1\u{2026}");
        let first = Status::Downloading {
            current: 0,
            total: 2,
            progress: None,
        };
        assert_eq!(first.text(), "Downloading updates\u{2026}");
        assert_eq!(
            Status::Installing {
                current: 1,
                total: 1
            }
            .text(),
            "Installing update 1 of 1\u{2026}"
        );
        assert_eq!(
            Status::Installing {
                current: 0,
                total: 1
            }
            .text(),
            "Installing updates\u{2026}"
        );
    }

    #[test]
    fn the_launchs_phases_map_to_the_splash_states_with_a_bar_only_while_downloading() {
        assert_eq!(Status::from_phase(Phase::Checking), Status::Checking);
        let half = Status::from_phase(Phase::Downloading {
            done: 50,
            total: 200,
        });
        assert_eq!(half.progress(), Some(25.));
        assert_eq!(half.text(), "Downloading update 1 of 1\u{2026}");
        assert_eq!(
            Status::from_phase(Phase::Downloading { done: 9, total: 0 }).progress(),
            Some(0.)
        );
        for phase in [Phase::Installing, Phase::Quit] {
            let status = Status::from_phase(phase);
            assert_eq!(status.text(), "Installing update 1 of 1\u{2026}");
            assert_eq!(status.progress(), None);
        }
        assert_eq!(Status::from_phase(Phase::Start), Status::Launching);
        assert_eq!(Status::Checking.progress(), None);
    }
}
