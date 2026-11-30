//! The service's wire behaviour: one command becomes the expected sequenced event.
//!
//! Drives the real core over its message channel, so nothing here re-implements the
//! translation the test exists to pin.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use auuki_ble::SensorReading;
use auuki_protocol::{
    Command, ControlState, RecordingState, Seq, ServiceEvent, ServiceEventBody, ServiceSync,
    SessionCommand, SyncAuthState, SyncCommand, SyncService, SyncSnapshot, SyncUploadState, Target,
    UiEvent,
};
use auuki_service::service::{run_core, run_core_with_sync, CoreMsg, Paths};
use auuki_service::sync::runtime::Request as SyncRequest;
use auuki_service::sync::Service as SyncSlot;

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
        let UiEvent::ServiceEvent(event) = self
            .events
            .recv_timeout(Duration::from_secs(2))
            .expect("event")
        else {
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
    // The 1 Hz statistics sample follows the clock.
    assert!(matches!(harness.next().body, ServiceEventBody::Metrics(_)));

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
fn a_sensor_reading_reaches_clients_and_the_next_snapshot() {
    let mut harness = Harness::attach();
    let reading = SensorReading::Trainer {
        power_watts: Some(248),
        cadence_rpm: Some(91),
        speed_kph: Some(31.4),
        heart_rate_bpm: Some(142),
    };
    let metrics = auuki_service::metrics::resolve(std::slice::from_ref(&reading));

    harness
        .inbox
        .send(CoreMsg::SensorSample(reading))
        .expect("publish reading");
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
fn a_sensor_reading_takes_its_elapsed_time_from_the_service_clock() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    harness.next();
    harness.tick(1);
    harness.next();
    // Drain the statistics sample the tick published.
    harness.next();

    harness
        .inbox
        .send(CoreMsg::SensorSample(SensorReading::Trainer {
            power_watts: Some(200),
            cadence_rpm: None,
            speed_kph: None,
            heart_rate_bpm: None,
        }))
        .expect("publish reading");
    match harness.next().body {
        ServiceEventBody::Metrics(metrics) => {
            assert_eq!(metrics.elapsed_s, 1.0, "the service owns the clock");
        }
        other => panic!("expected a metrics event, got {other:?}"),
    }
}

#[test]
fn a_stopped_snapshot_has_no_live_watts_beats_or_cadence() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    harness.next();
    harness
        .inbox
        .send(CoreMsg::SensorSample(SensorReading::Trainer {
            power_watts: Some(248),
            cadence_rpm: Some(91),
            speed_kph: Some(31.4),
            heart_rate_bpm: Some(142),
        }))
        .expect("sensor");
    harness.next();

    harness.tick(1);
    harness.next();
    // The statistics sample the tick published.
    harness.next();

    harness.send(SessionCommand::StopRecording);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Recording(RecordingState::Stopped)
    );
    match harness.next().body {
        ServiceEventBody::Snapshot(snapshot) => {
            let metrics = snapshot
                .metrics
                .expect("the stopped snapshot keeps metrics");
            assert_eq!(metrics.power_watts, None, "no stale watts");
            assert_eq!(metrics.heart_rate_bpm, None, "no stale beats");
            assert_eq!(metrics.cadence_rpm, None, "no stale cadence");
            assert_eq!(metrics.speed_kph, None, "no stale speed");
            assert_eq!(metrics.elapsed_s, 0.0);
        }
        other => panic!("expected the stopped snapshot, got {other:?}"),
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
            locked: false,
        })
    );

    // Device commands are covered by service/tests/radio.rs, which supplies
    // an adapter; this harness has no radio thread to answer them.
}

fn connected_strava() -> SyncSnapshot {
    SyncSnapshot {
        strava: ServiceSync {
            auth: SyncAuthState::Connected,
            upload: SyncUploadState::Success,
            account: Some("Rider One".to_owned()),
            remote_id: Some("987654321".to_owned()),
        },
        intervals_icu: ServiceSync::default(),
    }
}

#[test]
fn a_sync_snapshot_is_stored_and_republished_to_an_attaching_client() {
    let mut harness = Harness::attach();
    let snapshot = connected_strava();

    harness
        .inbox
        .send(CoreMsg::SyncSnapshot(snapshot.clone()))
        .expect("sync snapshot");
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Sync(snapshot.clone())
    );

    harness
        .inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("re-attach");
    assert!(matches!(harness.next().body, ServiceEventBody::Snapshot(_)));
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Sync(snapshot),
        "a fresh client starts from the current cloud state"
    );
}

#[test]
fn a_sync_command_reaches_the_worker_only_after_attach() {
    let (inbox, core) = mpsc::sync_channel(16);
    let (sync_tx, sync_rx) = mpsc::sync_channel(4);
    thread::spawn(move || {
        run_core_with_sync(
            core,
            Paths {
                state: None,
                fit: None,
                credentials: None,
                workouts: None,
                activities: None,
            },
            None,
            Some(sync_tx),
        )
    });

    let (tx, events) = mpsc::channel();
    inbox
        .send(CoreMsg::Connected {
            id: 1,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");
    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    let _snapshot = events
        .recv_timeout(Duration::from_secs(2))
        .expect("snapshot");

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Sync(SyncCommand::Disconnect {
                service: SyncService::Strava,
            }),
        })
        .expect("sync command");
    assert_eq!(
        sync_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("request"),
        SyncRequest::Disconnect(SyncSlot::Strava)
    );

    inbox.send(CoreMsg::Shutdown).expect("shutdown");
}

#[test]
fn a_second_client_takes_over_and_the_first_is_detached() {
    let (inbox, core) = mpsc::sync_channel(16);
    thread::spawn(move || run_core(core, None));

    let (tx_one, events_one) = mpsc::channel();
    let (tx_two, events_two) = mpsc::channel();
    for (id, tx) in [(1, tx_one), (2, tx_two)] {
        inbox
            .send(CoreMsg::Connected {
                id,
                tx,
                attached: Arc::new(AtomicBool::new(false)),
            })
            .expect("connect");
    }

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("first attach");
    assert!(matches!(
        events_one.recv_timeout(Duration::from_secs(2)),
        Ok(UiEvent::ServiceEvent(ServiceEvent {
            body: ServiceEventBody::Snapshot(_),
            ..
        }))
    ));

    inbox
        .send(CoreMsg::Client {
            id: 2,
            command: Command::Attach,
        })
        .expect("second attach");
    assert_eq!(
        events_one
            .recv_timeout(Duration::from_secs(2))
            .expect("the first client is told"),
        UiEvent::Detached
    );
    assert!(matches!(
        events_two.recv_timeout(Duration::from_secs(2)),
        Ok(UiEvent::ServiceEvent(ServiceEvent {
            body: ServiceEventBody::Snapshot(_),
            ..
        }))
    ));
    inbox.send(CoreMsg::Shutdown).expect("shutdown");
}

#[test]
fn shutdown_detaches_every_attached_client() {
    let harness = Harness::attach();
    harness.inbox.send(CoreMsg::Shutdown).expect("shutdown");
    assert_eq!(
        harness
            .events
            .recv_timeout(Duration::from_secs(2))
            .expect("the service ends the subscription"),
        UiEvent::Detached
    );
}
