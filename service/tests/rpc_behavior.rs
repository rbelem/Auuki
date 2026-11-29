//! The service's wire behaviour: one command becomes the expected sequenced event.
//!
//! Drives the real core over its message channel, so nothing here re-implements the
//! translation the test exists to pin.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use auuki_protocol::{
    Command, ControlState, DeviceStatus, RecordingState, Seq, ServiceEvent, ServiceEventBody,
    SessionCommand, Target, UiEvent,
};
use auuki_service::service::{run_core, CoreMsg};

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    last: Seq,
}

impl Harness {
    fn attach() -> Self {
        let (inbox, core) = mpsc::sync_channel(16);
        thread::spawn(move || run_core(core, None, None));

        let (tx, events) = mpsc::channel();
        let attached = Arc::new(AtomicBool::new(false));
        inbox
            .send(CoreMsg::Connected {
                id: 1,
                tx,
                attached,
            })
            .expect("connect");
        inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::Attach,
            })
            .expect("attach");

        let mut harness = Self {
            inbox,
            events,
            last: Seq(0),
        };
        assert!(
            matches!(harness.next().body, ServiceEventBody::Snapshot(_)),
            "attach answers with a snapshot"
        );
        harness
    }

    fn send(&self, command: SessionCommand) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::SendCommand(command),
            })
            .expect("send command");
    }

    fn tick(&self, tick: u64) {
        self.inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }

    /// Every event arrives in order with the next seq; a skipped number is a bug the
    /// UI would report as a desync.
    fn next(&mut self) -> ServiceEvent {
        let UiEvent::ServiceEvent(event) = self.events.recv_timeout(Duration::from_secs(2)).expect("event") else {
            panic!("service detached");
        };
        assert_eq!(event.seq, Seq(self.last.0 + 1), "seq must be contiguous");
        self.last = event.seq;
        event
    }
}

#[test]
fn a_start_command_before_any_workout_reports_recording_started() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Recording(RecordingState::Started)
    );
}

#[test]
fn a_tick_counts_seconds_and_stop_republishes_the_reset_snapshot() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    harness.next();

    harness.tick(1);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Tick { elapsed_s: 1.0 }
    );

    harness.send(SessionCommand::StopRecording);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Recording(RecordingState::Stopped)
    );
    match harness.next().body {
        ServiceEventBody::Snapshot(snapshot) => {
            assert_eq!(snapshot.elapsed_s, 0.0, "the recording clock reset");
            assert_eq!(snapshot.recording, RecordingState::Stopped);
        }
        other => panic!("expected a reset snapshot, got {other:?}"),
    }
}

#[test]
fn a_target_command_reaches_the_control_state() {
    let mut harness = Harness::attach();

    harness.send(SessionCommand::SetTarget(Target::Erg { watts: 210 }));
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Control(ControlState {
            target: Some(Target::Erg { watts: 210 }),
        })
    );
}

// This harness runs the core without a trainer thread, which is what a build
// without the radio feature is. The client still gets an answer.
#[test]
fn device_commands_without_a_radio_answer_instead_of_hanging() {
    let mut harness = Harness::attach();

    harness.send(SessionCommand::ConnectDevice);
    match harness.next().body {
        ServiceEventBody::Device(device) => {
            assert_eq!(device.status, DeviceStatus::Disconnected);
            assert_eq!(device.name, None);
        }
        other => panic!("expected a device event, got {other:?}"),
    }

    harness.send(SessionCommand::ScanDevices);
    assert_eq!(harness.next().body, ServiceEventBody::Devices(Vec::new()));
}
