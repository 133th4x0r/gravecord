//! Clicks on unlocked overlay widgets, titles, toolbar, and background, plus locked click-through.
use super::Root;
use crate::net::request_channel;
use dc_overlay::menus::Menu;
use dc_overlay::zones;
use gpui::{
    Entity, IntoElement, Modifiers, MouseButton, Render, TestAppContext, Window, div, point,
    prelude::*, px, size,
};

struct Host(Entity<Root>);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let body = self
            .0
            .update(cx, |root, cx| root.overlay_body(1280., 720., window, cx));
        div().w(px(1280.)).h(px(720.)).child(body)
    }
}

fn window_test(test: fn(&mut TestAppContext)) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let mut app = TestAppContext::single();
            test(&mut app);
            app.run_until_parked();
            app.update(|cx| cx.quit());
            app.run_until_parked();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn unlocked_widgets_block_overlay_background_and_locked_passes_through() {
    window_test(|app| {
        let (requests, _queue) = request_channel();
        let (updates, _) = tokio::sync::mpsc::unbounded_channel();
        let root = app.new(|cx| Root::new(requests, updates, cx));
        root.update(app, |root, cx| {
            root.stores.current_user = Some(
                dc_state::User::from_value(&serde_json::json!({
                    "id": "1",
                    "username": "tester"
                }))
                .unwrap(),
            );
            root.overlay_change_layout(|layout| {
                layout.reset(&mut super::new_widget_id);
                true
            });
            root.script_overlay(&["global", "on"], cx);
            root.script_overlay(&["game", "on"], cx);
            root.script_overlay(&["demo"], cx);
            assert!(
                root.overlay_target().is_some(),
                "overlay demo target not active"
            );
            root.overlay.locked = false;
            root.overlay.show_widgets = true;
            cx.notify();
        });

        let shown = root.clone();
        let (_, cx) = app.add_window_view(|_, cx| {
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            Host(shown)
        });
        cx.simulate_resize(size(px(1280.), px(720.)));
        cx.run_until_parked();

        let widget = cx
            .debug_bounds("overlay-widget-VOICE_V3")
            .expect("no overlay widget bounds");
        let title = cx
            .debug_bounds("overlay-title-VOICE_V3")
            .expect("no overlay widget title bounds");
        let browse = cx
            .debug_bounds("overlay-widgets-browse-button")
            .expect("no overlay browse button");

        // Left and right presses on a widget's empty corner must not lock the overlay or open background menu.
        let corner = point(widget.left() + px(4.), widget.top() + px(4.));
        cx.simulate_click(corner, Modifiers::none());
        cx.simulate_mouse_down(corner, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(corner, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert!(!root.overlay.locked, "widget press locked overlay");
            assert!(
                root.overlay.menu.is_none(),
                "widget right press opened background menu"
            );
        });

        // Left and right presses on a widget title pill must not lock the overlay or open background menu.
        cx.simulate_click(title.center(), Modifiers::none());
        cx.simulate_mouse_down(title.center(), MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(title.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert!(!root.overlay.locked, "title pill press locked overlay");
            assert!(
                root.overlay.menu.is_none(),
                "title pill right press opened background menu"
            );
        });

        // Right press on a toolbar button must not open the background menu.
        cx.simulate_mouse_down(browse.center(), MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(browse.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert!(
                root.overlay.menu.is_none(),
                "toolbar right press opened background menu"
            );
        });

        // Empty background right press still opens the background menu, and left press still locks the overlay.
        let empty_bg = point(px(640.), px(520.));
        cx.simulate_mouse_down(empty_bg, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(empty_bg, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert_eq!(
                root.overlay.menu.as_ref().map(|m| m.kind),
                Some(Menu::Background),
                "empty background right press did not open background menu"
            );
        });

        // Dismiss the background menu, then verify left press on empty background locks the overlay.
        root.update(cx, |root, cx| {
            root.overlay.menu = None;
            cx.notify();
        });
        cx.run_until_parked();

        cx.simulate_click(empty_bg, Modifiers::none());
        cx.run_until_parked();
        root.read_with(cx, |root, _| {
            assert!(root.overlay.locked, "empty background click did not lock overlay");
            assert_eq!(
                root.overlay_hit(640., 520.),
                zones::Hit::Through,
                "locked overlay did not pass clicks outside zones through to the game"
            );
        });
    });
}

struct MainBlank;

impl Render for MainBlank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

#[test]
fn unlocked_text_notification_click_acks_jumps_and_focuses_main_window() {
    window_test(|app| {
        let (requests, mut queue) = request_channel();
        let (updates, _) = tokio::sync::mpsc::unbounded_channel();
        let root = app.new(|cx| Root::new(requests, updates, cx));
        let main = app.add_window(|_, _| MainBlank);
        main.update(app, |_, window, _| {
            super::super::memory_release::watch_window(&root, window);
        })
        .unwrap();

        root.update(app, |root, cx| {
            root.stores.dispatch(
                "READY",
                &serde_json::json!({
                    "user": {"id": "1", "username": "me"},
                    "guilds": [{
                        "id": "10",
                        "name": "Guild",
                        "channels": [
                            {"id": "99", "type": 0, "name": "other"},
                            {"id": "100", "type": 0, "name": "general"}
                        ]
                    }],
                    "users": [{"id": "2", "username": "alice"}]
                }),
            );
            root.select(10, Some(99));
            root.overlay.chat_variant = Some(None);
            root.script_overlay(&["global", "on"], cx);
            root.script_overlay(&["game", "on"], cx);
            root.script_overlay(&["demo"], cx);
            root.overlay.shown = Some((
                dc_overlay::decision::Rect {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 720,
                },
                true,
            ));
            let author = root.stores.users[&2].clone();
            root.overlay_text_notice(
                100,
                Some(555),
                &author,
                "alice".to_owned(),
                "hello there".to_owned(),
                cx,
            );
            cx.notify();
        });

        let shown = root.clone();
        let (_, overlay_cx) = app.add_window_view(|_, cx| {
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            Host(shown)
        });
        overlay_cx.update(|window, _| window.activate_window());
        overlay_cx.run_until_parked();
        while queue.try_recv().is_some() {}

        // Locked click: acks the message and unlocks without activating the main window.
        let id = root.read_with(overlay_cx, |root, _| root.overlay.notices.entries()[0].id);
        root.update(overlay_cx, |root, cx| {
            root.overlay.locked = true;
            root.overlay_toast_action(id, super::ToastAction::Click, cx);
        });
        overlay_cx.run_until_parked();
        let mut locked_reqs = Vec::new();
        while let Some(req) = queue.try_recv() {
            locked_reqs.push(req);
        }
        root.read_with(overlay_cx, |root, _| {
            assert!(!root.overlay.locked, "locked text click should unlock");
            assert_eq!(
                root.stores.read_states.states.get(&100).map(|s| s.acked),
                Some(555),
                "locked text click should ack the message"
            );
            assert_eq!(
                root.channel,
                Some(99),
                "locked text click should not jump away from the current channel"
            );
        });
        assert!(
            locked_reqs.iter().any(|req| matches!(
                req,
                crate::net::Request::Ack {
                    channel: 100,
                    message: 555,
                    ..
                }
            )),
            "locked click should send Ack"
        );
        assert!(
            !main
                .update(overlay_cx, |_, window, _| window.is_window_active())
                .unwrap(),
            "locked click must not focus main window"
        );

        // Unlocked click: acks the message, selects the channel, jumps to the message, and focuses the main window.
        root.update(overlay_cx, |root, cx| {
            root.overlay.locked = false;
            root.stores.read_states.states.remove(&100);
            root.overlay_toast_action(id, super::ToastAction::Click, cx);
        });
        overlay_cx.run_until_parked();
        let mut unlocked_reqs = Vec::new();
        while let Some(req) = queue.try_recv() {
            unlocked_reqs.push(req);
        }
        root.read_with(overlay_cx, |root, _| {
            assert_eq!(
                root.stores.read_states.states.get(&100).map(|s| s.acked),
                Some(555),
                "unlocked text click should ack the message"
            );
            assert_eq!(
                root.channel,
                Some(100),
                "unlocked text click should select the notification's channel"
            );
        });
        assert!(
            unlocked_reqs.iter().any(|req| matches!(
                req,
                crate::net::Request::Ack {
                    channel: 100,
                    message: 555,
                    ..
                }
            )),
            "unlocked click should send Ack"
        );
        assert!(
            unlocked_reqs.iter().any(|req| matches!(
                req,
                crate::net::Request::FetchMessages { spec }
                    if spec.channel == 100
                        && spec.jump.as_ref().is_some_and(|jump| jump.message_id == Some(555))
            )),
            "unlocked click should jump to message 555"
        );
        assert!(
            main.update(overlay_cx, |_, window, _| window.is_window_active())
                .unwrap(),
            "unlocked click should bring the main window to the front"
        );
    });
}

#[test]
fn activity_widget_handles_custom_status_local_fallback_alt_id_and_empty_frame() {
    window_test(|app| {
        let (requests, _queue) = request_channel();
        let (updates, _) = tokio::sync::mpsc::unbounded_channel();
        let root = app.new(|cx| Root::new(requests, updates, cx));

        let fg = |pid: u32, hwnd: isize| dc_overlay::decision::Foreground {
            pid,
            hwnd,
            client: dc_overlay::decision::Rect {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
            fullscreen: dc_overlay::decision::FullscreenType::BorderlessFullscreen,
            kind: dc_overlay::decision::WindowKind::Normal,
            root: hwnd,
        };
        let game = |pid: u32, id: Option<&str>, name: &str| dc_state::running_games::Game {
            pid: Some(pid),
            id: id.map(str::to_owned),
            name: Some(name.to_owned()),
            exe_path: format!("c:/games/{name}.exe"),
            ..Default::default()
        };

        root.update(app, |root, cx| {
            root.stores.dispatch(
                "READY",
                &serde_json::json!({
                    "user": {"id": "1", "username": "me"}
                }),
            );
            root.overlay_change_layout(|layout| {
                layout.reset(&mut super::new_widget_id);
                true
            });
            // Force chat experiment off so ACTIVITY is in the default layout.
            root.overlay.chat_variant = Some(None);
            root.overlay.locked = false;
            root.overlay.show_widgets = true;
            root.overlay.shown = Some((fg(42, 1).client, true));

            // Case 1: Custom status at raw index 0 + game at raw index 1.
            // Previously `visible_activities()` stripped custom status, shifting index 1 out of range.
            root.stores.dispatch(
                "PRESENCE_UPDATE",
                &serde_json::json!({
                    "user": { "id": "1" },
                    "status": "online",
                    "activities": [
                        { "type": 4, "name": "Custom Status", "state": "chilling" },
                        { "type": 0, "name": "Elden Ring", "application_id": "777", "details": "Limgrave" }
                    ]
                }),
            );
            root.overlay.demo = Some(super::Demo {
                foreground: fg(42, 1),
                game: game(42, Some("777"), "Elden Ring"),
            });
            root.overlay.focused = Some(fg(42, 1));
            cx.notify();
        });
        let shown = root.clone();
        let (_, cx) = app.add_window_view(|_, cx| {
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            Host(shown)
        });
        cx.simulate_resize(size(px(1280.), px(720.)));
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("overlay-activity-card").is_some(),
            "a custom status before the game must not shift or drop the game's card"
        );

        // Case 2: Invisible / activity sharing off (presence has no activities), fallback to unfiltered LocalActivityStore.
        root.update(cx, |root, cx| {
            root.stores.dispatch(
                "PRESENCE_UPDATE",
                &serde_json::json!({
                    "user": { "id": "1" },
                    "status": "invisible",
                    "activities": []
                }),
            );
            root.detect.local.update(
                1,
                Some(42),
                Some(serde_json::json!({
                    "type": 0,
                    "name": "Elden Ring",
                    "application_id": "777",
                    "details": "Caelid",
                    "flags": dc_overlay::nudge::FLAG_JOIN,
                    "party": {"id": "p1"}
                })),
                None,
            );
            // `_` of module 243612 reads `SelfPresenceStore` only: invisible, nothing is joinable.
            assert!(
                root.overlay_joinable_activity(Some("777")).is_none(),
                "the joinable activity must not come from the unfiltered local list"
            );
            cx.notify();
        });
        cx.refresh().unwrap();
        assert!(
            cx.debug_bounds("overlay-activity-card").is_some(),
            "while invisible the own card comes from the unfiltered local activity"
        );
        assert!(
            cx.debug_bounds("overlay-activity-invite").is_none(),
            "no Invite Friends while invisible"
        );

        // Case 3: Running game has id: None, RPC activity for PID provides altId ("888").
        root.update(cx, |root, cx| {
            root.overlay.demo = Some(super::Demo {
                foreground: fg(99, 2),
                game: game(99, None, "Indie Game"),
            });
            root.overlay.focused = Some(fg(99, 2));
            root.detect.local.update(
                2,
                Some(99),
                Some(serde_json::json!({
                    "type": 0,
                    "name": "Indie Game",
                    "application_id": "888"
                })),
                None,
            );
            assert_eq!(root.overlay_focused_gaming_id().as_deref(), Some("888"));
            assert!(
                root.overlay_activity_content(false, cx).is_some(),
                "RPC altId fallback should render when running game has no id"
            );

            // Case 4: Friend playing "888" whose user record is missing must not leave a lone divider.
            root.stores
                .relationships
                .insert(505, crate::ui::friends::RELATIONSHIP_FRIEND);
            root.stores.dispatch(
                "PRESENCE_UPDATE",
                &serde_json::json!({
                    "user": { "id": "505" },
                    "status": "online",
                    "activities": [
                        { "type": 0, "name": "Indie Game", "application_id": "888" }
                    ]
                }),
            );
            assert!(
                root.overlay_friends_playing("888", 12, false, cx).is_none(),
                "friends list with all missing user records must return None"
            );

            // A friend playing the game without an own activity: no content inventory here, so `tm` draws nothing.
            root.stores.users.insert(
                505,
                dc_state::User::from_value(&serde_json::json!({"id": "505", "username": "pal"}))
                    .unwrap(),
            );
            root.detect.local.clear();
            root.overlay.demo = Some(super::Demo {
                foreground: fg(99, 2),
                game: game(99, Some("888"), "Indie Game"),
            });
            assert_eq!(root.overlay_focused_gaming_id().as_deref(), Some("888"));
            assert!(
                root.overlay_friends_playing("888", 12, false, cx).is_some(),
                "the friend now has a row"
            );
            assert!(
                root.overlay_activity_content(false, cx).is_none(),
                "friends alone do not open the widget without the own activity"
            );

            // Case 5: Unlocked with no own activity and no friends still renders the 320x100 ACTIVITY dashed frame.
            root.detect.local.clear();
            root.overlay.demo = Some(super::Demo {
                foreground: fg(100, 3),
                game: game(100, Some("999"), "Empty Game"),
            });
            root.overlay.focused = Some(fg(100, 3));
            assert!(root.overlay_activity_content(false, cx).is_none());
            cx.notify();
        });
        cx.refresh().unwrap();
        assert!(
            cx.debug_bounds("overlay-activity-widget").is_none(),
            "empty activity widget should not render inner card"
        );
        let frame = cx
            .debug_bounds("overlay-widget-ACTIVITY")
            .expect("unlocked empty ACTIVITY widget should still render its 320x100 dashed frame");
        assert!(
            f32::from(frame.size.width) >= 320. && f32::from(frame.size.height) >= 100.,
            "ACTIVITY empty frame should be at least 320x100, got {:?}",
            frame.size
        );
    });
}
