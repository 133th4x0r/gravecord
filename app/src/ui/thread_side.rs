//! A thread opened beside its channel (`SIDEBAR_VIEW_CHANNEL` with `sidebarType: VIEW_CHANNEL`, module 138298
//! `openThreadAsSidebar`): the channel keeps the chat column and the thread gets the side panel
//! (`chatLayerWrapper_FrbQJp` / `container_FrbQJp`, 480px at 1280x720 in `design/dom/channel/thread-view`).
//!
//! The panel draws the thread's own message rows with the chat's row renderer: while a row is drawn the panel's
//! channel and rows stand in for the chat's (`with_thread_rows`), so the messages look and behave as they do in the
//! chat. Its composer is its own field; Enter sends to the thread.

use super::{ListAlignment, ListState, Root, Row, color, editor_style, icon};
use crate::editor::{Editor, EditorEvent};
use dc_state::Id;
use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, SharedString, list, prelude::*, px,
};

/// The panel's width at its default size (`design/dom/channel/thread-view`: 480 of the 905px page).
pub(super) const WIDTH: f32 = 480.;
/// The chat column keeps at least this much before the panel floats over it instead (the same capture leaves 417).
const CHAT_MIN: f32 = 400.;
/// `--chat-resize-handle-width`: the gap between the chat column and the panel.
const HANDLE: f32 = 8.;

pub(super) struct ThreadSide {
    pub(super) thread: Id,
    pub(super) list: ListState,
    pub(super) rows: Vec<Row>,
    /// What the rows were last built from: the number of the thread's messages and the newest one's id.
    built_from: Option<(usize, Id)>,
    pub(super) composer: Entity<Editor>,
}

/// Whether the panel sits beside the chat (`false`) or floats over it (`floating_FrbQJp`) in a page `page_width` wide.
pub(super) fn floating(page_width: f32) -> bool {
    page_width - WIDTH - HANDLE < CHAT_MIN
}

impl Root {
    /// Opens `thread` beside the channel in view (`openThreadAsSidebar`), loading its messages.
    pub(super) fn open_thread_side(&mut self, thread: Id, cx: &mut Context<Self>) {
        self.thread_browser = None;
        self.new_thread = None;
        let name = self
            .current_guild()
            .and_then(|guild| guild.threads.iter().find(|t| t.id == thread))
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let composer = cx.new(|cx| {
            let mut editor = Editor::new(editor_style(), cx);
            editor.set_spellcheck(true);
            editor.set_markdown_preview(true);
            editor.set_ellipsis_placeholder(true);
            // `textAreaPlaceholder`: `Message "{name}"` for a thread (`RpfTts` of module 990474's placeholder).
            editor.set_placeholder(format!("Message \u{201c}{name}\u{201d}"));
            editor
        });
        cx.subscribe(&composer, move |this, composer, event, cx| {
            if let EditorEvent::Submit(content) = event {
                let content = crate::plugins::outgoing(content);
                if content.trim().is_empty() {
                    return;
                }
                this.start_local_send(thread, content, Vec::new(), None, Vec::new());
                composer.update(cx, |editor, cx| {
                    editor.set_text("");
                    cx.notify();
                });
                cx.notify();
            }
        })
        .detach();
        if !self.stores.messages.contains_key(&thread) {
            let _ = self
                .requests
                .send(crate::net::Request::LoadMessages { channel: thread });
        }
        self.thread_side = Some(ThreadSide {
            thread,
            list: ListState::new(0, ListAlignment::Bottom, px(1000.)),
            rows: Vec::new(),
            built_from: None,
            composer,
        });
        cx.notify();
    }

    pub(super) fn close_thread_side(&mut self, cx: &mut Context<Self>) {
        self.thread_side = None;
        cx.notify();
    }

    /// Runs `f` with the thread's channel and rows standing in for the chat's, and the message width of the panel.
    fn with_thread_rows<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let side = self.thread_side.as_mut()?;
        let thread = side.thread;
        let mut rows = std::mem::take(&mut side.rows);
        std::mem::swap(&mut self.rows, &mut rows);
        let channel = self.channel.replace(thread);
        let width = self.content_width;
        self.content_width = WIDTH - 2. - 112.;
        let out = f(self);
        self.content_width = width;
        self.channel = channel;
        std::mem::swap(&mut self.rows, &mut rows);
        if let Some(side) = self.thread_side.as_mut() {
            side.rows = rows;
        }
        Some(out)
    }

    /// Rebuilds the panel's rows when the thread's messages changed since they were last built.
    pub(super) fn refresh_thread_side(&mut self) {
        let Some(side) = self.thread_side.as_ref() else {
            return;
        };
        let thread = side.thread;
        let now = self
            .stores
            .messages
            .get(&thread)
            .map(|messages| (messages.len(), messages.last().map_or(0, |m| m.id)));
        if now.is_none() || side.built_from == now {
            return;
        }
        self.with_thread_rows(|this| this.rebuild_rows_only());
        if let Some(side) = self.thread_side.as_mut() {
            side.built_from = now;
            side.list.reset(side.rows.len());
        }
    }

    /// One of the panel's rows, drawn by the chat's row renderer.
    fn thread_side_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        self.with_thread_rows(|this| this.row(index, cx))
            .unwrap_or_else(|| gpui::div().into_any_element())
    }

    /// The panel: the thread's header (icon, name, Notification Settings, More, Close), its messages and its composer.
    pub(super) fn thread_side_panel(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.refresh_thread_side();
        let side = self.thread_side.as_ref()?;
        let thread = side.thread;
        let name = self
            .current_guild()
            .and_then(|guild| guild.threads.iter().find(|t| t.id == thread))
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let page = self.viewport.0 - self.combined_sidebar_width();
        let float = floating(page);
        let rows = list(
            side.list.clone(),
            cx.processor(|this, index, _, cx| this.thread_side_row(index, cx)),
        )
        .size_full();
        let composer = side.composer.clone();
        let tool = |id: &'static str, name: &'static str| {
            gpui::div()
                .id(id)
                .group(id)
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon(name, 20., "--text-muted").group_hover(id, |style| {
                    style.text_color(color("--interactive-text-default"))
                }))
        };
        // `container_ybUK7Z` of the panel: 49px with the 16px start padding; the icon, 9px, the name (`H2`, 16px / 24px
        // medium); the toolbar's 8px padding and 8px gaps between its three 32px buttons.
        let header = gpui::div()
            .h(px(49.))
            .flex_none()
            .pl(px(15.))
            .pr(px(8.))
            .border_b_1()
            .border_color(color("--background-mod-subtle"))
            .flex()
            .items_center()
            .child(icon("threads_title", 20., "--channels-default"))
            .child(
                gpui::div()
                    .ml(px(9.))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(FontWeight(500.))
                    .text_color(color("--text-strong"))
                    .child(name.clone()),
            )
            .child(
                gpui::div()
                    .pl(px(8.))
                    .flex()
                    .gap(px(8.))
                    .child(tool("thread-side-notifications", "bell"))
                    .child(tool("thread-side-more", "more_horizontal"))
                    .child(
                        tool("thread-side-close", "modal_close")
                            .on_click(cx.listener(|this, _, _, cx| this.close_thread_side(cx))),
                    ),
            );
        // `form_z_gUBg` of the panel: 8px in, over the list's last 16px; the 58px text area with the attach button,
        // the text, and Emoji and Apps (the narrow text area keeps only those two, as module 989161 condenses it).
        let composer_bar = gpui::div()
            .flex_none()
            .mt(px(-16.))
            .px(px(8.))
            .pb(px(8.))
            .child(
                gpui::div()
                    .id(SharedString::from(format!("thread-side-composer-{thread}")))
                    .min_h(px(58.))
                    .rounded(px(8.))
                    .bg(color("--chat-background-default"))
                    .border_1()
                    .border_color(color("--background-mod-subtle"))
                    .flex()
                    .items_start()
                    .pl(px(11.))
                    .pr(px(12.))
                    .cursor(gpui::CursorStyle::IBeam)
                    .child(
                        gpui::div()
                            .mt(px(12.))
                            .size(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("attach", 20., "--interactive-text-default")),
                    )
                    .child(
                        gpui::div()
                            .ml(px(20.))
                            .flex_1()
                            .min_w(px(0.))
                            .py(px(17.))
                            .child(composer),
                    )
                    .child(
                        gpui::div()
                            .mt(px(12.))
                            .flex()
                            .gap(px(8.))
                            .child(
                                gpui::div()
                                    .size(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .children(
                                        self.images
                                            .get("emoji_button")
                                            .cloned()
                                            .map(|image| gpui::img(image).size(px(20.))),
                                    ),
                            )
                            .child(
                                gpui::div()
                                    .size(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("apps", 20., "--interactive-text-default")),
                            ),
                    ),
            );
        Some(
            gpui::div()
                .id("thread-side")
                .w(px(WIDTH))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded_tl(px(12.))
                .border_t_1()
                .border_l_1()
                .border_r_1()
                .border_color(color(if float {
                    "--background-base-lower"
                } else {
                    "--background-mod-subtle"
                }))
                .bg(color("--background-base-lower"))
                .when(float, |this| {
                    // `floating_FrbQJp`: over the chat, at the page's end, with `0 8px 40px --opacity-black-52`.
                    this.absolute()
                        .top_0()
                        .right_0()
                        .shadow(vec![gpui::BoxShadow {
                            color: color("--opacity-black-52").into(),
                            offset: gpui::point(px(0.), px(8.)),
                            blur_radius: px(40.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                })
                .child(header)
                .child(gpui::div().flex_1().min_h(px(0.)).child(rows))
                .child(composer_bar)
                .into_any_element(),
        )
    }

    /// The start of a thread (`container_w6h4R2` with `iconWrapper_ii8eNV`, design/dom/channel/thread-view): a 64px
    /// circle on `--background-mod-strong` holding the 32px thread icon, the name (32px / 40px bold, 8px under it) and
    /// "Started by" with the owner's name in semibold.
    pub(super) fn thread_welcome(&self, thread: &dc_state::Thread) -> AnyElement {
        let owner = thread
            .owner_id
            .and_then(|owner| self.stores.users.get(&owner))
            .map(|user| user.display_name().to_owned());
        gpui::div()
            .pt(px(16.))
            .px(px(16.))
            .child(
                gpui::div()
                    .mt(px(16.))
                    .size(px(64.))
                    .rounded_full()
                    .bg(color("--background-mod-strong"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("threads_title", 32., "--interactive-text-default")),
            )
            .child(
                gpui::div()
                    .mt(px(8.))
                    .text_size(px(32.))
                    .line_height(px(40.))
                    .font_weight(FontWeight(700.))
                    .text_color(color("--text-strong"))
                    .child(thread.name.clone()),
            )
            .children(owner.map(|owner| {
                gpui::div()
                    .flex()
                    .text_size(px(16.))
                    .line_height(px(20.))
                    .text_color(color("--text-default"))
                    .child("Started by\u{a0}")
                    .child(
                        gpui::div()
                            .font_weight(FontWeight(600.))
                            .text_color(color("--text-strong"))
                            .child(owner),
                    )
            }))
            .into_any_element()
    }

    /// The New Thread panel or an open thread sits beside the chat.
    pub(super) fn side_panel_open(&self) -> bool {
        self.new_thread.is_some() || self.thread_side_docked()
    }

    /// The panel takes the member list's place and narrows the chat (`threadSidebarOpen_z_gUBg`) unless it floats.
    pub(super) fn thread_side_docked(&self) -> bool {
        self.thread_side.is_some() && !floating(self.viewport.0 - self.combined_sidebar_width())
    }
}

#[cfg(test)]
mod tests {
    use super::floating;

    #[test]
    fn the_panel_floats_when_the_chat_would_be_too_narrow() {
        // design/dom/channel/thread-view: a 905px page keeps 417 for the chat beside the 480 panel.
        assert!(!floating(905.));
        assert!(floating(565.));
    }
}
