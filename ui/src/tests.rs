//! Unit and socket-level tests for the UI state machine.
//!
//! Kept in their own file so `lib.rs` stays under the 600-line guardrail. They share the
//! crate's private surface on purpose: the outbox is not a public API.

use super::*;
use protocol::{
    DeviceInfo, DeviceRole, DeviceSlot, DeviceStatus, Metrics, ServiceEvent, ServiceEventBody,
    UiEvent,
};

fn event(seq: u64, body: ServiceEventBody) -> ServiceEvent {
    ServiceEvent {
        seq: Seq(seq),
        body,
    }
}

#[test]
fn a_snapshot_replaces_the_view_and_clears_the_resync_flag() {
    let mut s = State::default();
    s.apply(event(1, ServiceEventBody::Tick { elapsed_s: 5.0 }));
    s.needs_resync = true;
    s.apply(event(
        2,
        ServiceEventBody::Snapshot(SessionSnapshot {
            recording: RecordingState::Started,
            elapsed_s: 9.0,
            ..SessionSnapshot::default()
        }),
    ));
    assert_eq!(s.session.recording, RecordingState::Started);
    assert_eq!(s.session.elapsed_s, 9.0);
    assert!(!s.needs_resync);
    assert!(s.attached);
    assert_eq!(s.last_seq, Some(Seq(2)));
}

#[test]
fn a_gap_is_flagged_and_a_stale_event_is_dropped() {
    let mut s = State::default();
    s.apply(event(1, ServiceEventBody::Tick { elapsed_s: 1.0 }));
    s.apply(event(4, ServiceEventBody::Tick { elapsed_s: 4.0 }));
    assert!(s.needs_resync);
    s.apply(event(2, ServiceEventBody::Tick { elapsed_s: 2.0 }));
    assert_eq!(
        s.session.elapsed_s, 4.0,
        "a replayed event must not move the view back"
    );
}

#[test]
fn commands_queue_in_the_outbox_as_wire_commands() {
    let mut s = State::default();
    s.send(SessionCommand::StartRecording);
    assert_eq!(
        s.outbox,
        vec![Command::SendCommand(SessionCommand::StartRecording)]
    );
}

#[test]
fn a_sync_command_queues_as_a_sync_wire_command() {
    let mut s = State::default();
    s.send_sync(SyncCommand::Connect {
        service: protocol::SyncService::Strava,
    });
    assert_eq!(
        s.outbox,
        vec![Command::Sync(SyncCommand::Connect {
            service: protocol::SyncService::Strava,
        })]
    );
}

#[test]
fn a_sync_event_replaces_both_service_slots() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Sync(protocol::SyncSnapshot {
            strava: protocol::ServiceSync {
                auth: protocol::SyncAuthState::Connected,
                upload: protocol::SyncUploadState::Success,
                account: Some("Rider One".to_owned()),
                remote_id: Some("42".to_owned()),
            },
            intervals_icu: protocol::ServiceSync::default(),
        }),
    ));

    assert_eq!(s.sync().strava.account.as_deref(), Some("Rider One"));
    assert_eq!(s.sync().strava.auth, protocol::SyncAuthState::Connected);
    assert_eq!(s.sync().intervals_icu, protocol::ServiceSync::default());
}

#[test]
fn a_sync_row_offers_the_opposite_of_its_connection_state() {
    let disconnected = protocol::ServiceSync::default();
    assert_eq!(
        crate::settings::sync_command(&disconnected, protocol::SyncService::Strava),
        SyncCommand::Connect {
            service: protocol::SyncService::Strava,
        }
    );

    let connected = protocol::ServiceSync {
        auth: protocol::SyncAuthState::Connected,
        ..protocol::ServiceSync::default()
    };
    assert_eq!(
        crate::settings::sync_command(&connected, protocol::SyncService::IntervalsIcu),
        SyncCommand::Disconnect {
            service: protocol::SyncService::IntervalsIcu,
        }
    );

    let failed = protocol::ServiceSync {
        auth: protocol::SyncAuthState::Failed,
        ..protocol::ServiceSync::default()
    };
    assert_eq!(
        crate::settings::sync_command(&failed, protocol::SyncService::Strava),
        SyncCommand::Connect {
            service: protocol::SyncService::Strava,
        },
        "a failed account can retry without a disconnect first"
    );
}

#[test]
fn a_failure_detaches_and_drops_the_sequence_so_a_restarted_service_can_reattach() {
    let mut s = State::default();
    s.apply(event(7, ServiceEventBody::Tick { elapsed_s: 7.0 }));
    assert!(s.attached());
    s.fail(RpcError::Disconnected, 3.0);
    assert!(!s.attached());
    assert!(s.needs_resync());
    assert_eq!(s.last_seq, None);
    assert_eq!(s.last_error(), Some(&RpcError::Disconnected));
    assert_eq!(s.next_retry_at, 3.0 + RETRY_AFTER);
}

#[test]
fn the_outbox_is_bounded() {
    let mut s = State::default();
    for _ in 0..OUTBOX_LIMIT + 5 {
        s.send(SessionCommand::StartRecording);
    }
    assert_eq!(s.outbox.len(), OUTBOX_LIMIT);
    assert_eq!(
        s.outbox[0],
        Command::SendCommand(SessionCommand::StartRecording)
    );
}

#[test]
fn the_clock_pads_minutes_and_seconds() {
    assert_eq!(clock(0.0), "00:00");
    assert_eq!(clock(754.9), "12:34");
    assert_eq!(clock(-3.0), "00:00");
}

#[test]
fn a_metrics_event_fills_the_home_tiles() {
    let mut s = State::default();
    assert_eq!(
        crate::home::power_text(&s),
        "179",
        "detached keeps the design's sample value"
    );

    s.apply(event(
        1,
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(248),
            cadence_rpm: Some(91),
            speed_kph: Some(31.4),
            heart_rate_bpm: Some(142),
            distance_km: Some(7.51),
            slope_pct: Some(3.5),
            elapsed_s: 120.0,
            ..Metrics::default()
        }),
    ));

    assert_eq!(crate::home::power_text(&s), "248");
    assert_eq!(crate::home::heart_rate_text(&s), "142");
    assert_eq!(crate::home::cadence_text(&s), "91");
    assert_eq!(crate::home::speed_text(&s), "31.4");
    assert_eq!(crate::home::distance_text(&s), "7.51");
    assert_eq!(crate::home::slope_text(&s), "3.5");
    assert_eq!(
        s.session.elapsed_s, 120.0,
        "the sample carries the service's clock"
    );
}

#[test]
fn an_attached_service_without_metrics_shows_placeholders() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Snapshot(SessionSnapshot::default()),
    ));

    assert!(s.attached());
    assert_eq!(crate::home::power_text(&s), "--");
    assert_eq!(crate::home::heart_rate_text(&s), "--");
    assert_eq!(crate::home::speed_text(&s), "--");
}

fn heart_rate_slot(id: &str, status: DeviceStatus) -> DeviceSlot {
    DeviceSlot {
        id: id.to_owned(),
        role: DeviceRole::HeartRate,
        status,
        name: Some("POLAR H10".to_owned()),
    }
}

#[test]
fn the_hrm_switch_scans_when_no_device_is_listed() {
    let s = State::default();
    assert_eq!(
        crate::home::hrm_command(&s),
        SessionCommand::ScanDevices,
        "an empty candidate list asks the adapter again"
    );
}

#[test]
fn the_hrm_switch_connects_the_first_listed_heart_rate_monitor() {
    let s = State {
        devices: vec![
            DeviceInfo {
                id: "AA:01".to_owned(),
                name: "KICKR CORE".to_owned(),
                role: DeviceRole::Controllable,
            },
            DeviceInfo {
                id: "AA:02".to_owned(),
                name: "POLAR H10".to_owned(),
                role: DeviceRole::HeartRate,
            },
        ],
        ..State::default()
    };
    assert_eq!(
        crate::home::hrm_command(&s),
        SessionCommand::ConnectDeviceWithRole {
            id: "AA:02".to_owned(),
            role: DeviceRole::HeartRate,
        },
        "the trainer in the same scan must not be picked"
    );
}

#[test]
fn the_hrm_switch_disconnects_a_connected_heart_rate_monitor() {
    let mut s = State::default();
    s.session.device.devices = vec![heart_rate_slot("AA:02", DeviceStatus::Connected)];
    assert_eq!(
        crate::home::hrm_command(&s),
        SessionCommand::DisconnectDeviceById("AA:02".to_owned())
    );
}

#[test]
fn the_hrm_status_word_follows_the_live_link() {
    let mut s = State::default();
    assert_eq!(crate::home::hrm_status_text(&s), "--");

    s.session.device.devices = vec![heart_rate_slot("AA:02", DeviceStatus::Connecting)];
    assert_eq!(crate::home::hrm_status_text(&s), "CONNECTING");

    s.session.device.devices = vec![heart_rate_slot("AA:02", DeviceStatus::Connected)];
    assert_eq!(crate::home::hrm_status_text(&s), "CONNECTED");
}

#[test]
fn selecting_a_new_tab_moves_the_screen_and_emits_one_effect() {
    assert_eq!(
        tab_transition(Screen::Home, TabEvent::Select(Screen::Workouts)),
        (Screen::Workouts, vec![TabEffect::Show(Screen::Workouts)])
    );
}

#[test]
fn selecting_the_current_tab_is_a_no_op() {
    assert_eq!(
        tab_transition(Screen::Settings, TabEvent::Select(Screen::Settings)),
        (Screen::Settings, Vec::new())
    );
}

#[test]
fn select_tab_applies_the_transition_to_state() {
    let mut s = State::default();
    select_tab(&mut s, Screen::Settings);
    assert_eq!(s.screen, Screen::Settings);
    select_tab(&mut s, Screen::Workouts);
    assert_eq!(s.screen, Screen::Workouts);
}

// --- transport round trips -------------------------------------------------------------
//
// A real socket, a fake service, and the real State: what a live ride exercises, minus the
// GPU. Frames are written here by hand so the test pins the wire, not a helper.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

fn write_frame<T: serde::Serialize>(stream: &mut TcpStream, value: &T) {
    let payload = serde_json::to_vec(value).expect("serialize");
    let len = u32::try_from(payload.len()).expect("small frame");
    stream.write_all(&len.to_be_bytes()).expect("length");
    stream.write_all(&payload).expect("payload");
    stream.flush().expect("flush");
}

fn read_frame<T: serde::de::DeserializeOwned>(stream: &mut TcpStream) -> T {
    let mut len_bytes = [0u8; 4];
    stream.read_exact(&mut len_bytes).expect("length");
    let mut payload = vec![0u8; u32::from_be_bytes(len_bytes) as usize];
    stream.read_exact(&mut payload).expect("payload");
    serde_json::from_slice(&payload).expect("json")
}

/// The token every fake service in this module accepts.
const TOKEN: &str = "test-token";

/// The handshake every connection sends first.
fn authenticate(stream: &mut TcpStream) {
    assert_eq!(
        read_frame::<Command>(stream),
        Command::Auth {
            token: TOKEN.to_owned()
        },
        "the first frame must authenticate"
    );
}

// The service writes UiEvent frames, not bare events.
fn service_event(seq: u64, body: ServiceEventBody) -> UiEvent {
    UiEvent::ServiceEvent(ServiceEvent {
        seq: Seq(seq),
        body,
    })
}

fn snapshot(seq: u64, recording: RecordingState, elapsed_s: f64) -> UiEvent {
    service_event(
        seq,
        ServiceEventBody::Snapshot(SessionSnapshot {
            recording,
            elapsed_s,
            ..SessionSnapshot::default()
        }),
    )
}

#[test]
fn attaching_delivers_the_snapshot_then_ticks() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let fake_service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        authenticate(&mut stream);
        assert_eq!(read_frame::<Command>(&mut stream), Command::Attach);
        write_frame(&mut stream, &snapshot(1, RecordingState::Started, 42.0));
        write_frame(
            &mut stream,
            &service_event(2, ServiceEventBody::Tick { elapsed_s: 43.0 }),
        );
        // Hold the connection open: closing it would (correctly) detach the view, and this
        // test is about the attach path.
        thread::sleep(Duration::from_millis(150));
    });

    let mut s = State {
        token_override: Some(TOKEN.to_owned()),
        ..State::default()
    };
    s.attach_to(addr);
    wait_for(&mut s, |s| s.session.elapsed_s == 43.0);

    assert!(s.attached(), "a snapshot attaches the view");
    assert_eq!(s.session.recording, RecordingState::Started);
    assert_eq!(s.last_error(), None);
    fake_service.join().expect("fake service");
}

#[test]
fn queued_commands_reach_the_service_after_attach() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let fake_service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        authenticate(&mut stream);
        assert_eq!(read_frame::<Command>(&mut stream), Command::Attach);
        let command = read_frame::<Command>(&mut stream);
        write_frame(&mut stream, &snapshot(1, RecordingState::Started, 0.0));
        command
    });

    let mut s = State {
        token_override: Some(TOKEN.to_owned()),
        ..State::default()
    };
    s.send(SessionCommand::StartRecording);
    s.attach_to(addr);
    wait_for(&mut s, |s| s.outbox.is_empty() && s.attached());

    assert_eq!(
        fake_service.join().expect("fake service"),
        Command::SendCommand(SessionCommand::StartRecording)
    );
}

#[test]
fn a_refused_connection_detaches_and_asks_for_a_resync() {
    let dead = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = dead.local_addr().expect("addr");
    drop(dead);

    let mut s = State {
        token_override: Some(TOKEN.to_owned()),
        ..State::default()
    };
    s.attach_to(addr);

    assert!(!s.attached());
    assert!(s.needs_resync());
    assert!(matches!(s.last_error(), Some(RpcError::Io { .. })));
    assert!(
        s.next_retry_at > 0.0,
        "a retry is scheduled, not tight-looped"
    );
}

#[test]
fn a_detached_subscription_asks_for_a_resync_on_the_same_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let fake_service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        authenticate(&mut stream);
        assert_eq!(read_frame::<Command>(&mut stream), Command::Attach);
        write_frame(&mut stream, &snapshot(1, RecordingState::Started, 10.0));
        write_frame(&mut stream, &UiEvent::Detached);
        let resent = read_frame::<Command>(&mut stream);
        write_frame(&mut stream, &snapshot(2, RecordingState::Started, 11.0));
        thread::sleep(Duration::from_millis(150));
        resent
    });

    let mut s = State {
        token_override: Some(TOKEN.to_owned()),
        ..State::default()
    };
    s.attach_to(addr);
    wait_for(&mut s, |s| s.session.elapsed_s == 11.0);

    assert_eq!(
        fake_service.join().expect("fake service"),
        Command::Resync {
            after: Seq::default()
        },
        "a detached client must resync, not guess"
    );
    assert!(s.attached());
    assert!(!s.needs_resync());
}

fn wait_for(s: &mut State, done: impl Fn(&State) -> bool) {
    for _ in 0..500 {
        s.pump(0.0);
        if done(s) {
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

// --- live service -----------------------------------------------------------------------
//
// The fake service above pins the frames this client writes. This test replaces it with the
// real core, so the wire agreement between the two crates is exercised end to end.

#[test]
fn a_real_service_answers_attach_and_applies_a_start_command() {
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};

    use auuki_service::auth::AuthToken;
    use auuki_service::net::spawn_acceptor;
    use auuki_service::service::{CoreMsg, run_core};
    use auuki_service::timer::spawn_timer;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (inbox, core) = mpsc::sync_channel(100);
    let _timer = spawn_timer(inbox.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let token = AuthToken::generate();
    let acceptor = spawn_acceptor(listener, inbox.clone(), stop.clone(), token.clone());
    let core_thread = thread::spawn(move || run_core(core, None));

    let mut s = State {
        token_override: Some(token.as_str().to_owned()),
        ..State::default()
    };
    s.attach_to(addr);
    assert!(
        wait_until(&mut s, |s| s.attached()),
        "the real service must answer Attach with a snapshot"
    );

    s.send(SessionCommand::StartRecording);
    assert!(
        wait_until(&mut s, |s| s.session().recording == RecordingState::Started),
        "the real service must translate StartRecording"
    );

    // Only the service counts time, and only while recording.
    assert!(
        wait_until(&mut s, |s| s.session().elapsed_s >= 1.0),
        "the service's clock must reach the UI through Tick"
    );

    // Teardown: close the subscription, stop the core, and release the listener.
    drop(s);
    stop.store(true, Ordering::SeqCst);
    let _ = inbox.send(CoreMsg::Shutdown);
    let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
    acceptor.join().expect("accept loop exits");
    core_thread.join().expect("core exits");
}

fn wait_until(s: &mut State, done: impl Fn(&State) -> bool) -> bool {
    for _ in 0..2000 {
        s.pump(0.0);
        if done(s) {
            return true;
        }
        thread::sleep(Duration::from_millis(2));
    }
    false
}
#[test]
fn the_small_stat_pager_cycles_through_four_stats_and_wraps() {
    let mut s = State::default();
    for expected in [0usize, 1, 2, 3, 0] {
        assert_eq!(s.small_stat, expected);
        crate::home::advance_small_stat(&mut s);
    }
}
#[test]
fn big_tile_stacks_cycle_independently_and_wrap() {
    let mut s = State::default();
    for (stack, len) in [(0usize, 2usize), (1, 4), (2, 4), (3, 2)] {
        for expected in 0..len {
            assert_eq!(s.tile_stack[stack], expected);
            crate::home::advance_tile_stack(&mut s, stack, len);
        }
        assert_eq!(s.tile_stack[stack], 0, "wraps to the first stat");
    }
}
