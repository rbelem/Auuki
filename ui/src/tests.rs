//! Unit and socket-level tests for the UI state machine.
//!
//! Kept in their own file so `lib.rs` stays under the 600-line guardrail. They share the
//! crate's private surface on purpose: the outbox is not a public API.

use super::*;
use protocol::{ServiceEvent, ServiceEventBody};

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
fn selecting_a_new_tab_moves_the_screen_and_emits_one_effect() {
    assert_eq!(
        tab_transition(Screen::Home, TabEvent::Select(Screen::Workouts)),
        (
            Screen::Workouts,
            vec![TabEffect::Show(Screen::Workouts)]
        )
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

fn snapshot(seq: u64, recording: RecordingState, elapsed_s: f64) -> ServiceEvent {
    ServiceEvent {
        seq: Seq(seq),
        body: ServiceEventBody::Snapshot(SessionSnapshot {
            recording,
            elapsed_s,
            ..SessionSnapshot::default()
        }),
    }
}

#[test]
fn attaching_delivers_the_snapshot_then_ticks() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let fake_service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        assert_eq!(read_frame::<Command>(&mut stream), Command::Attach);
        write_frame(&mut stream, &snapshot(1, RecordingState::Started, 42.0));
        write_frame(
            &mut stream,
            &ServiceEvent {
                seq: Seq(2),
                body: ServiceEventBody::Tick { elapsed_s: 43.0 },
            },
        );
        // Hold the connection open: closing it would (correctly) detach the view, and this
        // test is about the attach path.
        thread::sleep(Duration::from_millis(150));
    });

    let mut s = State::default();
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
        assert_eq!(read_frame::<Command>(&mut stream), Command::Attach);
        let command = read_frame::<Command>(&mut stream);
        write_frame(&mut stream, &snapshot(1, RecordingState::Started, 0.0));
        command
    });

    let mut s = State::default();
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

    let mut s = State::default();
    s.attach_to(addr);

    assert!(!s.attached());
    assert!(s.needs_resync());
    assert!(matches!(s.last_error(), Some(RpcError::Io { .. })));
    assert!(s.next_retry_at > 0.0, "a retry is scheduled, not tight-looped");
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

