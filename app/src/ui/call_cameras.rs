//! The cameras of the call over the focused tile in Full Screen, ours last, shown while the strip of members (which has
//! them too) is away. They are dragged together and dock at a corner as the picture-in-picture window does
//! (`video_pip.rs`), and the corner is kept.

use super::Root;
use super::video_pip::{
    BOTTOM, Corner, Drag, PIP_DOCK_SPRING, PIP_DRAG_SPRING, TOP, docked, settle,
};
use gpui::{AnyElement, Context, IntoElement, MouseButton, deferred, div, prelude::*, px};

/// Where the corner is kept.
const STORE: &str = "CallCamerasOverlay";
const GAP: f32 = 8.;
const NARROWEST: f32 = 195.;
const WIDEST: f32 = 320.;

/// The overlay's state between frames.
#[derive(Default)]
pub(super) struct CallCameras {
    /// Read from storage the first time.
    corner: Option<Corner>,
    drag: Option<Drag>,
    /// Last drawn top left corner, so a press while it still moves does not make it jump.
    drawn_at: std::cell::Cell<Option<(f32, f32)>>,
}

/// The cameras in columns: how many are drawn, how many to a column, and the size of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub(super) shown: usize,
    rows: usize,
    pub(super) tile: (f32, f32),
}

impl Layout {
    /// `count` cameras in a view of `max`: 16:9, a quarter of the view wide at most, smaller to fit one column between
    /// the header and the call bar, then in more columns, which take no more than half of the view.
    pub(super) fn new(count: usize, max: (f32, f32)) -> Self {
        let count = count.max(1);
        let room = max.1 - TOP - BOTTOM;
        let fits = ((room + GAP) / count as f32 - GAP) * 16. / 9.;
        let widest = (max.0 / 4.).clamp(NARROWEST, WIDEST);
        let width = fits.clamp(NARROWEST, widest).floor();
        let height = (width * 9. / 16.).floor();
        let rows = (((room + GAP) / (height + GAP)) as usize).max(1);
        let columns = (((max.0 / 2. + GAP) / (width + GAP)) as usize).max(1);
        let shown = count.min(rows * columns);
        Self {
            shown,
            rows: rows.min(shown),
            tile: (width, height),
        }
    }

    fn size(&self) -> (f32, f32) {
        let columns = self.shown.div_ceil(self.rows) as f32;
        let rows = self.rows as f32;
        (
            columns * (self.tile.0 + GAP) - GAP,
            rows * (self.tile.1 + GAP) - GAP,
        )
    }
}

fn point(at: gpui::Point<gpui::Pixels>) -> (f32, f32) {
    (f32::from(at.x), f32::from(at.y))
}

impl Root {
    fn call_cameras_corner(&self) -> Corner {
        self.call_cameras.corner.unwrap_or_else(|| {
            crate::storage::get(STORE)
                .and_then(|stored| Corner::from_wire(stored["position"].as_str()?))
                // The zoom controls of a stream and their minimap are at the bottom right.
                .unwrap_or(Corner::BottomLeft)
        })
    }

    fn call_cameras_drag_to(
        &mut self,
        pointer: (f32, f32),
        size: (f32, f32),
        max: (f32, f32),
    ) -> bool {
        self.call_cameras
            .drag
            .as_mut()
            .is_some_and(|drag| drag.follow(pointer, size, max))
    }

    fn call_cameras_release(&mut self, pointer: (f32, f32), max: (f32, f32)) {
        if let Some(drag) = self.call_cameras.drag.take()
            && drag.dragging
        {
            let corner = settle(pointer, drag.velocity, max);
            self.call_cameras.corner = Some(corner);
            crate::storage::set(STORE, serde_json::json!({ "position": corner.wire() }));
        }
    }

    /// `tiles`, laid out as `layout`, over a call view of `max`, which starts at the window's own corner.
    pub(super) fn call_cameras_layer(
        &self,
        tiles: Vec<AnyElement>,
        layout: Layout,
        max: (f32, f32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = layout.size();
        let docked_at = docked(self.call_cameras_corner(), size, max);
        let dragging = self.call_cameras.drag.filter(|drag| drag.dragging);
        let (target, spring) = match dragging {
            Some(drag) => (drag.at, PIP_DRAG_SPRING),
            None => (docked_at, PIP_DOCK_SPRING),
        };
        let x = super::motion::spring_from(
            super::motion::key("call-cameras:x"),
            docked_at.0,
            target.0,
            spring,
        );
        let y = super::motion::spring_from(
            super::motion::key("call-cameras:y"),
            docked_at.1,
            target.1,
            spring,
        );
        self.call_cameras.drawn_at.set(Some((x, y)));
        // Over the whole call while it is dragged: the pointer stays with it over the bar, and the release is no click
        // on a tile.
        let catcher = dragging.map(|_| {
            deferred(
                div()
                    .id("call-cameras-dragging")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .cursor(gpui::CursorStyle::PointingHand)
                    .on_mouse_move(
                        cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                            if event.dragging() {
                                this.call_cameras_drag_to(point(event.position), size, max);
                            } else {
                                // The button was let go where nothing here heard it.
                                this.call_cameras_release(point(event.position), max);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                            this.call_cameras_release(point(event.position), max);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                            this.call_cameras_release(point(event.position), max);
                            cx.notify();
                        }),
                    ),
            )
            .with_priority(1)
        });
        div()
            .absolute()
            .inset_0()
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    // A fast first move can already be outside the tile.
                    if event.dragging()
                        && this.call_cameras_drag_to(point(event.position), size, max)
                    {
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .id("call-cameras")
                    // The tile under it takes neither its clicks nor its wheel.
                    .occlude()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(size.0))
                    .h(px(size.1))
                    .flex()
                    .flex_col()
                    .flex_wrap()
                    .gap(px(GAP))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                            let at = this.call_cameras.drawn_at.get().unwrap_or(docked_at);
                            this.call_cameras.drag = Some(Drag::new(point(event.position), at));
                        }),
                    )
                    .on_mouse_move(
                        cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                            // The call under it does not hear the pointer here.
                            this.voice_view_moved(cx);
                            if event.dragging()
                                && this.call_cameras_drag_to(point(event.position), size, max)
                            {
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                            this.call_cameras_release(point(event.position), max);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                            this.call_cameras_release(point(event.position), max);
                            cx.notify();
                        }),
                    )
                    .children(tiles.into_iter().map(|tile| {
                        div()
                            .flex_none()
                            .rounded(px(8.))
                            .shadow(vec![super::shadow_high()])
                            .child(tile)
                    })),
            )
            .children(catcher)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_cameras_stand_in_one_column() {
        let max = (1920., 1080.);
        let one = Layout::new(1, max);
        assert_eq!((one.shown, one.tile), (1, (320., 180.)));
        assert_eq!(one.size(), (320., 180.));
        assert_eq!(Layout::new(3, max).size(), (320., 3. * 188. - 8.));
        assert_eq!(Layout::new(1, (600., 500.)).tile, (195., 109.));
    }

    #[test]
    fn many_cameras_stay_between_the_header_and_the_bar() {
        let max = (1920., 1080.);
        for count in 1..=25 {
            let layout = Layout::new(count, max);
            let (width, height) = layout.size();
            assert_eq!(layout.shown, count.min(28));
            assert!(height <= max.1 - TOP - BOTTOM, "{count}: {height}");
            assert!(width <= max.0 / 2., "{count}: {width}");
        }
    }

    #[test]
    fn a_press_drags_only_past_three_pixels() {
        let (size, max) = ((320., 180.), (1920., 1080.));
        let mut drag = Drag::new((100., 100.), (80., 80.));
        assert!(!drag.follow((102., 102.), size, max));
        assert!(drag.follow((110., 100.), size, max));
        assert_eq!(drag.at, (90., 80.));
    }
}
