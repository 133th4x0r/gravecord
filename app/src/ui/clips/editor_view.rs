//! What the editor draws (stylesheets YPRx7I, wUYaqe, RHyl8o, wRblFq, 6t5fy-, XKaV_y, hNFXXu, NVxEwq, AH5XKr; modules
//! 423699 the timeline, 701266 and 657766 the panes).
use super::super::{Root, color, icon};
use super::editor::{
    CARD, Drag, Editor, HEADER, Layout, SIDEBAR, STRIP_HEIGHT, layout, thumb_cells,
};
use super::model;
use super::waveform;
use super::widgets::{self, Size};
use crate::parity::Parity;
use gpui::{
    AnyElement, Context, FontWeight, Image, ObjectFit, PathBuilder, SharedString, Window, canvas,
    div, img, point, prelude::*, px,
};
use std::sync::Arc;

/// `Today at 3:04 PM`, `Yesterday at 3:04 PM`, else `11/9/2026 3:04 PM` (module 5377 `mk`).
pub(super) fn when(
    created: chrono::DateTime<chrono::Local>,
    now: chrono::DateTime<chrono::Local>,
) -> String {
    super::super::timestamps::calendar_time(created, now, false)
}

impl Root {
    /// Resolves display name and cached avatar for a Discord user ID string, scheduling a CDN fetch if needed.
    fn clips_user_info(
        &self,
        uid_str: &str,
        cx: &mut Context<Self>,
    ) -> (String, Option<Arc<Image>>) {
        let Ok(uid) = uid_str.parse::<u64>() else {
            return (uid_str.to_owned(), None);
        };
        let user = self
            .stores
            .users
            .get(&uid)
            .or_else(|| self.stores.current_user.as_ref().filter(|u| u.id == uid));
        let Some(user) = user else {
            return (format!("User {uid}"), None);
        };
        let name = user
            .global_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&user.username)
            .to_owned();
        let (key, url) = super::super::avatar_source(user);
        let avatar = self.images.get(&key).cloned();
        if avatar.is_none() && !url.is_empty() {
            let root = self.weak.clone();
            cx.defer(move |cx| {
                let _ = root.update(cx, |root, _| root.request_image(key, url));
            });
        }
        (name, avatar)
    }

    /// The editor's two panes at the modal's size.
    pub(super) fn clips_editor_view(
        &self,
        editor: &Editor,
        modal: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        editor.scale.set(window.scale_factor());
        if editor.refocus.replace(false) {
            window.focus(&editor.shell, cx);
        }
        let layout = layout(modal, editor.aspect());
        div()
            .size_full()
            .flex()
            .track_focus(&editor.shell)
            .child(self.clips_editor_main(editor, layout, cx))
            .child(self.clips_editor_sidebar(editor, cx))
            .into_any_element()
    }

    fn clips_editor_main(
        &self,
        editor: &Editor,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let meta = &editor.clip.meta;
        let title = editor
            .edit
            .name
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| model::title(meta));
        let created = chrono::DateTime::from_timestamp_millis(meta.created_at as i64)
            .map(|time| time.with_timezone(&chrono::Local));
        let date = created
            .map(|created| when(created, chrono::Local::now()))
            .unwrap_or_default();
        let meta_item = |text: String| {
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight(500.))
                .text_color(color("--text-muted"))
                .child(text)
        };
        let mut participant_stack = div().flex().items_center().ml(px(4.));
        for (idx, uid_str) in meta.users.iter().take(10).enumerate() {
            let (name, avatar) = self.clips_user_info(uid_str, cx);
            let initial: String = name.chars().take(1).collect::<String>().to_uppercase();
            participant_stack = participant_stack.child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .when(idx > 0, |d| d.ml(px(-4.)))
                    .rounded_full()
                    .border_1()
                    .border_color(color("--background-base-lowest"))
                    .bg(color("--background-mod-strong"))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match avatar {
                        Some(av) => img(av)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                        None => div()
                            .text_size(px(9.))
                            .font_weight(FontWeight(600.))
                            .text_color(color("--text-default"))
                            .child(initial)
                            .into_any_element(),
                    }),
            );
        }
        let header = div()
            .parity("clips-editor-header")
            .flex_none()
            .h(px(HEADER))
            .px(px(16.))
            .pt(px(16.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        self.with_tip(
                            "clips-editor-experimental-tip",
                            super::super::tooltip::Tip::text(
                                dc_intl::t("/fgfWh"),
                                super::super::tooltip::Side::Bottom,
                            ),
                            div()
                                .id("clips-editor-experimental-icon")
                                .flex_none()
                                .child(icon("clips_clips", 16., "--icon-subtle")),
                            cx,
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(20.))
                            .line_height(px(24.))
                            .font_weight(FontWeight(500.))
                            .text_color(color("--text-strong"))
                            .overflow_hidden()
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(meta_item(meta.application_name.clone()))
                    .child(meta_item(date))
                    .when(!meta.users.is_empty(), |row| row.child(participant_stack)),
            );
        let (video_w, video_h) = layout.video;
        // Show the cached clip thumbnail immediately as a poster frame while frame 0 decodes, eliminating black flicker.
        let shown_frame = editor
            .frame
            .clone()
            .or_else(|| self.clip_picture(&editor.clip, cx));
        // Official left-side speaking overlay (`773503` / `.root_Gk-Dl6`): active speakers at current playhead.
        let active_speakers = model::active_speakers_at(
            meta,
            editor.position,
            editor.edit.voice_audio,
            &editor.edit.muted_users,
        );
        let mut speaking_overlay = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(8.))
            .flex()
            .flex_col()
            .items_start()
            .justify_center()
            .gap(px(8.));
        for uid_str in &active_speakers {
            let (name, avatar) = self.clips_user_info(uid_str, cx);
            let initial: String = name.chars().take(1).collect::<String>().to_uppercase();
            speaking_overlay = speaking_overlay.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_none()
                            .size(px(24.))
                            .rounded_full()
                            .border_2()
                            .border_color(color("--status-positive"))
                            .bg(color("--background-mod-strong"))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match avatar {
                                Some(av) => img(av)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element(),
                                None => div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight(600.))
                                    .text_color(color("--white"))
                                    .child(initial)
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded(px(12.))
                            .bg(gpui::rgba(0x131318cc))
                            .border_1()
                            .border_color(color("--border-subtle"))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .font_weight(FontWeight(500.))
                            .text_color(color("--white"))
                            .child(name),
                    ),
            );
        }
        let video = div()
            .flex_1()
            .min_h(px(0.))
            .p(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("clips-editor-video")
                    .parity("clips-editor-video")
                    .relative()
                    .w(px(video_w))
                    .h(px(video_h))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(color("--black-500"))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(editor) = this.clips_editor_mut() {
                            editor.toggle();
                        }
                        cx.notify();
                    }))
                    .children(shown_frame.map(|frame| {
                        img(frame)
                            .size_full()
                            .object_fit(ObjectFit::Fill)
                            .into_any_element()
                    }))
                    .when(!active_speakers.is_empty(), |box_el| {
                        box_el.child(speaking_overlay)
                    })
                    .children(editor.failed.clone().map(|error| {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(14.))
                            .text_color(color("--text-muted"))
                            .child(error)
                    })),
            );
        div()
            .parity("clips-editor-main")
            .flex_none()
            .w(px(layout.left))
            .h_full()
            .flex()
            .flex_col()
            .bg(color("--background-base-lowest"))
            .child(header)
            .child(video)
            .child(self.clips_timeline(editor, layout, cx))
            .into_any_element()
    }

    /// The timeline card: the header with the clock and the transport buttons, the ruler, the waveform and the strip.
    fn clips_timeline(
        &self,
        editor: &Editor,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let crop = editor.edit.crop;
        let duration = editor.duration();
        let strip_w = layout.strip;
        let at = |seconds: f64| model::fraction(seconds, duration) * strip_w;
        let pill = div()
            .absolute()
            .left(px(16.))
            .top_0()
            .h_full()
            .flex()
            .items_center()
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight(500.))
            .text_color(color("--text-muted"))
            .child(
                div()
                    .text_color(color("--text-default"))
                    .child(model::clock(editor.position - crop.start)),
            )
            .child(format!(" / {}", model::clock(crop.length())));
        let transport = div()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(
                widgets::icon_button("clips-skip-back", "clips_skip_back", Size::Sm, false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(editor) = this.clips_editor_mut() {
                            editor.skip(-10.);
                        }
                        cx.notify();
                    })),
            )
            .child(
                widgets::icon_button(
                    "clips-play",
                    if editor.playing {
                        "clips_pause"
                    } else {
                        "clips_play"
                    },
                    Size::Sm,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(editor) = this.clips_editor_mut() {
                        editor.toggle();
                    }
                    cx.notify();
                })),
            )
            .child(
                widgets::icon_button("clips-skip-forward", "clips_skip_forward", Size::Sm, false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(editor) = this.clips_editor_mut() {
                            editor.skip(10.);
                        }
                        cx.notify();
                    })),
            );
        let card_header = div()
            .relative()
            .flex_none()
            .h(px(46.))
            .bg(color("--background-mod-subtle"))
            .border_b_1()
            .border_color(color("--border-subtle"))
            .child(pill)
            .child(transport);

        // The ruler: long notches with `Ns` labels, short ones between (`eY`), with pixel-aware spacing so
        // adjacent labels (e.g. `120s` and `122s`) never collide or clip at the right edge.
        let dragging = editor.is_dragging();
        let notches = model::notches(duration);
        let mut ruler = div()
            .id("clips-ruler")
            .relative()
            .flex_none()
            .h(px(24.))
            .w(px(strip_w))
            .overflow_hidden()
            .when(dragging, |d| d.cursor_grabbing())
            .when(!dragging, |d| d.cursor_pointer())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if let Some(editor) = this.clips_editor_mut() {
                        editor.begin_drag(Drag::Playhead, f32::from(event.position.x));
                    }
                    cx.notify();
                }),
            );
        let mut last_label_right = -100.0f32;
        for (idx, (time, percent)) in notches.long.iter().enumerate() {
            let x = strip_w * (*percent as f32) / 100.;
            let is_last = idx + 1 == notches.long.len();
            let text = format!("{}s", time.round() as i64);
            let approx_w = (text.len() as f32) * 6.5 + 4.;
            let tick_x = x.min((strip_w - 1.).max(0.));
            ruler = ruler.child(
                div()
                    .absolute()
                    .left(px(tick_x))
                    .top_0()
                    .h(px(24.))
                    .w(px(1.))
                    .bg(color("--border-subtle")),
            );
            let label_x = if x + 4. + approx_w <= strip_w {
                Some(x + 4.)
            } else if is_last && (strip_w - approx_w - 4.) >= last_label_right + 6. {
                Some((strip_w - approx_w - 4.).max(0.))
            } else {
                None
            };
            if let Some(lx) = label_x
                && lx >= last_label_right + 6.
            {
                last_label_right = lx + approx_w;
                ruler = ruler.child(
                    div()
                        .absolute()
                        .left(px(lx))
                        .bottom(px(1.))
                        .whitespace_nowrap()
                        .text_size(px(10.))
                        .line_height(px(12.))
                        .text_color(color("--text-muted"))
                        .child(text),
                );
            }
        }
        for percent in &notches.short {
            ruler = ruler.child(
                div()
                    .absolute()
                    .left(px(strip_w * (*percent as f32) / 100.))
                    .bottom_0()
                    .h(px(8.))
                    .w(px(1.))
                    .bg(color("--border-subtle")),
            );
        }

        // The strip: thumbnails, the dimmed parts outside the range, the rounded dragBox with concave inner
        // corner fillets, and the red playhead with its top pentagon cap (`wUYaqe`).
        let (cell_w, _) = thumb_cells(strip_w, editor.aspect());
        let cells = editor.thumbs.iter().map(|thumb| {
            div()
                .flex_none()
                .w(px(cell_w as f32))
                .h(px(STRIP_HEIGHT))
                .children(thumb.clone().map(|thumb| {
                    img(thumb)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                }))
        });
        let dim = |left: f32, width: f32| {
            div()
                .absolute()
                .top_0()
                .left(px(left))
                .w(px(width.max(0.)))
                .h_full()
                .bg(gpui::Rgba {
                    a: 0.7,
                    ..color("--black-500")
                })
        };
        let (left, right) = (at(crop.start), at(crop.end));
        let box_w = (right - left).max(32.);
        let box_left = left.min((strip_w - box_w).max(0.));
        let brand = color("--brand-500");
        let corner_fillet = |is_left: bool| {
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let r = 8.0f32;
                    let x0 = f32::from(bounds.origin.x);
                    let y0 = f32::from(bounds.origin.y);
                    let x1 = x0 + f32::from(bounds.size.width);
                    let y1 = y0 + f32::from(bounds.size.height);
                    // Approximate quarter-circle fillet with 4 short segments for crisp GPUI fill.
                    let steps = 6usize;
                    if is_left {
                        // Top-left concave fillet
                        let mut top = PathBuilder::fill();
                        top.move_to(point(px(x0), px(y0)));
                        top.line_to(point(px(x0 + r), px(y0)));
                        for s in 1..=steps {
                            let a = std::f32::consts::FRAC_PI_2 * (s as f32 / steps as f32);
                            top.line_to(point(
                                px(x0 + r - r * a.sin()),
                                px(y0 + r - r * a.cos()),
                            ));
                        }
                        top.close();
                        if let Ok(p) = top.build() {
                            window.paint_path(p, brand);
                        }
                        // Bottom-left concave fillet
                        let mut bot = PathBuilder::fill();
                        bot.move_to(point(px(x0), px(y1)));
                        bot.line_to(point(px(x0), px(y1 - r)));
                        for s in 1..=steps {
                            let a = std::f32::consts::FRAC_PI_2 * (s as f32 / steps as f32);
                            bot.line_to(point(
                                px(x0 + r - r * a.cos()),
                                px(y1 - r + r * a.sin()),
                            ));
                        }
                        bot.close();
                        if let Ok(p) = bot.build() {
                            window.paint_path(p, brand);
                        }
                    } else {
                        // Top-right concave fillet
                        let mut top = PathBuilder::fill();
                        top.move_to(point(px(x1), px(y0)));
                        top.line_to(point(px(x1), px(y0 + r)));
                        for s in 1..=steps {
                            let a = std::f32::consts::FRAC_PI_2 * (s as f32 / steps as f32);
                            top.line_to(point(
                                px(x1 - r + r * a.cos()),
                                px(y0 + r - r * a.sin()),
                            ));
                        }
                        top.close();
                        if let Ok(p) = top.build() {
                            window.paint_path(p, brand);
                        }
                        // Bottom-right concave fillet
                        let mut bot = PathBuilder::fill();
                        bot.move_to(point(px(x1), px(y1)));
                        bot.line_to(point(px(x1 - r), px(y1)));
                        for s in 1..=steps {
                            let a = std::f32::consts::FRAC_PI_2 * (s as f32 / steps as f32);
                            bot.line_to(point(
                                px(x1 - r + r * a.sin()),
                                px(y1 - r + r * a.cos()),
                            ));
                        }
                        bot.close();
                        if let Ok(p) = bot.build() {
                            window.paint_path(p, brand);
                        }
                    }
                },
            )
            .absolute()
            .top(px(4.))
            .when(is_left, |c| c.left(px(16.)))
            .when(!is_left, |c| c.right(px(16.)))
            .w(px(8.))
            .h(px(STRIP_HEIGHT))
        };
        let handle = |id: &'static str, is_start: bool, which: Drag| {
            div()
                .id(id)
                .absolute()
                .top_0()
                .when(is_start, |d| {
                    d.left_0().rounded_tl(px(8.)).rounded_bl(px(8.))
                })
                .when(!is_start, |d| {
                    d.right_0().rounded_tr(px(8.)).rounded_br(px(8.))
                })
                .w(px(16.))
                .h_full()
                .bg(brand)
                .cursor_ew_resize()
                .flex()
                .items_center()
                .justify_center()
                // 503535 / cropArrow_wUYaqe: the visible grip inside each crop handle.
                .child(div().w(px(2.)).h(px(16.)).rounded(px(100.)).bg(gpui::Rgba {
                    a: 0.7,
                    ..color("--white")
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(editor) = this.clips_editor_mut() {
                            editor.begin_drag(which, f32::from(event.position.x));
                        }
                        cx.notify();
                    }),
                )
        };
        let drag_box = div()
            .absolute()
            .top(px(-4.))
            .left(px(box_left))
            .w(px(box_w))
            .h(px(STRIP_HEIGHT + 8.))
            .rounded(px(12.))
            .overflow_hidden()
            .child(div().absolute().top_0().left_0().right_0().h(px(4.)).bg(brand))
            .child(div().absolute().bottom_0().left_0().right_0().h(px(4.)).bg(brand))
            .child(corner_fillet(true))
            .child(corner_fillet(false))
            .child(handle("clips-handle-start", true, Drag::Start))
            .child(handle("clips-handle-end", false, Drag::End));

        let bounds_cell = editor.strip.clone();
        let strip = div()
            .id("clips-strip")
            .parity("clips-editor-strip")
            .relative()
            .flex_none()
            .w(px(strip_w))
            .h(px(STRIP_HEIGHT))
            .rounded(px(8.))
            .bg(color("--background-mod-subtle"))
            .when(dragging, |d| d.cursor_grabbing())
            .when(!dragging, |d| d.cursor_pointer())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if let Some(editor) = this.clips_editor_mut() {
                        editor.begin_drag(Drag::Playhead, f32::from(event.position.x));
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(color("--border-subtle"))
                    .child(div().absolute().inset_0().flex().children(cells))
                    .child(dim(0., left))
                    .child(dim(right, strip_w - right)),
            )
            .child(drag_box)
            .child(
                canvas(
                    move |bounds, _, _| bounds_cell.set(Some(bounds)),
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            );
        // Official red playhead + downward pentagon cap (`playheadMarker_wUYaqe`), draggable from top to bottom.
        let red = color("--red-430");
        let playhead = div()
            .id("clips-playhead")
            .absolute()
            .left(px(at(editor.position) - 6.))
            .top(px(-56.))
            .w(px(12.))
            .h(px(56. + STRIP_HEIGHT + 4.))
            .when(dragging, |d| d.cursor_grabbing())
            .when(!dragging, |d| d.cursor_ew_resize())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(editor) = this.clips_editor_mut() {
                        editor.begin_drag(Drag::Playhead, f32::from(event.position.x));
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let ox = f32::from(bounds.origin.x);
                        let oy = f32::from(bounds.origin.y);
                        let mut cap = PathBuilder::fill();
                        cap.move_to(point(px(ox + 1.), px(oy + 0.)));
                        cap.line_to(point(px(ox + 11.), px(oy + 0.)));
                        cap.line_to(point(px(ox + 11.), px(oy + 4.5)));
                        cap.line_to(point(px(ox + 6.), px(oy + 8.)));
                        cap.line_to(point(px(ox + 1.), px(oy + 4.5)));
                        cap.close();
                        if let Ok(built) = cap.build() {
                            window.paint_path(built, red);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .w(px(12.))
                .h(px(8.)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(5.))
                    .top(px(6.))
                    .w(px(2.))
                    .h(px(50. + STRIP_HEIGHT + 4.))
                    .bg(red),
            );
        // Waveform row with playhead dragging + clickable 12px auto-clip highlight markers.
        let event_markers = model::audio_event_markers(&editor.clip.meta, duration);
        let mut waveform_wrap = div()
            .id("clips-waveform")
            .relative()
            .flex_none()
            .w(px(strip_w))
            .h(px(waveform::HEIGHT))
            .when(dragging, |d| d.cursor_grabbing())
            .when(!dragging, |d| d.cursor_pointer())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    if let Some(editor) = this.clips_editor_mut() {
                        editor.begin_drag(Drag::Playhead, f32::from(event.position.x));
                    }
                    cx.notify();
                }),
            )
            .child(waveform::row(
                editor.waveform.as_ref().map(|(_, bars)| bars.clone()),
                strip_w,
            ));
        for (idx, (secs, label)) in event_markers.into_iter().enumerate() {
            let mx = (at(secs) - 6.).clamp(0., (strip_w - 12.).max(0.));
            let marker = self.with_tip(
                SharedString::from(format!("clips-event-marker-tip-{idx}")),
                super::super::tooltip::Tip::text(label, super::super::tooltip::Side::Top),
                div()
                    .id(SharedString::from(format!("clips-event-marker-{idx}")))
                    .size(px(12.))
                    .rounded_full()
                    .bg(color("--brand-500"))
                    .border_1()
                    .border_color(color("--white"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(editor) = this.clips_editor_mut() {
                                editor.seek(secs);
                            }
                            cx.notify();
                        }),
                    )
                    .child(icon("clips_auto", 8., "--white")),
                cx,
            );
            waveform_wrap = waveform_wrap.child(
                div()
                    .absolute()
                    .left(px(mx))
                    .bottom(px(2.))
                    .child(marker),
            );
        }
        let body = div()
            .relative()
            .p(px(16.))
            .flex()
            .flex_col()
            .child(ruler)
            .child(waveform_wrap)
            .child(div().relative().child(strip).child(playhead));
        div()
            .parity("clips-editor-timeline")
            .flex_none()
            .mx(px(16.))
            .mb(px(16.))
            .h(px(CARD))
            .rounded(px(8.))
            .border_1()
            .border_color(color("--border-normal"))
            .overflow_hidden()
            .child(card_header)
            .child(body)
            .into_any_element()
    }

    /// The sidebar `clipForm`: the favourite star and the close button, Clip Info and the audio switches.
    fn clips_editor_sidebar(&self, editor: &Editor, cx: &mut Context<Self>) -> AnyElement {
        let meta = &editor.clip.meta;
        let favourite = meta.is_favorite.unwrap_or(false);
        let header = div()
            .flex_none()
            .h(px(48.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        widgets::icon_button(
                            "clips-favourite",
                            if favourite {
                                "clips_star"
                            } else {
                                "clips_star_outline"
                            },
                            Size::Sm,
                            favourite,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.clips_toggle_favourite(cx))),
                    )
                    .child(
                        widgets::icon_button("clips-delete", "clips_trash", Size::Sm, false)
                            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                                this.clips_ask_delete(event.modifiers().shift, cx);
                            })),
                    )
                    .child(
                        widgets::icon_button("clips-more", "clips_more", Size::Sm, false)
                            .relative()
                            .child(self.anchor_probe("clips-more"))
                            .on_click(cx.listener(|this, _, _, cx| this.clips_toggle_menu(cx))),
                    ),
            )
            .child(
                widgets::icon_button("clips-close", "clips_close", Size::Sm, false)
                    .on_click(cx.listener(|this, _, _, cx| this.clips_editor_closed(cx))),
            );
        let label = |text: &'static str| {
            div()
                .text_size(px(14.))
                .line_height(px(18.))
                .font_weight(FontWeight(600.))
                .text_color(color("--text-strong"))
                .child(text)
        };
        let card = || {
            div()
                .rounded(px(8.))
                .border_1()
                .border_color(color("--border-muted"))
                .bg(color("--background-mod-subtle"))
                .p(px(12.))
        };
        let title_text = editor
            .edit
            .name
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| model::title(meta));
        let thumbnail = self.clip_picture(&editor.clip, cx);
        let title_view: AnyElement = if editor.title_editing {
            div()
                .id("clips-title-field")
                .flex_1()
                .min_w(px(0.))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.clips_end_title_edit(cx)))
                .child(editor.title.clone())
                .into_any_element()
        } else {
            div()
                .id("clips-title")
                .group("clips-title")
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.clips_edit_title(window, cx)))
                .child(
                    div()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_size(px(16.))
                        .line_height(px(20.))
                        .font_weight(FontWeight(500.))
                        .text_color(color("--text-strong"))
                        .child(title_text),
                )
                .child(
                    icon("clips_pencil", 16., "--text-muted")
                        .invisible()
                        .group_hover("clips-title", |style| style.visible()),
                )
                .into_any_element()
        };
        let info = div()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label("Clip Info"))
            .child(
                card()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(40.))
                            .h(px(30.))
                            .rounded(px(4.))
                            .overflow_hidden()
                            .bg(color("--black-500"))
                            .children(thumbnail.map(|thumbnail| {
                                img(thumbnail)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element()
                            })),
                    )
                    .child(title_view),
            );
        // Audio card: Game/App row, master Speaker row, and individual per-user voice mute rows (`{userId}:voice`).
        let tracks = editor
            .player
            .shared
            .loaded
            .get()
            .map(|loaded| loaded.tracks.clone())
            .unwrap_or_default();
        let has_app = tracks.iter().any(|(name, _)| !waveform::is_voice(name));
        let voice_users: Vec<String> = tracks
            .iter()
            .filter_map(|(name, _)| model::voice_track_user_id(name).map(str::to_owned))
            .collect();
        let has_voice = tracks.iter().any(|(name, _)| waveform::is_voice(name));
        let has_audio = has_app || has_voice;
        let mut audio = div().flex().flex_col().gap(px(8.));
        if has_app {
            let on = editor.edit.application_audio;
            audio = audio.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("clips_screen", 20., "--text-muted"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(FontWeight(500.))
                            .text_color(color("--text-default"))
                            .child(meta.application_name.clone()),
                    )
                    .child(
                        widgets::icon_button(
                            "clips-audio-application",
                            if on {
                                "clips_voice_on"
                            } else {
                                "clips_voice_off"
                            },
                            Size::Sm,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clips_toggle_audio("application", cx);
                        })),
                    ),
            );
        }
        if has_voice {
            let on = editor.edit.voice_audio;
            let speaker_count = voice_users.len();
            audio = audio.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("clips_mic", 20., "--text-muted"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_size(px(14.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight(500.))
                                    .text_color(color("--text-default"))
                                    .child("Speaker"),
                            )
                            .when(speaker_count > 1, |row| {
                                row.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(100.))
                                        .bg(color("--background-mod-strong"))
                                        .text_size(px(11.))
                                        .line_height(px(14.))
                                        .font_weight(FontWeight(600.))
                                        .text_color(color("--text-muted"))
                                        .child(format!("{speaker_count}")),
                                )
                            }),
                    )
                    .child(
                        widgets::icon_button(
                            "clips-audio-voice",
                            if on {
                                "clips_voice_on"
                            } else {
                                "clips_voice_off"
                            },
                            Size::Sm,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clips_toggle_audio("voice", cx);
                        })),
                    ),
            );
            if !voice_users.is_empty() {
                audio = audio.child(
                    div()
                        .h(px(1.))
                        .my(px(2.))
                        .bg(color("--border-subtle")),
                );
                for uid_str in voice_users {
                    let (name, avatar) = self.clips_user_info(&uid_str, cx);
                    let initial: String = name.chars().take(1).collect::<String>().to_uppercase();
                    let user_on = !editor.edit.muted_users.contains(&uid_str);
                    let effective_on = on && user_on;
                    let toggle_uid = uid_str.clone();
                    audio = audio.child(
                        div()
                            .pl(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(!on, |d| d.opacity(0.45))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(20.))
                                    .rounded_full()
                                    .bg(color("--background-mod-strong"))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(match avatar {
                                        Some(av) => img(av)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element(),
                                        None => div()
                                            .text_size(px(10.))
                                            .font_weight(FontWeight(600.))
                                            .text_color(color("--text-default"))
                                            .child(initial)
                                            .into_any_element(),
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight(500.))
                                    .text_color(color(if effective_on {
                                        "--text-default"
                                    } else {
                                        "--text-muted"
                                    }))
                                    .child(name),
                            )
                            .child(
                                widgets::icon_button(
                                    SharedString::from(format!("clips-audio-user-{uid_str}")),
                                    if effective_on {
                                        "clips_voice_on"
                                    } else {
                                        "clips_voice_off"
                                    },
                                    Size::Sm,
                                    false,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.clips_toggle_user_audio(toggle_uid.clone(), cx);
                                })),
                            ),
                    );
                }
            }
        }
        let audio_section = div()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label("Audio"))
            .child(card().child(audio));
        div()
            .parity("clips-editor-sidebar")
            .flex_none()
            .w(px(SIDEBAR))
            .h_full()
            .flex()
            .flex_col()
            .bg(color("--background-base-lower"))
            .border_l_1()
            .border_color(color("--border-muted"))
            .child(header)
            .child(info)
            .children(has_audio.then_some(audio_section))
            // `clipFormFooter`: 16 px padding, `--border-muted` above, pushed to the bottom; one primary button,
            // `Share` (module 686320 for no picker action).
            .child(
                div()
                    .mt_auto()
                    .flex_none()
                    .p(px(16.))
                    .border_t_1()
                    .border_color(color("--border-muted"))
                    .child(
                        widgets::button(
                            "clips-share",
                            "Share",
                            Some("clips_share"),
                            widgets::Variant::Primary,
                            Size::Md,
                            true,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.clips_share(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn dates_read_today_yesterday_or_in_full() {
        let at = |day, hour| {
            chrono::Local
                .with_ymd_and_hms(2026, 11, day, hour, 5, 0)
                .unwrap()
        };
        assert_eq!(when(at(11, 15), at(11, 18)), "Today at 3:05 PM");
        assert_eq!(when(at(10, 0), at(11, 18)), "Yesterday at 12:05 AM");
        assert_eq!(when(at(3, 9), at(11, 18)), "11/3/2026 9:05 AM");
    }
}
