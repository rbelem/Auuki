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
    Command, ControlState, DeviceState, DeviceStatus, Metrics, RecordingState, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, Target, UiEvent,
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
        thread::spawn(move || run_core(core, None));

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
fn a_published_metrics_sample_reaches_clients_and_the_next_snapshot() {
    let mut harness = Harness::attach();
    let metrics = Metrics {
        power_watts: Some(248),
        cadence_rpm: Some(91),
        speed_kph: Some(31.4),
        heart_rate_bpm: Some(142),
        distance_km: Some(7.51),
        slope_pct: Some(3.5),
        elapsed_s: 0.0,
    };

    harness
        .inbox
        .send(CoreMsg::Metrics(metrics))
        .expect("publish metrics");
    assert_eq!(harness.next().body, ServiceEventBody::Metrics(metrics));

    harness
        .inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("re-attach");
    match harness.next().body {
        ServiceEventBody::Snapshot(snapshot) => {
            assert_eq!(
                snapshot.metrics,
                Some(metrics),
                "the snapshot carries the last sample"
            );
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

#[test]
fn a_metrics_sample_takes_its_elapsed_time_from_the_service_clock() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    harness.next();
    harness.tick(1);
    harness.next();

    harness
        .inbox
        .send(CoreMsg::Metrics(Metrics {
            elapsed_s: 99.0,
            ..Metrics::default()
        }))
        .expect("publish metrics");
    match harness.next().body {
        ServiceEventBody::Metrics(metrics) => {
            assert_eq!(metrics.elapsed_s, 1.0, "the service owns the clock");
        }
        other => panic!("expected a metrics event, got {other:?}"),
    }
}

#[test]
fn a_power_sample_shows_up_in_the_power_metric() {
    let mut harness = Harness::attach();
    harness
        .inbox
        .send(CoreMsg::PowerSample(248))
        .expect("power sample");
    match harness.next().body {
        ServiceEventBody::Metrics(metrics) => assert_eq!(metrics.power_watts, Some(248)),
        other => panic!("expected a metrics event, got {other:?}"),
    }
}

#[test]
fn target_and_device_commands_reach_their_own_state_field() {
    let mut harness = Harness::attach();

    harness.send(SessionCommand::SetTarget(Target::Erg { watts: 210 }));
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Control(ControlState {
            target: Some(Target::Erg { watts: 210 }),
        })
    );

    harness.send(SessionCommand::ConnectDevice);
    // This harness has no radio, so the service answers immediately with a
    // disconnected device rather than hanging in Connecting forever.
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Device(DeviceState {
            status: DeviceStatus::Disconnected,
            name: None,
        })
    );

    harness.send(SessionCommand::DisconnectDevice);
    match harness.next().body {
        ServiceEventBody::Device(device) => {
            assert_eq!(device.status, DeviceStatus::Disconnected);
        }
        other => panic!("expected a device event, got {other:?}"),
    }
}
