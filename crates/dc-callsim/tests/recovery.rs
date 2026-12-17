//! The voice connection recovering by itself, through the real client code (`dc-voice`) against the simulated voice
//! server: a dropped control socket resumes (op 7, op 9), a socket that went silent is found by the expedited
//! heartbeat of a network event, a Stage channel connects at DAVE protocol version 0 (and a voice channel refuses
//! it), and a session the server dropped connects again on the same endpoint and token, with no new voice server.
use dc_callsim::server::{Ticket, VoiceServer};
use dc_voice::reconnect::{Next, Reconnect};
use dc_voice::{Controls, DisconnectReason, Event, Join, RtcState, SystemEvent};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ROOM: (u64, u64) = (7000, 7001);

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
}

/// One participant: its events, newest last, and how many connections it opened.
#[derive(Clone, Default)]
struct Log {
    events: Arc<Mutex<Vec<Event>>>,
    connects: Arc<Mutex<u32>>,
}

impl Log {
    fn count(&self, wanted: &Event) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| *event == wanted)
            .count()
    }
    fn any(&self, wanted: impl Fn(&Event) -> bool) -> bool {
        self.events.lock().unwrap().iter().any(wanted)
    }
    fn connects(&self) -> u32 {
        *self.connects.lock().unwrap()
    }
}

async fn wait(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < limit, "{what} within {limit:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `label` joins the room on `server` and, as `RTCConnection` does, connects again after every end it did not ask
/// for, on the same endpoint and token.
fn join(server: &Arc<VoiceServer>, label: &str, user: u64, stage: bool) -> (Controls, Log) {
    let session = format!("session-{label}");
    let token = server.issue(Ticket {
        user,
        session: session.clone(),
        server_id: ROOM.0,
        channel_id: ROOM.1,
        label: label.to_owned(),
    });
    let endpoint = server.endpoint();
    let controls = Controls::new();
    let log = Log::default();
    let (running, record) = (controls.clone(), log.clone());
    tokio::spawn(async move {
        let mut reconnect = Reconnect::new();
        let rtc_connection_id = dc_voice::rtc_connection_id();
        loop {
            *record.connects.lock().unwrap() += 1;
            let join = Join {
                endpoint: endpoint.clone(),
                token: token.clone(),
                session_id: session.clone(),
                server_id: ROOM.0,
                channel_id: ROOM.1,
                user_id: user,
                stage,
                rtc_connection_id: rtc_connection_id.clone(),
                report_no_route: reconnect.report_no_route(),
            };
            let (task, mut events) = dc_voice::connect(join, &running);
            let mut ended = None;
            while let Some(event) = events.recv().await {
                match &event {
                    Event::ProtocolSelected => reconnect.routed(),
                    Event::Connected => reconnect.secured(),
                    Event::Disconnected { reason } => ended = Some(reason.clone()),
                    _ => {}
                }
                record.events.lock().unwrap().push(event);
            }
            let _ = task.await;
            let Some(reason) = ended else { return };
            let next = reconnect.after(&reason, &mut rand::rng());
            match next {
                Next::Retry(delay) => tokio::time::sleep(delay).await,
                Next::Stop => return,
            }
        }
    });
    (controls, log)
}

fn start() -> (tokio::runtime::Runtime, Arc<VoiceServer>) {
    dc_voice::sim::activate();
    let runtime = runtime();
    let server = runtime.block_on(VoiceServer::start()).unwrap();
    (runtime, server)
}

#[test]
fn a_dropped_control_socket_resumes_the_same_session() {
    let (runtime, server) = start();
    runtime.block_on(async {
        let (a, a_log) = join(&server, "a", 3001, false);
        let (b, b_log) = join(&server, "b", 3002, false);
        wait("both connect", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1 && b_log.count(&Event::Connected) == 1
        })
        .await;
        // A resumable close: the client keeps UDP and DAVE and sends op 7.
        assert_eq!(server.close("a", false, 4000), 1);
        wait("a resumes", Duration::from_secs(15), || {
            server.resumes() == 1
        })
        .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(a_log.connects(), 1, "no new connection: {:?}", server.log());
        assert!(!a_log.any(|event| matches!(event, Event::Disconnected { .. })));
        assert!(!b_log.any(|event| matches!(event, Event::ClientDisconnected { .. })));
        a.disconnect();
        b.disconnect();
    });
}

#[test]
fn a_network_event_finds_a_silent_socket_with_an_expedited_heartbeat() {
    let (runtime, server) = start();
    // Without the expedited heartbeat, a silent socket is found only one minute later.
    server.set_heartbeat_interval(60_000.0);
    runtime.block_on(async {
        let (a, a_log) = join(&server, "a", 3101, false);
        wait("a connects", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1
        })
        .await;
        server.set_acks_muted(true);
        let asked = Instant::now();
        a.system_event(SystemEvent::NetworkOnline);
        wait("the socket drops", Duration::from_secs(8), || {
            server
                .log()
                .iter()
                .any(|line| line.contains("socket dropped"))
        })
        .await;
        let found = asked.elapsed();
        assert!(
            found >= Duration::from_millis(4900) && found < Duration::from_secs(8),
            "the 5 s expedited deadline: {found:?}"
        );
        server.set_acks_muted(false);
        wait("a resumes", Duration::from_secs(15), || {
            server.resumes() == 1
        })
        .await;
        assert_eq!(a_log.connects(), 1);
        a.disconnect();
    });
}

#[test]
fn going_offline_gives_the_socket_fifteen_seconds() {
    let (runtime, server) = start();
    server.set_heartbeat_interval(60_000.0);
    runtime.block_on(async {
        let (a, a_log) = join(&server, "a", 3201, false);
        wait("a connects", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1
        })
        .await;
        server.set_acks_muted(true);
        let asked = Instant::now();
        a.system_event(SystemEvent::NetworkOffline);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(
            !server
                .log()
                .iter()
                .any(|line| line.contains("socket dropped")),
            "still within the 15 s offline deadline"
        );
        wait("the socket drops", Duration::from_secs(10), || {
            server
                .log()
                .iter()
                .any(|line| line.contains("socket dropped"))
        })
        .await;
        assert!(asked.elapsed() >= Duration::from_millis(14_900));
        server.set_acks_muted(false);
        wait("a resumes", Duration::from_secs(15), || {
            server.resumes() == 1
        })
        .await;
        a.disconnect();
    });
}

#[test]
fn a_stage_channel_connects_at_dave_version_zero_and_a_voice_channel_refuses_it() {
    let (runtime, server) = start();
    server.set_dave_version(0);
    // a speaks a tone; b's speaker measures it.
    dc_voice::sim::set_plan(
        "session-a",
        dc_voice::sim::Plan {
            tone_hz: Some(440.0),
            level: 0.5,
            ..Default::default()
        },
    );
    dc_voice::sim::set_plan(
        "session-b",
        dc_voice::sim::Plan {
            listen_hz: vec![440.0],
            ..Default::default()
        },
    );
    runtime.block_on(async {
        let (a, a_log) = join(&server, "a", 3301, true);
        let (b, b_log) = join(&server, "b", 3302, true);
        wait("both connect unencrypted", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1 && b_log.count(&Event::Connected) == 1
        })
        .await;
        assert!(a_log.any(|event| *event == Event::State(RtcState::RtcConnected)));
        assert!(
            !a_log.any(|event| matches!(event, Event::PrivacyCode(_))),
            "no DAVE group, no privacy code"
        );
        // Media flows between them without end-to-end encryption.
        wait("b hears a", Duration::from_secs(10), || {
            dc_voice::sim::report("session-b").audible > 25
        })
        .await;
        // A voice channel (not Stage) refuses version 0: 4804, then the MLS failure backoff.
        let (c, c_log) = join(&server, "c", 3303, false);
        wait("c refuses the downgrade", Duration::from_secs(20), || {
            c_log.any(|event| {
                *event
                    == Event::Disconnected {
                        reason: DisconnectReason::Closed(4804),
                    }
            })
        })
        .await;
        a.disconnect();
        b.disconnect();
        c.disconnect();
    });
}

#[test]
fn a_dropped_session_connects_again_on_the_same_server_without_a_voice_server_update() {
    let (runtime, server) = start();
    runtime.block_on(async {
        let (a, a_log) = join(&server, "a", 3401, false);
        wait("a connects", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1
        })
        .await;
        // 4006 cannot be resumed; no VOICE_SERVER_UPDATE follows in this world.
        assert_eq!(server.close("a", false, 4006), 1);
        wait("a connects again", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 2
        })
        .await;
        assert_eq!(a_log.connects(), 2);
        assert!(a_log.any(|event| {
            *event
                == Event::Disconnected {
                    reason: DisconnectReason::Closed(4006),
                }
        }));
        assert_eq!(
            server
                .log()
                .iter()
                .filter(|line| line.contains("ticket for a"))
                .count(),
            1,
            "the same token: {:?}",
            server.log()
        );
        a.disconnect();
    });
}

#[test]
fn audio_only_call_measures_outbound_packet_loss_from_twcc_and_rr() {
    let (runtime, server) = start();
    dc_voice::sim::set_plan(
        "session-loss-a",
        dc_voice::sim::Plan {
            tone_hz: Some(440.0),
            level: 0.5,
            ..Default::default()
        },
    );
    dc_voice::sim::set_plan(
        "session-loss-b",
        dc_voice::sim::Plan {
            listen_hz: vec![440.0],
            ..Default::default()
        },
    );
    runtime.block_on(async {
        server.set_feedback(dc_callsim::Feedback {
            transport_cc: true,
            receiver_reports: false,
            remb: false,
        });
        let (a, a_log) = join(&server, "loss-a", 3501, false);
        let (b, b_log) = join(&server, "loss-b", 3502, false);
        wait("both peers connect", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1 && b_log.count(&Event::Connected) == 1
        })
        .await;

        // 1. Audio-only TWCC feedback (RR disabled) measures 25% uplink loss.
        server.set_shape(
            "loss-a",
            dc_callsim::Shape {
                loss_percent: 25.0,
                ..Default::default()
            },
            dc_callsim::Shape::default(),
        );
        wait("TWCC reports outbound loss >= 5%", Duration::from_secs(10), || {
            a_log.any(|event| matches!(event, Event::OutboundLoss { percent: Some(percent) } if *percent >= 5.0))
        })
        .await;

        // 2. Clearing uplink loss recovers outbound loss back below 5%.
        let mark = a_log.events.lock().unwrap().len();
        server.set_shape(
            "loss-a",
            dc_callsim::Shape::default(),
            dc_callsim::Shape::default(),
        );
        wait("outbound loss recovers below 5%", Duration::from_secs(10), || {
            a_log.events.lock().unwrap()[mark..]
                .iter()
                .any(|event| matches!(event, Event::OutboundLoss { percent: Some(percent) } if *percent < 5.0))
        })
        .await;

        // 3. RTCP Receiver Reports alone (TWCC disabled) also report uplink loss.
        server.set_feedback(dc_callsim::Feedback {
            transport_cc: false,
            receiver_reports: true,
            remb: false,
        });
        let mark_rr = a_log.events.lock().unwrap().len();
        server.set_shape(
            "loss-a",
            dc_callsim::Shape {
                loss_percent: 25.0,
                ..Default::default()
            },
            dc_callsim::Shape::default(),
        );
        wait("RR reports outbound loss >= 5%", Duration::from_secs(10), || {
            a_log.events.lock().unwrap()[mark_rr..]
                .iter()
                .any(|event| matches!(event, Event::OutboundLoss { percent: Some(percent) } if *percent >= 5.0))
        })
        .await;

        // No feedback while speech still flows is unknown, never a reported 0%.
        let absent = a_log.events.lock().unwrap().len();
        server.set_feedback(dc_callsim::Feedback {
            transport_cc: false, receiver_reports: false, remb: false,
        });
        wait("uplink measurement expires", Duration::from_secs(12), || {
            a_log.events.lock().unwrap()[absent..].iter()
                .any(|e| matches!(e, Event::OutboundLoss { percent: None }))
        }).await;
        let restored = a_log.events.lock().unwrap().len();
        server.set_shape("loss-a", Default::default(), Default::default());
        server.set_feedback(dc_callsim::Feedback {
            transport_cc: true, receiver_reports: true, remb: false,
        });
        wait("feedback resumes", Duration::from_secs(10), || {
            a_log.events.lock().unwrap()[restored..].iter()
                .any(|e| matches!(e, Event::OutboundLoss { percent: Some(p) } if *p < 5.))
        }).await;

        // Drop only the path from the server to the listener. No outgoing
        // packet from that listener needs to be lost for the receiving row to rise.
        let baseline = b_log.events.lock().unwrap().len();
        server.set_shape("loss-b", Default::default(), dc_callsim::Shape {
            loss_percent: 25., ..Default::default()
        });
        wait("listener detects inbound loss", Duration::from_secs(10), || {
            b_log.events.lock().unwrap()[baseline..].iter()
                .any(|e| matches!(e, Event::InboundAudioLoss { percent: Some(p) } if *p >= 5.))
        }).await;
        let clean = b_log.events.lock().unwrap().len();
        server.set_shape("loss-b", Default::default(), Default::default());
        wait("listener recovers", Duration::from_secs(10), || {
            b_log.events.lock().unwrap()[clean..].iter()
                .any(|e| matches!(e, Event::InboundAudioLoss { percent: Some(p) } if *p < 5.))
        }).await;

        a.disconnect();
        b.disconnect();
    });
}

#[test]
fn superseded_transition_does_not_block_call_sending_or_watched_stream() {
    use dc_callsim::world::{Setup, Sim};

    let sim = Sim::start(
        Setup {
            me: 1900,
            my_session: "test-superseded".into(),
            guild: 0,
            channel: 3900,
            people: vec![3901, 3902, 3903, 3904],
        },
        Arc::new(|_, _| {}),
    )
    .unwrap();
    let poll = |what: &str, limit: Duration, mut done: Box<dyn FnMut() -> bool>| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < limit, "{what} within {limit:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    sim.peer_add("a", false);
    sim.peer_add("b", false);
    poll(
        "a and b connect",
        Duration::from_secs(15),
        Box::new(|| sim.peer_connected("a") && sim.peer_connected("b")),
    );

    // a sends camera video and b goes live while a watches.
    sim.peer_camera("a", true);
    sim.peer_stream_start("b", 320, 180, 30, dc_media::sim::Content::Motion);
    std::thread::sleep(Duration::from_millis(300));
    sim.peer_watch("a", "b");
    poll(
        "initial camera and stream frames arrive",
        Duration::from_secs(15),
        Box::new(|| {
            sim.peer_summary("b", "a", "camera", Duration::from_secs(60))
                .is_some_and(|s| s.pictures > 5)
                && sim
                    .peer_summary("a", "b", "stream", Duration::from_secs(60))
                    .is_some_and(|s| s.pictures > 5)
        }),
    );

    // Call: prepare transition 5 (skip Op 22), then prepare and execute transition 6.
    sim.skip_next_call_transition(5);
    sim.peer_add("c", false);
    std::thread::sleep(Duration::from_millis(500));
    sim.peer_add("d", false);
    poll(
        "c and d connect after transition 6 executes",
        Duration::from_secs(15),
        Box::new(|| sim.peer_connected("c") && sim.peer_connected("d")),
    );
    let cam_before = sim
        .peer_summary("b", "a", "camera", Duration::from_secs(60))
        .map_or(0, |s| s.pictures);
    poll(
        "a's camera sending keeps flowing after superseded call transition 5",
        Duration::from_secs(10),
        Box::new(|| {
            sim.peer_summary("b", "a", "camera", Duration::from_secs(60))
                .is_some_and(|s| s.pictures > cam_before + 10)
        }),
    );

    // Watched stream: prepare transition 5 (skip Op 22), then prepare and execute transition 6.
    sim.skip_next_stream_transition(5);
    sim.peer_watch("c", "b");
    std::thread::sleep(Duration::from_millis(500));
    sim.peer_watch("d", "b");
    let stream_before = sim
        .peer_summary("a", "b", "stream", Duration::from_secs(60))
        .map_or(0, |s| s.pictures);
    poll(
        "watched stream keeps flowing after superseded stream transition 5",
        Duration::from_secs(15),
        Box::new(|| {
            sim.peer_summary("a", "b", "stream", Duration::from_secs(60))
                .is_some_and(|s| s.pictures > stream_before + 10)
                && sim
                    .peer_summary("d", "b", "stream", Duration::from_secs(60))
                    .is_some_and(|s| s.pictures > 5)
        }),
    );
}

#[test]
fn a_colliding_audio_ssrc_is_refused_without_ending_the_call() {
    let (runtime, server) = start();
    dc_voice::sim::set_plan(
        "session-col-a",
        dc_voice::sim::Plan {
            tone_hz: Some(440.0),
            level: 0.5,
            ..Default::default()
        },
    );
    dc_voice::sim::set_plan(
        "session-col-b",
        dc_voice::sim::Plan {
            listen_hz: vec![440.0],
            ..Default::default()
        },
    );
    runtime.block_on(async {
        let (a, a_log) = join(&server, "col-a", 3601, false);
        let (b, b_log) = join(&server, "col-b", 3602, false);
        let (c, c_log) = join(&server, "col-c", 3603, false);
        wait("all three connect", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1
                && b_log.count(&Event::Connected) == 1
                && c_log.count(&Event::Connected) == 1
        })
        .await;
        wait("b hears a before collision", Duration::from_secs(10), || {
            dc_voice::sim::report("session-col-b").audible > 10
        })
        .await;
        let alice_ssrc = server
            .reports()
            .into_iter()
            .find(|r| r.label == "col-a")
            .expect("alice report")
            .audio_ssrc;
        assert_ne!(alice_ssrc, 0);

        // Deliver both Op 5 and Op 12 claiming Carol owns Alice's audio SSRC.
        assert_eq!(
            server.send_text(
                "col-b",
                5,
                serde_json::json!({"user_id": "3603", "ssrc": alice_ssrc, "speaking": 1}),
            ),
            1
        );
        assert_eq!(
            server.send_text(
                "col-b",
                12,
                serde_json::json!({
                    "user_id": "3603",
                    "audio_ssrc": alice_ssrc,
                    "video_ssrc": 0,
                    "rtx_ssrc": 0,
                    "streams": [],
                }),
            ),
            1
        );

        let before = dc_voice::sim::report("session-col-b").audible;
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(
            !b_log.any(|e| matches!(e, Event::Disconnected { .. })),
            "colliding SSRC must not end the call: {:?}",
            b_log.events.lock().unwrap()
        );
        assert_eq!(b_log.connects(), 1);
        assert!(
            dc_voice::sim::report("session-col-b").audible > before + 5,
            "alice must stay audible after colliding SSRC is refused"
        );

        a.disconnect();
        b.disconnect();
        c.disconnect();
    });
}

#[test]
fn stage_channel_admits_unannounced_speaker_while_unencrypted() {
    let (runtime, server) = start();
    server.set_dave_version(0);
    server.set_suppress_client_connect(true);
    dc_voice::sim::set_plan(
        "session-stage-a",
        dc_voice::sim::Plan {
            tone_hz: Some(440.0),
            level: 0.5,
            ..Default::default()
        },
    );
    dc_voice::sim::set_plan(
        "session-stage-b",
        dc_voice::sim::Plan {
            listen_hz: vec![440.0],
            ..Default::default()
        },
    );
    runtime.block_on(async {
        let (a, a_log) = join(&server, "stage-a", 3701, true);
        let (b, b_log) = join(&server, "stage-b", 3702, true);
        wait("both connect to stage", Duration::from_secs(20), || {
            a_log.count(&Event::Connected) == 1 && b_log.count(&Event::Connected) == 1
        })
        .await;
        // Without Op 11 CLIENTS_CONNECT, an unencrypted Stage channel must still admit Op 5, Op 12, and audio.
        wait("b hears unannounced stage speaker a", Duration::from_secs(5), || {
            dc_voice::sim::report("session-stage-b").audible > 20
        })
        .await;
        a.disconnect();
        b.disconnect();
    });
}

#[test]
fn stage_go_live_stream_sends_and_watches_at_dave_version_zero() {
    let sim = dc_callsim::Sim::start(
        dc_callsim::Setup {
            me: 6100,
            my_session: "stage-stream-v0".into(),
            guild: 0,
            channel: 6101,
            people: vec![6102, 6103],
        },
        Arc::new(|_, _| {}),
    )
    .unwrap();
    sim.set_stream_dave_version(0);
    sim.peer_add("sharer", false);
    sim.peer_add("viewer", false);
    let poll = |what: &str, limit: Duration, done: Box<dyn Fn() -> bool>| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < limit, "{what} within {limit:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    poll(
        "sharer and viewer connect",
        Duration::from_secs(15),
        Box::new(|| sim.peer_connected("sharer") && sim.peer_connected("viewer")),
    );
    let tone = dc_voice::sim::plan(&sim.peer_session("sharer").unwrap())
        .share_tone_hz
        .expect("sharer plan has a stream audio tone");
    let heard = || {
        let session = sim.peer_session("viewer").unwrap();
        dc_voice::sim::report(&session)
            .tones
            .iter()
            .find(|(hz, _)| *hz == tone)
            .map_or(0.0, |(_, level)| *level)
    };

    sim.peer_stream_start("sharer", 320, 180, 30, dc_media::sim::Content::Motion);
    std::thread::sleep(Duration::from_millis(300));
    sim.peer_watch("viewer", "sharer");
    poll(
        "viewer decodes unencrypted stage Go Live video and hears stream audio",
        Duration::from_secs(6),
        Box::new(|| {
            sim.peer_summary("viewer", "sharer", "stream", Duration::from_secs(60))
                .is_some_and(|s| s.pictures > 5)
                && heard() > 0.02
        }),
    );

    sim.peer_leave("viewer");
    sim.peer_leave("sharer");
}

#[test]
fn encrypted_go_live_stream_sends_no_media_before_group_is_ready() {
    let sim = dc_callsim::Sim::start(
        dc_callsim::Setup {
            me: 6200,
            my_session: "encrypted-stream-v1".into(),
            guild: 0,
            channel: 6201,
            people: vec![6202, 6203],
        },
        Arc::new(|_, _| {}),
    )
    .unwrap();
    sim.peer_add("sharer", false);
    sim.peer_add("viewer", false);
    let poll = |what: &str, limit: Duration, done: Box<dyn Fn() -> bool>| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < limit, "{what} within {limit:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    poll(
        "sharer and viewer connect",
        Duration::from_secs(15),
        Box::new(|| sim.peer_connected("sharer") && sim.peer_connected("viewer")),
    );

    // Start an encrypted (v1) Go Live stream with no watcher yet: MLS group is not ready.
    sim.peer_stream_start("sharer", 320, 180, 30, dc_media::sim::Content::Motion);
    poll(
        "sharer stream announces video source to server",
        Duration::from_secs(10),
        Box::new(|| sim.conn_report("sharer", true).is_some_and(|r| r.video)),
    );
    std::thread::sleep(Duration::from_millis(800));
    let before = sim.conn_report("sharer", true).expect("sharer stream report");
    assert_eq!(
        before.series.video_in.iter().sum::<u64>(),
        0,
        "encrypted stream must not send video before DAVE group is ready"
    );
    assert_eq!(
        before.series.audio_in.iter().sum::<u64>(),
        0,
        "encrypted stream must not send audio before DAVE group is ready"
    );

    // Once a viewer joins and the MLS group becomes ready, media flows.
    sim.peer_watch("viewer", "sharer");
    poll(
        "viewer decodes encrypted Go Live video once group is ready",
        Duration::from_secs(15),
        Box::new(|| {
            sim.peer_summary("viewer", "sharer", "stream", Duration::from_secs(60))
                .is_some_and(|s| s.pictures > 5)
        }),
    );

    sim.peer_leave("viewer");
    sim.peer_leave("sharer");
}
