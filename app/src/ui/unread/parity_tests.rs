//! Unread state, the NEW line and sends against the official read state store (module 218461) and message list
//! (modules 891522, 755364), on a whole `Root`.
use crate::net::{Request, RequestQueue, Update, request_channel};
use crate::ui::{Root, Row};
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
        root.stores.dispatch("READY", &ready());
        cx.notify();
    });
    cx.run_until_parked();
    (root, queue, cx)
}

/// The READY of the fixture: the account, one server with one text channel, and the DM.
fn ready() -> serde_json::Value {
    json!({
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
    })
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
    page_to(channel, LAST, count)
}

/// `count` messages of `channel` ending at `newest`, newest first.
fn page_to(channel: Id, newest: Id, count: Id) -> serde_json::Value {
    json!(
        (0..count)
            .map(|i| message(newest - i, channel, OTHER))
            .collect::<Vec<_>>()
    )
}

fn drain(queue: &mut RequestQueue) -> Vec<Request> {
    std::iter::from_fn(|| queue.try_recv()).collect()
}

/// The messages `channel` was acked at by the requests queued since the last drain.
fn acks(queue: &mut RequestQueue, channel: Id) -> Vec<Id> {
    drain(queue)
        .into_iter()
        .filter_map(|request| match request {
            Request::Ack {
                channel: acked,
                message,
                ..
            } if acked == channel => Some(message),
            _ => None,
        })
        .collect()
}

/// The newest page of `channel` arriving for a `LoadMessages`.
fn newest_page(root: &mut Root, channel: Id, newest: Id, cx: &mut gpui::Context<Root>) {
    root.update(
        Update::Messages {
            channel,
            page: page_to(channel, newest, 50),
            started_ms: 0,
        },
        cx,
    );
}

/// Scrolls the chat up to `row` and lets it lay out there.
fn scroll_up(root: &Entity<Root>, cx: &mut VisualTestContext, row: usize) {
    root.update(cx, |root, cx| {
        root.list.scroll_to(gpui::ListOffset {
            item_ix: row,
            offset_in_item: gpui::px(0.),
        });
        cx.notify();
    });
    run_frames(cx);
}

/// Runs rendered frames and any `request_animation_frame` callbacks they schedule (bounded so unrelated
/// animations cannot spin).
fn run_frames(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    for _ in 0..8 {
        let ran = cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

/// The open DM with a page loaded and the view at its bottom.
fn open_dm(root: &Entity<Root>, cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    root.update(cx, |root, cx| {
        root.stores.load_messages(DM, &page(DM, 50));
        root.stores.read_states.ack_local(DM, LAST, false);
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
        // Start without a NEW line, whatever opening the DM left.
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
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        drain(&mut queue);
        root.update(cx, |root, cx| {
            root.stores.read_states.ack_local(DM, LAST - 40, false);
            root.jump_to_message_id(DM, LAST - 35, true, None);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 40);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST - 40));
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, cx| {
            assert!(!root.jump_pending());
            assert!(!root.is_at_bottom());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 40);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST - 40));
            assert_eq!(
                drain(&mut queue)
                    .into_iter()
                    .filter(|r| matches!(r, Request::Ack { channel: DM, .. }))
                    .count(),
                0
            );
            root.list.scroll_to_end();
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, _| {
            assert!(root.is_at_bottom());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(
                drain(&mut queue)
                    .into_iter()
                    .filter(|r| matches!(r, Request::Ack { channel: DM, message: LAST, .. }))
                    .count(),
                1
            );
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

#[test]
fn the_new_line_inside_a_group_keeps_the_group_together() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            root.unread_from = Some((DM, LAST - 3));
            root.rebuild_rows();
            let at = root
                .rows
                .iter()
                .position(|row| matches!(row, Row::NewDivider { .. }))
                .unwrap();
            assert!(matches!(root.rows[at], Row::NewDivider { mid_group: true }));
            assert!(matches!(root.rows[at + 1], Row::Message { head: false, .. }));
        });
    });
}

#[test]
fn the_bar_counts_from_the_current_ack_and_keeps_the_line_s_time() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            // The line from before the last read, then one new message.
            root.unread_from = Some((DM, LAST - 10));
            root.stores.read_states.ack_local(DM, LAST - 1, false);
            let bar = root.new_messages_bar_content(DM).unwrap();
            assert!(bar.label.starts_with("1 new message since"), "{}", bar.label);
            assert_eq!(bar.first_id, LAST);
        });
    });
}

#[test]
fn a_first_unread_message_in_a_blocked_fold_puts_the_line_above_the_fold() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        const BLOCKED: Id = 77;
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            root.stores.relationships.insert(BLOCKED, 2);
            if let Some(list) = root.stores.messages.get_mut(&DM)
                && let Some(message) = list.iter_mut().find(|message| message.id == LAST - 3)
            {
                message.author.id = BLOCKED;
            }
            root.unread_from = Some((DM, LAST - 4));
            root.rebuild_rows();
            let fold = root
                .rows
                .iter()
                .position(|row| matches!(row, Row::Blocked { first, .. } if *first == LAST - 3))
                .unwrap();
            assert!(matches!(root.rows[fold - 1], Row::NewDivider { .. }));
            assert_eq!(
                root.rows
                    .iter()
                    .filter(|row| matches!(row, Row::NewDivider { .. }))
                    .count(),
                1
            );
        });
    });
}

#[test]
fn a_delete_takes_a_read_channel_s_lingering_line_away() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.unread_from = Some((DM, LAST - 3));
            dispatch(
                root,
                "MESSAGE_DELETE_BULK",
                json!({"ids": [(LAST - 20).to_string()], "channel_id": DM.to_string()}),
                cx,
            );
            assert_eq!(root.divider_after(), None);
            // A single delete of a loaded row waits for its departure animation and applies when that ends.
            root.unread_from = Some((DM, LAST - 3));
            dispatch(
                root,
                "MESSAGE_DELETE",
                json!({"id": (LAST - 21).to_string(), "channel_id": DM.to_string()}),
                cx,
            );
            assert_eq!(root.divider_after(), Some(LAST - 3));
            root.release_message_delete(LAST - 21, cx);
            assert_eq!(root.divider_after(), None);
        });
    });
}

#[test]
fn a_page_holding_the_newest_message_takes_a_read_channel_s_line_away() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.unread_from = Some((DM, LAST - 3));
            root.update(
                Update::Messages {
                    channel: DM,
                    page: page(DM, 50),
                    started_ms: 0,
                },
                cx,
            );
            assert_eq!(root.divider_after(), None);
            root.unread_from = Some((DM, LAST - 3));
            let spec = dc_state::message_window::FetchSpec {
                channel: DM,
                limit: 50,
                jump: Some(dc_state::message_window::Jump::to_present()),
                ..Default::default()
            };
            root.update(
                Update::MessagesLoaded {
                    spec,
                    page: page(DM, 50),
                },
                cx,
            );
            assert_eq!(root.divider_after(), None);
        });
    });
}

#[test]
fn mark_server_read_keeps_the_line_of_an_open_channel_that_was_read() {
    const OTHER_CHAT: Id = 33;
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        cx.update(|window, _| window.activate_window());
        root.update(cx, |root, cx| {
            root.stores.dispatch(
                "CHANNEL_CREATE",
                &json!({"id": OTHER_CHAT.to_string(), "guild_id": GUILD.to_string(), "type": 0, "name": "other", "position": 1}),
            );
            root.stores.dispatch("MESSAGE_CREATE", &{
                let mut arrived = message(LAST + 7, OTHER_CHAT, OTHER);
                arrived["guild_id"] = json!(GUILD.to_string());
                arrived
            });
            root.stores.load_messages(CHAT, &page(CHAT, 50));
            root.stores.read_states.ack_local(CHAT, LAST, false);
            root.notification_focused = true;
            root.select(GUILD, Some(CHAT));
            root.unread_from = Some((CHAT, LAST - 3));
            assert!(root.stores.is_unread(OTHER_CHAT));
            root.mark_server_read(cx);
            assert_eq!(root.stores.read_states.acked(OTHER_CHAT, 0), LAST + 7);
            assert_eq!(root.divider_after(), Some(LAST - 3));
        });
    });
}

#[test]
fn the_jump_bar_stays_with_an_ellipsis_while_the_present_loads() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            let window = root.stores.windows.get_mut(&DM).unwrap();
            window.has_more_after = true;
            window.ready = false;
            window.loading_more = true;
            window.jumped_to_present = true;
            assert!(root.jump_to_present_bar(cx).is_some());
        });
    });
}

#[test]
fn mark_as_read_from_the_channel_menu_keeps_the_line() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            root.stores.read_states.ack_local(DM, LAST - 5, false);
            root.mark_channel_read(DM);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(root.divider_after(), Some(LAST - 5));
        });
    });
}

#[test]
fn opening_an_unread_channel_lands_on_the_line_and_stays_unread() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            root.select(GUILD, Some(CHAT));
            root.stores.read_states.ack_local(DM, LAST - 40, false);
            drain(&mut queue);
            root.select_home(Some(DM));
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 40);
            assert_eq!(root.divider_after(), Some(LAST - 40));
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert!(root.jump_pending());
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, cx| {
            assert!(!root.jump_pending());
            assert!(!root.is_at_bottom());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 40);
            assert_eq!(root.divider_after(), Some(LAST - 40));
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(
                drain(&mut queue)
                    .into_iter()
                    .filter(|r| matches!(r, Request::Ack { channel: DM, .. }))
                    .count(),
                0
            );
            root.list.scroll_to_end();
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, _| {
            assert!(root.is_at_bottom());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(
                drain(&mut queue)
                    .into_iter()
                    .filter(|r| matches!(r, Request::Ack { channel: DM, message: LAST, .. }))
                    .count(),
                1
            );
        });
    });
    // Messages that all fit the view leave it at its bottom: the channel is read once it has landed.
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        cx.update(|window, _| window.activate_window());
        root.update(cx, |root, cx| {
            root.stores.load_messages(DM, &page(DM, 3));
            root.stores.read_states.ack_local(DM, LAST - 2, false);
            root.notification_focused = true;
            drain(&mut queue);
            root.select_home(Some(DM));
            assert!(root.jump_pending());
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, _| {
            assert!(!root.jump_pending());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(root.divider_after(), Some(LAST - 2));
            assert_eq!(
                drain(&mut queue)
                    .into_iter()
                    .filter(|r| matches!(r, Request::Ack { channel: DM, message: LAST, .. }))
                    .count(),
                1
            );
        });
    });
}

#[test]
fn a_reconnect_reload_keeps_a_view_at_the_bottom_there_and_reads_it() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            crate::ui::last_channel::start_recording();
            dispatch(root, "READY", ready(), cx);
            assert!(!root.stores.window(DM).ready);
            drain(&mut queue);
            newest_page(root, DM, LAST + 1, cx);
            // Module 730276 `restoreScroll` runs once per mounted list: a reload does not land on the NEW line.
            assert!(!root.jump_pending());
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, _| {
            assert!(root.is_at_bottom());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST + 1);
            assert_eq!(acks(&mut queue, DM), vec![LAST + 1]);
        });
    });
}

#[test]
fn a_reconnect_reload_keeps_a_scrolled_up_view_where_it_is_and_unread() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        scroll_up(&root, cx, 30);
        root.update(cx, |root, cx| {
            let place = root.scroll_anchor().map(|(message, _)| message);
            assert!(place.is_some());
            crate::ui::last_channel::start_recording();
            dispatch(root, "READY", ready(), cx);
            assert_eq!(root.scroll_anchor().map(|(message, _)| message), place);
            drain(&mut queue);
            // The reloaded page reaches past the oldest message the view could start at.
            root.update(
                Update::Messages {
                    channel: DM,
                    page: page_to(DM, LAST + 1, 60),
                    started_ms: 0,
                },
                cx,
            );
            assert!(!root.jump_pending());
            assert_eq!(root.scroll_anchor().map(|(message, _)| message), place);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST));
            assert_eq!(acks(&mut queue, DM), Vec::<Id>::new());
            // Unfocused and focused again: still above the bottom, so still unread (module 218461 `eP`).
            root.notification_focus_changed(false, cx);
            root.notification_focus_changed(true, cx);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(acks(&mut queue, DM), Vec::<Id>::new());
        });
    });
}

#[test]
fn a_page_landing_with_the_view_scrolled_up_keeps_the_channel_unread() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        scroll_up(&root, cx, 30);
        root.update(cx, |root, cx| {
            drain(&mut queue);
            newest_page(root, DM, LAST + 1, cx);
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST));
            assert_eq!(acks(&mut queue, DM), Vec::<Id>::new());
        });
    });
}

#[test]
fn a_fresh_page_arriving_during_the_landing_is_loaded_and_the_landing_goes_on() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        cx.update(|window, _| window.activate_window());
        root.update(cx, |root, cx| {
            root.stores.read_states.ack_local(DM, LAST - 40, false);
            root.notification_focused = true;
            root.select_home(Some(DM));
            // The page kept from before (`DeliverThenFetch`), then the server's answer with a newer message.
            newest_page(root, DM, LAST, cx);
            assert!(root.jump_pending());
            newest_page(root, DM, LAST + 1, cx);
            assert_eq!(root.stores.messages[&DM].last().unwrap().id, LAST + 1);
            assert!(root.jump_pending());
            drain(&mut queue);
            cx.notify();
        });
        run_frames(cx);
        root.update(cx, |root, _| {
            assert!(!root.jump_pending());
            assert!(!root.is_at_bottom());
            assert_eq!(root.stores.read_states.acked(DM, 0), LAST - 40);
            assert_eq!(root.divider_after(), Some(LAST - 40));
            assert_eq!(acks(&mut queue, DM), Vec::<Id>::new());
        });
    });
}

#[test]
fn the_first_ready_of_the_run_lands_the_open_channel_on_its_line() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        cx.update(|window, _| window.activate_window());
        root.update(cx, |root, cx| {
            root.notification_focused = true;
            root.stores.read_states.ack_local(DM, LAST, false);
            root.select_home(Some(DM));
            // The page from before READY, read.
            newest_page(root, DM, LAST, cx);
            assert!(!root.jump_pending());
            let mut ready = ready();
            ready["read_state"] = json!({"entries": [
                {"id": DM.to_string(), "last_message_id": (LAST - 40).to_string(), "mention_count": 0},
            ]});
            dispatch(root, "READY", ready, cx);
            newest_page(root, DM, LAST, cx);
            assert!(root.jump_pending());
            assert_eq!(root.divider_after(), Some(LAST - 40));
        });
    });
}

/// Whether a post of a message in `channel` was queued since the last drain.
fn sent_to(queue: &mut RequestQueue, channel: Id) -> bool {
    drain(queue)
        .into_iter()
        .any(|request| matches!(request, Request::SendLocal { channel: to, .. } if to == channel))
}

/// The open DM cut off from its newest message with the page of the present on its way (`loadStart` with a jump).
fn load_the_present(root: &mut Root) {
    let window = root.stores.windows.get_mut(&DM).unwrap();
    window.has_more_after = true;
    window.loading_more = true;
    window.ready = false;
}

#[test]
fn a_send_while_the_present_loads_waits_for_the_page_and_shows_its_row() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            load_the_present(root);
            drain(&mut queue);
            root.start_local_send(DM, "hello".into(), Vec::new(), None, Vec::new());
            // Module 138399 `whenReady`: the message waits for the channel's page.
            assert!(!sent_to(&mut queue, DM));
            let spec = dc_state::message_window::FetchSpec {
                channel: DM,
                limit: 50,
                jump: Some(dc_state::message_window::Jump::to_present()),
                ..Default::default()
            };
            root.update(
                Update::MessagesLoaded {
                    spec,
                    page: page(DM, 50),
                },
                cx,
            );
            assert!(root.stores.messages[&DM].last().unwrap().id > LAST);
            assert!(sent_to(&mut queue, DM));
        });
    });
    // Only that channel waits.
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, _| {
            load_the_present(root);
            drain(&mut queue);
            root.start_local_send(DM, "hello".into(), Vec::new(), None, Vec::new());
            root.start_local_send(CHAT, "elsewhere".into(), Vec::new(), None, Vec::new());
            assert!(sent_to(&mut queue, CHAT));
        });
    });
    // A page that fails lets it go.
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        root.update(cx, |root, cx| {
            load_the_present(root);
            drain(&mut queue);
            root.start_local_send(DM, "hello".into(), Vec::new(), None, Vec::new());
            assert!(!sent_to(&mut queue, DM));
            root.update(Update::MessagesFailed { channel: DM }, cx);
            assert!(sent_to(&mut queue, DM));
        });
    });
}

#[test]
fn a_thread_beside_the_chat_scrolled_up_keeps_its_newest_messages() {
    with_window(|cx| {
        let (root, _queue, cx) = root(cx);
        open_thread_side(&root, cx, 50);
        root.update(cx, |root, cx| {
            root.side_view(SideKind::Thread)
                .unwrap()
                .list
                .scroll_to(gpui::ListOffset {
                    item_ix: 0,
                    offset_in_item: gpui::px(0.),
                });
            for arrived in 1..=80 {
                dispatch(root, "MESSAGE_CREATE", message(LAST + arrived, THREAD, OTHER), cx);
            }
            let window = &root.stores.windows[&THREAD];
            assert!(!window.has_more_after);
            assert_eq!(root.stores.messages[&THREAD].last().unwrap().id, LAST + 80);
            assert_eq!(root.stores.messages[&THREAD].first().unwrap().id, LAST - 49);
        });
    });
}

#[test]
fn an_own_send_reads_the_channel_locally_and_an_upload_waits_for_its_message() {
    with_window(|cx| {
        let (root, mut queue, cx) = root(cx);
        read_dm(&root, cx);
        scroll_up(&root, cx, 30);
        root.update(cx, |root, cx| {
            dispatch(root, "MESSAGE_CREATE", message(LAST + 1, DM, OTHER), cx);
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert!(root.stores.is_unread(DM));
            drain(&mut queue);
            // A send with files is not dispatched before its message exists (module 138399 `eagerDispatch`).
            let upload = crate::net::Upload {
                path: "missing.png".into(),
                ..Default::default()
            };
            root.start_local_send(DM, String::new(), vec![upload], None, Vec::new());
            assert!(root.stores.is_unread(DM));
            assert_eq!(root.keys.pending_live_read, Some((ME, DM)));
            assert_eq!(root.divider_after(), Some(LAST));
            // A message of text alone is read at once, locally (module 218461 `eZ`, `local: true`).
            root.start_local_send(DM, "hello".into(), Vec::new(), None, Vec::new());
            assert!(!root.stores.is_unread(DM));
            assert_eq!(root.keys.pending_live_read, None);
            assert_eq!(root.divider_after(), None);
            assert_eq!(acks(&mut queue, DM), Vec::<Id>::new());
        });
    });
}
