//! Role links end to end: a scripted H10 reaches the real core as a heart rate.
//!
//! The core, the sensor dispatcher and its worker thread all run for real. Only the
//! Bluetooth stack is a script, so this pins the path a Physical strap takes:
//! `ConnectDeviceWithRole` -> slot -> `SensorSample` -> `metrics::resolve` ->
//! `ServiceEventBody::Metrics` and the snapshot behind it. No hardware.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use auuki_ble::{SensorReading, SourceError};
use auuki_protocol::{
    Command, DeviceRole, DeviceStatus, Seq, ServiceEvent, ServiceEventBody, SessionCommand, UiEvent,
};
use auuki_service::radio::RadioConfig;
use auuki_service::radio::{spawn_sensor_radio, Radios, SensorLink};
use auuki_service::service::{run_core_with_radio, CoreMsg};

const ID: &str = "C4:5B:00:00:00:01";
const NAME: &str = "Polar H10 8B2C";

/// An H10 notification: beats only, no power, as `hrs` decodes it.
fn beats(bpm: u16) -> SensorReading {
    SensorReading::HeartRate {
        bpm: u32::from(bpm),
        rr_interval_s: Vec::new(),
    }
}

/// One scripted link. An exhausted script is a quiet link, not a dropout.
struct Scripted {
    polls: Vec<SensorReading>,
    role: DeviceRole,
    name: String,
    closes: Arc<AtomicUsize>,
    closed: bool,
}

impl SensorLink for Scripted {
    fn connect(
        &mut self,
        id: &str,
        role: DeviceRole,
        _timeout: Duration,
    ) -> Result<String, SourceError> {
        assert_eq!(id, ID, "the worker connects to the id the core chose");
        assert_eq!(role, self.role);
        Ok(self.name.clone())
    }

    fn poll_samples(&mut self, wait: Duration) -> Result<Vec<SensorReading>, SourceError> {
        thread::sleep(wait);
        if self.closed {
            return Err(SourceError::LinkClosed);
        }
        if self.polls.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(vec![self.polls.remove(0)])
        }
    }

    fn close(&mut self, id: &str) {
        assert_eq!(id, ID);
        self.closed = true;
        self.closes.fetch_add(1, Ordering::SeqCst);
    }
}

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    last: Seq,
}

impl Harness {
    fn start(
        closes: Arc<AtomicUsize>,
        role: DeviceRole,
        name: &str,
        polls: Vec<SensorReading>,
    ) -> Self {
        let name = name.to_owned();
        let (inbox, core) = mpsc::sync_channel(64);
        let sensors = spawn_sensor_radio(
            Box::new(move || -> Result<Box<dyn SensorLink>, SourceError> {
                let polls = polls.clone();
                let name = name.clone();
                Ok(Box::new(Scripted {
                    polls,
                    role,
                    name,
                    closes: closes.clone(),
                    closed: false,
                }))
            }),
            inbox.clone(),
            RadioConfig {
                scan_timeout: Duration::ZERO,
                poll_wait: Duration::from_millis(2),
                backoff: Vec::new(),
            },
        );
        thread::spawn(move || {
            run_core_with_radio(
                core,
                None,
                Some(Radios {
                    trainer: None,
                    sensors: Some(sensors),
                }),
            )
        });

        let (tx, events) = mpsc::channel();
        inbox
            .send(CoreMsg::Connected {
                id: 1,
                tx,
                attached: Arc::new(AtomicBool::new(true)),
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
        assert!(matches!(harness.next().body, ServiceEventBody::Snapshot(_)));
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

    fn next(&mut self) -> ServiceEvent {
        let UiEvent::ServiceEvent(event) = self
            .events
            .recv_timeout(Duration::from_secs(5))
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
fn a_heart_rate_strap_reaches_the_metrics_and_the_snapshot() {
    let closes = Arc::new(AtomicUsize::new(0));
    let mut harness = Harness::start(
        closes.clone(),
        DeviceRole::HeartRate,
        NAME,
        vec![beats(142)],
    );

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::HeartRate,
    });

    let ServiceEventBody::Device(connecting) = harness.next().body else {
        panic!("first event is the connecting slot");
    };
    assert_eq!(connecting.devices.len(), 1, "one live link per role");
    assert_eq!(connecting.devices[0].id, ID);
    assert_eq!(connecting.devices[0].role, DeviceRole::HeartRate);
    assert_eq!(connecting.devices[0].status, DeviceStatus::Connecting);

    let ServiceEventBody::Device(connected) = harness.next().body else {
        panic!("the adapter answered the connect");
    };
    assert_eq!(connected.devices[0].status, DeviceStatus::Connected);
    assert_eq!(connected.devices[0].name.as_deref(), Some(NAME));

    // The link's beats are stored as a HeartRate SensorReading, then projected
    // into metrics by resolve() — the tagged union end to end.
    let ServiceEventBody::Metrics(metrics) = harness.next().body else {
        panic!("the strap's first beat becomes a metric");
    };
    assert_eq!(metrics.heart_rate_bpm, Some(142));
    assert_eq!(metrics.power_watts, None, "a strap carries no power");

    // A fresh subscriber sees the same value in the snapshot, not only in the stream.
    harness
        .inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("re-attach");
    let ServiceEventBody::Snapshot(snapshot) = harness.next().body else {
        panic!("attach answers with a snapshot");
    };
    assert_eq!(
        snapshot.metrics.and_then(|metrics| metrics.heart_rate_bpm),
        Some(142)
    );
    assert_eq!(snapshot.device.devices[0].status, DeviceStatus::Connected);

    // One link closes without touching the trainer's device state.
    harness.send(SessionCommand::DisconnectDeviceById(ID.to_string()));
    let ServiceEventBody::Device(disconnecting) = harness.next().body else {
        panic!("the slot turns disconnecting first");
    };
    assert_eq!(disconnecting.devices[0].status, DeviceStatus::Disconnecting);
    let ServiceEventBody::Device(gone) = harness.next().body else {
        panic!("the worker reports the link down");
    };
    assert!(gone.devices.is_empty(), "the slot is gone");
    let ServiceEventBody::Metrics(cleared) = harness.next().body else {
        panic!("a dropped link takes its reading with it");
    };
    assert_eq!(
        cleared.heart_rate_bpm, None,
        "a disconnected strap keeps no stale beats"
    );
    assert_eq!(closes.load(Ordering::SeqCst), 1, "the link was closed once");
}
#[test]
fn a_cadence_only_link_reports_cadence_and_no_speed() {
    let closes = Arc::new(AtomicUsize::new(0));
    let sample = SensorReading::SpeedCadence {
        cadence_rpm: Some(82),
        speed_kph: None,
    };
    let mut harness = Harness::start(
        closes.clone(),
        DeviceRole::SpeedCadence,
        "Wahoo CADENCE",
        vec![sample],
    );

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::SpeedCadence,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Metrics(metrics) = harness.next().body else {
        panic!("a cadence-only report still becomes a metric");
    };
    assert_eq!(metrics.cadence_rpm, Some(82));
    assert_eq!(
        metrics.speed_kph, None,
        "a cadence-only sensor reports no speed"
    );
}

#[test]
fn a_speed_cadence_link_reaches_cadence_and_speed_tiles() {
    let closes = Arc::new(AtomicUsize::new(0));
    let sample = SensorReading::SpeedCadence {
        cadence_rpm: Some(82),
        speed_kph: Some(30.31),
    };
    let mut harness = Harness::start(
        closes.clone(),
        DeviceRole::SpeedCadence,
        "Wahoo CADENCE",
        vec![sample],
    );

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::SpeedCadence,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Metrics(metrics) = harness.next().body else {
        panic!("the speed sensor's first report becomes a metric");
    };
    assert_eq!(metrics.cadence_rpm, Some(82));
    assert_eq!(metrics.speed_kph, Some(30.31));
    assert_eq!(metrics.heart_rate_bpm, None);
}
