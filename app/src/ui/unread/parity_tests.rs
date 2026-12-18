//! Unread state, the NEW line and sends against the official read state store (module 218461) and message list
//! (modules 891522, 755364), on a whole `Root`.
use crate::net::{Request, RequestQueue, Update, request_channel};
use crate::ui::Root;
use crate::ui::thread_side::{SideKind, list_at_bottom};
use dc_state::Id;
use gpui::{Entity, VisualTestContext};
use serde_json::json;

const ME: Id = 1;
const OTHER: Id = 14;
const DM: Id = 501;
const GUILD: Id = 100;
const CHAT: Id = 32;
const THREAD: Id = 700;
/// The newest message of a loaded page.
const LAST: Id = 1_000_000;

fn root(cx: &mut gpui::TestAppContext) -> (Entity<Root>, RequestQueue, &mut VisualTestContext) {
    let (requests, queue) = request_channel();
    let (updates, _) = tokio::sync::mpsc::unbounded_channel();
    let (root, cx) = cx.add_window_view(|_, cx| Root::new(requests, updates, cx));
    root.update(cx, |root, cx| {
        root.stores.dispatch(
            "READY",
            &json!({
                "user": {"id": ME.to_string(), "username": "me"},
                "guilds": [{
                    "id": GUILD.to_string(),
                    "properties": {"name": "fixture", "owner_id": ME.to_string()},
                    "roles": [{"id": GUILD.to_string(), "name": "@everyone", "permissions": "3072"}],
                    "channels": [
                        {"id": CHAT.to_string(), "type": 0, "name": "chat", "position": 0},
                    ],
                }],
                "private_channels": [{
                    "id": DM.to_string(),
                    "type": 1,
                    "recipients": [{"id": OTHER.to_string(), "username": "other"}],
                }],
            }),
        );
        cx.notify();
    });
    cx.run_until_parked();
    (root, queue, cx)
}

fn with_window(test: fn(&mut gpui::TestAppContext)) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let mut cx = gpui::TestAppContext::single();
            test(&mut cx);
            cx.run_until_parked();
            cx.update(|cx| cx.quit());
            cx.run_until_parked();
        })
        .unwrap()
        .join()
        .unwrap();
}

fn message(id: Id, channel: Id, author: Id) -> serde_json::Value {
    json!({
        "id": id.to_string(), "channel_id": channel.to_string(),
        "author": {"id": author.to_string(), "username": if author == ME { "me" } else { "other" }},
        "timestamp": "2026-11-01T12:00:00Z", "type": 0, "content": "A row of history"
    })
}

/// `count` messages of `channel` ending at `LAST`, newest first as the route returns them.
fn page(channel: Id, count: Id) -> serde_json::Value {
    json!(
        (0..count)
            .map(|i| message(LAST - i, channel, OTHER))
            .collect::<Vec<_>>()
    )
}

fn drain(queue: &mut RequestQueue) -> Vec<Request> {
    std::iter::from_fn(|| queue.try_recv()).collect()
}

/// The open DM with a page loaded and the view at its bottom.
fn open_dm(root: &Entity<Root>, cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    root.update(cx, |root, cx| {
        root.stores.load_messages(DM, &page(DM, 50));
        root.notification_focused = true;
        root.select_home(Some(DM));
        root.list.scroll_to_end();
        cx.notify();
    });
    cx.run_until_parked();
}

#[test]
fn a_failed_page_with_messages_loaded_shows_the_error_bar_and_its_retry() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        open_dm(&root, cx);
        // A jump to the present failed: the window is still cut off from the newest message.
        root.update(cx, |root, cx| {
            let window = root.stores.windows.get_mut(&DM).unwrap();
            window.has_more_after = true;
            window.loading_more = true;
            window.ready = false;
            root.update(Update::MessagesFailed { channel: DM }, cx);
            assert!(root.messages_error_bar(cx).is_some());
            assert!(root.jump_to_present_bar(cx).is_none());
            drain(&mut queue);
            root.reload_failed_window(DM, cx);
            // The reload runs with the bar still up, its button swapped for the ellipsis (`loading: o.loadingMore`).
            assert!(root.messages_error_bar(cx).is_some());
        });
        let present = drain(&mut queue).into_iter().any(|request| {
            matches!(request, Request::FetchMessages { spec }
                if spec.channel == DM && spec.jump.as_ref().is_some_and(|jump| jump.present))
        });
        assert!(present);
    });
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        open_dm(&root, cx);
        // A page of older messages failed in a window that holds the newest one.
        root.update(cx, |root, cx| {
            root.update(Update::MessagesFailed { channel: DM }, cx);
            assert!(root.messages_error_bar(cx).is_some());
            drain(&mut queue);
            root.reload_failed_window(DM, cx);
        });
        let reload = drain(&mut queue).into_iter().any(|request| {
            matches!(request, Request::FetchMessages { spec }
                if spec.channel == DM && spec.truncate && spec.jump.is_none()
                    && spec.before.is_none() && spec.after.is_none())
        });
        assert!(reload);
    });
}

/// The DM open in the chat and `THREAD` beside it with `count` messages, its view built.
fn open_thread_side(root: &Entity<Root>, cx: &mut VisualTestContext, count: Id) {
    open_dm(root, cx);
    root.update(cx, |root, cx| {
        root.stores.load_messages(THREAD, &page(THREAD, count));
        root.open_thread_side(THREAD, cx);
        root.refresh_side_view(SideKind::Thread);
    });
    cx.run_until_parked();
}

#[test]
fn a_thread_kept_at_its_bottom_beside_the_chat_keeps_taking_messages() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        open_thread_side(&root, cx, 120);
        root.update(cx, |root, cx| {
            root.update(
                Update::Dispatch {
                    name: "MESSAGE_CREATE".into(),
                    data: message(LAST + 1, THREAD, OTHER),
                },
                cx,
            );
            let window = &root.stores.windows[&THREAD];
            assert!(window.at_bottom);
            assert!(!window.has_more_after);
            assert_eq!(root.stores.messages[&THREAD].last().unwrap().id, LAST + 1);
        });
    });
}

#[test]
fn a_send_from_the_thread_beside_the_chat_scrolls_that_view_to_the_message() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        open_thread_side(&root, cx, 30);
        root.update(cx, |root, _| {
            let side = root.side_view(SideKind::Thread).unwrap();
            side.list.scroll_to(gpui::ListOffset {
                item_ix: 0,
                offset_in_item: gpui::px(0.),
            });
            assert!(!list_at_bottom(&side.list));
            root.start_local_send(THREAD, "hello".into(), Vec::new(), None, Vec::new());
            let side = root.side_view(SideKind::Thread).unwrap();
            assert!(list_at_bottom(&side.list));
            assert!(root.stores.windows[&THREAD].at_bottom);
        });
    });
}

fn dispatch(root: &mut Root, name: &str, data: serde_json::Value, cx: &mut gpui::Context<Root>) {
    root.update(
        Update::Dispatch {
            name: name.into(),
            data,
        },
        cx,
    );
}

/// The DM open, read to `LAST`, with the view at its bottom.
fn read_dm(root: &Entity<Root>, cx: &mut VisualTestContext) {
    open_dm(root, cx);
    root.update(cx, |root, _| {
        assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
        assert!(root.is_at_bottom());
        // The DM had no read state, so opening it drew a line above every message; start without one.
        root.unread_from = None;
    });
}

#[test]
fn an_idle_account_leaves_an_arriving_message_unread_until_it_is_back() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.go_idle_for_test(1);
            dispatch(root, "MESSAGE_CREATE", message(LAST + 1, DM, OTHER), cx);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST));
            // A window focus is activity (module 885576 `O`): the read goes through.
            root.notification_focus_changed(true, cx);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST + 1);
            assert_eq!(root.divider_after(), Some(LAST));
        });
    });
}

#[test]
fn mark_unread_sends_the_mention_count_of_the_messages_after_it() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        drain(&mut queue);
        root.update(cx, |root, _| {
            root.mark_unread(DM, LAST - 4);
            assert_eq!(root.stores.read_states.states[&DM].mention_count, 5);
        });
        let sent = drain(&mut queue).into_iter().find_map(|request| match request {
            Request::Ack {
                channel: DM,
                message,
                manual: true,
                mention_count,
                ..
            } => Some((message, mention_count)),
            _ => None,
        });
        assert_eq!(sent, Some((LAST - 5, 5)));
    });
}

#[test]
fn escape_reads_a_channel_held_by_mark_unread_and_takes_the_line_away() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| root.mark_unread(DM, LAST - 4));
        root.update_in(cx, |root, window, cx| {
            assert!(root.escape_chain(window, cx));
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert!(!root.stores.read_states.states[&DM].manual);
            assert_eq!(root.divider_after(), None);
        });
    });
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        // A read channel that still shows its line.
        root.update_in(cx, |root, window, cx| {
            root.unread_from = Some((DM, LAST - 3));
            root.escape_chain(window, cx);
            assert_eq!(root.divider_after(), None);
        });
    });
}

#[test]
fn an_own_message_takes_the_new_line_away() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.unread_from = Some((DM, LAST - 3));
            dispatch(root, "MESSAGE_CREATE", message(LAST + 1, DM, ME), cx);
            assert_eq!(root.divider_after(), None);
            // The optimistic row of a send does the same.
            root.unread_from = Some((DM, LAST - 3));
            root.start_local_send(DM, "hello".into(), Vec::new(), None, Vec::new());
            assert_eq!(root.divider_after(), None);
        });
    });
}

#[test]
fn a_jump_inside_the_newest_page_keeps_the_channel_unread_until_the_bottom() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            root.stores.read_states.ack_local(DM, LAST - 40, false);
            root.jump_to_message_id(DM, LAST - 30, true, None);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 40);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST - 40));
        });
    });
}

#[test]
fn selecting_the_open_channel_again_keeps_mark_unread_and_the_line() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            root.mark_unread(DM, LAST - 4);
            root.select_home(Some(DM));
            assert!(root.stores.read_states.states[&DM].manual);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 5);
            assert_eq!(root.divider_after(), Some(LAST - 5));
        });
    });
}

fn ack(message: Id, manual: Option<bool>) -> serde_json::Value {
    let mut data = json!({"channel_id": DM.to_string(), "message_id": message.to_string()});
    if let Some(manual) = manual {
        data["manual"] = json!(manual);
    }
    data
}

#[test]
fn an_ack_from_another_session_moves_or_takes_the_line() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.unread_from = Some((DM, LAST - 5));
            // This session's own ack coming back changes nothing.
            dispatch(root, "MESSAGE_ACK", ack(LAST, None), cx);
            assert_eq!(root.divider_after(), Some(LAST - 5));
            // Mark Unread on another device.
            dispatch(root, "MESSAGE_ACK", ack(LAST - 2, Some(true)), cx);
            assert_eq!(root.divider_after(), Some(LAST - 2));
            // Read there.
            dispatch(root, "MESSAGE_ACK", ack(LAST, Some(false)), cx);
            assert_eq!(root.divider_after(), None);
        });
    });
}

#[test]
fn mark_as_read_keeps_the_line_and_a_blur_only_makes_it_stale() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.mark_unread(DM, LAST - 4);
            root.mark_current_read(cx);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(root.divider_after(), Some(LAST - 5));
            root.notification_focus_changed(false, cx);
            assert_eq!(root.divider_after(), Some(LAST - 5));
            // The next message while the window is in the background moves the stale line to it.
            dispatch(root, "MESSAGE_CREATE", message(LAST + 1, DM, OTHER), cx);
            assert_eq!(root.divider_after(), Some(LAST));
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
        });
    });
}
