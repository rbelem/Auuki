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

use auuki_ble::{
    ButtonAction, ButtonMessage, ButtonState, ControlMessage, LinkEvent, RaceControllerMessage,
    SensorReading, SourceError,
};
use auuki_protocol::{
    Command, DeviceRejectReason, DeviceRole, DeviceStatus, Seq, ServiceEvent, ServiceEventBody,
    SessionCommand, UiEvent,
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

fn reading(reading: SensorReading) -> LinkEvent {
    LinkEvent::Reading(reading)
}

fn control(control: ControlMessage) -> LinkEvent {
    LinkEvent::Control(control)
}

fn press(action: ButtonAction) -> ControlMessage {
    ControlMessage::Buttons(vec![ButtonMessage {
        id: 0,
        action,
        kind: auuki_ble::ButtonKind::Digital,
        state: ButtonState::Pressed,
        value: None,
    }])
}

fn race_controller(plus: bool, minus: bool) -> ControlMessage {
    ControlMessage::RaceController(RaceControllerMessage::Buttons { plus, minus })
}

/// One scripted link. An exhausted script is a quiet link, not a dropout.
struct Scripted {
    events: Vec<LinkEvent>,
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

    fn poll_events(&mut self, wait: Duration) -> Result<Vec<LinkEvent>, SourceError> {
        thread::sleep(wait);
        if self.closed {
            return Err(SourceError::LinkClosed);
        }
        if self.events.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(vec![self.events.remove(0)])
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
        events: Vec<LinkEvent>,
    ) -> Self {
        let name = name.to_owned();
        let (inbox, core) = mpsc::sync_channel(64);
        let sensors = spawn_sensor_radio(
            Box::new(move || -> Result<Box<dyn SensorLink>, SourceError> {
                let events = events.clone();
                let name = name.clone();
                Ok(Box::new(Scripted {
                    events,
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
fn a_role_without_a_codec_is_rejected_before_a_slot_exists() {
    let closes = Arc::new(AtomicUsize::new(0));
    let mut harness = Harness::start(
        closes.clone(),
        DeviceRole::Generic,
        "NOT LINKABLE",
        Vec::new(),
    );

    for role in [DeviceRole::Controllable, DeviceRole::Generic] {
        harness.send(SessionCommand::ConnectDeviceWithRole {
            id: ID.to_string(),
            role,
        });
        let ServiceEventBody::DeviceRejected {
            id,
            role: rejected,
            reason,
        } = harness.next().body
        else {
            panic!("a role with no codec must be rejected, not given a slot");
        };
        assert_eq!(id, ID);
        assert_eq!(rejected, role);
        assert_eq!(reason, DeviceRejectReason::NoCodec);
    }

    // The rejection published no Connecting slot: a fresh snapshot has no devices.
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
    assert!(
        snapshot.device.devices.is_empty(),
        "a rejected role never creates a slot"
    );
    assert_eq!(
        closes.load(Ordering::SeqCst),
        0,
        "the radio was never asked to connect"
    );
}

#[test]
fn a_heart_rate_strap_reaches_the_metrics_and_the_snapshot() {
    let closes = Arc::new(AtomicUsize::new(0));
    let mut harness = Harness::start(
        closes.clone(),
        DeviceRole::HeartRate,
        NAME,
        vec![reading(beats(142))],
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
        vec![reading(sample)],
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
        vec![reading(sample)],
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

#[test]
fn a_moxy_link_reaches_smo2_metrics() {
    let closes = Arc::new(AtomicUsize::new(0));
    let sample = SensorReading::SmO2 {
        sensor_count: 1739,
        current_percent: 53.3,
        total_hemoglobin_gdl: 12.16,
    };
    let mut harness = Harness::start(closes, DeviceRole::SmO2, "MOXY 5", vec![reading(sample)]);

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::SmO2,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Metrics(metrics) = harness.next().body else {
        panic!("a Moxy report becomes a metric");
    };
    assert_eq!(metrics.smo2_percent, Some(53.3));
    assert_eq!(metrics.total_hemoglobin_gdl, Some(12.16));
    assert_eq!(metrics.power_watts, None, "SmO2 is not a power source");
}

#[test]
fn a_core_temperature_link_reaches_core_and_skin_metrics() {
    let closes = Arc::new(AtomicUsize::new(0));
    let sample = SensorReading::CoreTemp {
        core_c: 38.12,
        skin_c: Some(38.47),
        heart_rate_bpm: Some(130),
    };
    let mut harness = Harness::start(
        closes,
        DeviceRole::CoreTemp,
        "CORE 0A1B",
        vec![reading(sample)],
    );

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::CoreTemp,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Metrics(metrics) = harness.next().body else {
        panic!("a CORE report becomes a metric");
    };
    assert_eq!(metrics.core_temp_c, Some(38.12));
    assert_eq!(metrics.skin_temp_c, Some(38.47));
    assert_eq!(
        metrics.heart_rate_bpm,
        Some(130),
        "CORE heart rate is the fallback when no strap reports"
    );
}

#[test]
fn a_standalone_power_meter_reaches_power_metrics() {
    let closes = Arc::new(AtomicUsize::new(0));
    let mut harness = Harness::start(
        closes,
        DeviceRole::PowerMeter,
        "ASSIOMA 221",
        vec![reading(SensorReading::Power {
            watts: 248,
            cadence_rpm: None,
            speed_kph: None,
        })],
    );

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::PowerMeter,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Metrics(metrics) = harness.next().body else {
        panic!("a power meter report becomes a metric");
    };
    assert_eq!(metrics.power_watts, Some(248));
}

#[test]
fn an_open_bike_control_paddle_steps_the_ride_target() {
    let closes = Arc::new(AtomicUsize::new(0));
    let mut harness = Harness::start(
        closes,
        DeviceRole::OpenBikeControl,
        "Zwift Click",
        vec![control(press(ButtonAction::ShiftUp))],
    );

    harness.send(SessionCommand::SetTarget(auuki_protocol::Target::Erg {
        watts: 100,
    }));
    let ServiceEventBody::Control(initial) = harness.next().body else {
        panic!("the rider's target is published first");
    };
    assert_eq!(
        initial.target,
        Some(auuki_protocol::Target::Erg { watts: 100 })
    );

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::OpenBikeControl,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Control(stepped) = harness.next().body else {
        panic!("a paddle press publishes a new target");
    };
    assert_eq!(
        stepped.target,
        Some(auuki_protocol::Target::Erg { watts: 110 }),
        "the controller steps the target the rider had, not a number of its own"
    );
}

#[test]
fn race_controller_plus_and_minus_step_the_ride_target_and_a_quiet_frame_sends_nothing() {
    let closes = Arc::new(AtomicUsize::new(0));
    let mut harness = Harness::start(
        closes,
        DeviceRole::RaceController,
        "RACE 01",
        vec![
            control(race_controller(true, false)),
            control(race_controller(false, true)),
            control(race_controller(false, false)),
            control(ControlMessage::RaceController(RaceControllerMessage::Idle)),
        ],
    );

    harness.send(SessionCommand::SetTarget(auuki_protocol::Target::Erg {
        watts: 200,
    }));
    let _ = harness.next().body;

    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::RaceController,
    });

    let _ = harness.next().body;
    let _ = harness.next().body;
    let ServiceEventBody::Control(stepped_up) = harness.next().body else {
        panic!("plus publishes a higher target");
    };
    assert_eq!(
        stepped_up.target,
        Some(auuki_protocol::Target::Erg { watts: 210 })
    );

    let ServiceEventBody::Control(stepped_down) = harness.next().body else {
        panic!("minus publishes a lower target");
    };
    assert_eq!(
        stepped_down.target,
        Some(auuki_protocol::Target::Erg { watts: 200 })
    );

    assert!(
        harness
            .events
            .recv_timeout(Duration::from_millis(100))
            .is_err(),
        "a frame with no press and an idle frame send nothing"
    );
}
