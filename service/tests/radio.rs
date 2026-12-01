//! The trainer thread, driven by a scripted adapter. No Bluetooth hardware.
//!
//! Pinned end to end through the real core and reducer: a connect reaches the core
//! with the advertised name, power arrives one sample per second (auto-start is the
//! proof), a dropout is reconnected once, and an intentional disconnect is not.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use auuki_ble::{PowerSample, SourceError, TrainerTarget};
use auuki_protocol::{
    Command, DeviceInfo, DeviceRole, DeviceStatus, RecordingState, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, UiEvent, WorkoutState,
};
use auuki_service::radio::{spawn_radio, Disconnect, Radio, RadioConfig, Radios};
use auuki_service::service::{run_core_with_radio, CoreMsg};

const ID: &str = "AA:BB:CC:DD:EE:FF";
const NAME: &str = "KICKR CORE 8A2F";

#[derive(Default)]
struct Counters {
    connects: AtomicUsize,
    intentional_closes: AtomicUsize,
    polls_after_close: AtomicUsize,
}

/// Every answer is scripted; an exhausted script is a quiet link, which is what a
/// coasting rider looks like.
struct Scripted {
    polls: Vec<Result<Option<PowerSample>, SourceError>>,
    counters: Arc<Counters>,
    closed: bool,
    fails: bool,
}

impl Radio for Scripted {
    fn scan(&mut self, _: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        Ok(vec![device()])
    }

    fn connect(&mut self, id: &str) -> Result<String, SourceError> {
        assert_eq!(id, ID, "the service connects to the id it was given");
        self.counters.connects.fetch_add(1, Ordering::SeqCst);
        if self.fails {
            return Err(SourceError::DeviceNotFound);
        }
        self.closed = false;
        Ok(NAME.to_string())
    }

    fn poll_sample(&mut self, wait: Duration) -> Result<Option<PowerSample>, SourceError> {
        if self.closed {
            self.counters
                .polls_after_close
                .fetch_add(1, Ordering::SeqCst);
        }
        thread::sleep(wait);
        if self.polls.is_empty() {
            Ok(None)
        } else {
            self.polls.remove(0)
        }
    }

    fn set_target(&mut self, _target: TrainerTarget) -> Result<(), SourceError> {
        Ok(())
    }

    fn close(&mut self, reason: Disconnect) {
        assert!(!self.closed, "a link is closed once");
        self.closed = true;
        if reason == Disconnect::Intentional {
            self.counters
                .intentional_closes
                .fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn device() -> DeviceInfo {
    DeviceInfo {
        id: ID.to_string(),
        name: NAME.to_string(),
        role: DeviceRole::Controllable,
    }
}

fn watts(value: i16) -> Option<PowerSample> {
    Some(PowerSample {
        watts: value,
        cadence_rpm: Some(88.0),
        speed_kph: None,
        heart_rate_bpm: None,
    })
}

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    counters: Arc<Counters>,
    last: Seq,
}

impl Harness {
    /// `drop_before` inserts a link loss before that script index.
    fn start(polls: Vec<Option<PowerSample>>, drop_before: Option<usize>) -> Self {
        Self::scripted(polls, drop_before, false)
    }

    fn scripted(polls: Vec<Option<PowerSample>>, drop_before: Option<usize>, fails: bool) -> Self {
        let counters = Arc::new(Counters::default());
        let mut script = Vec::new();
        for (index, sample) in polls.into_iter().enumerate() {
            if Some(index) == drop_before {
                script.push(Err(SourceError::LinkClosed));
            }
            script.push(Ok(sample));
        }

        let (inbox, core) = mpsc::sync_channel(64);
        let commands = spawn_radio(
            Scripted {
                polls: script,
                counters: counters.clone(),
                closed: false,
                fails,
            },
            inbox.clone(),
            RadioConfig {
                scan_timeout: Duration::ZERO,
                poll_wait: Duration::from_millis(2),
                // Two retries without waiting: the count is what this test reads.
                backoff: vec![Duration::ZERO, Duration::ZERO],
            },
        );
        thread::spawn(move || {
            run_core_with_radio(
                core,
                None,
                Some(Radios {
                    trainer: Some(commands),
                    sensors: None,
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
            counters,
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
        loop {
            let UiEvent::ServiceEvent(event) = self
                .events
                .recv_timeout(Duration::from_secs(5))
                .expect("event")
            else {
                panic!("service detached");
            };
            assert_eq!(event.seq, Seq(self.last.0 + 1), "seq must be contiguous");
            self.last = event.seq;
            // Metrics are a secondary event from PowerSample; this test cares
            // about device and session state transitions.
            if matches!(event.body, ServiceEventBody::Metrics(_)) {
                continue;
            }
            return event;
        }
    }

    fn device(&mut self) -> (DeviceStatus, Option<String>) {
        match self.next().body {
            ServiceEventBody::Device(device) => (device.status, device.name),
            other => panic!("expected a device event, got {other:?}"),
        }
    }

    fn connect(&mut self) {
        self.send(SessionCommand::ConnectDeviceById(ID.to_string()));
        assert_eq!(self.device(), (DeviceStatus::Connecting, None));
        assert_eq!(
            self.device(),
            (DeviceStatus::Connected, Some(NAME.to_string()))
        );
    }
}

#[test]
fn a_dropout_reconnects_and_power_reaches_the_session() {
    let mut harness = Harness::start(
        vec![watts(200), watts(200), watts(200), watts(200)],
        Some(2),
    );
    harness.connect();

    // The dropout moves the wire status to Connecting while the radio retries,
    // then back to Connected when the retry succeeds.
    assert_eq!(
        harness.device(),
        (DeviceStatus::Connecting, Some(NAME.to_string())),
        "a dropout is visible while the bounded retry runs"
    );
    assert_eq!(
        harness.device(),
        (DeviceStatus::Connected, Some(NAME.to_string())),
        "the retry completed"
    );

    // Auto-start needs the counter to reach zero and then one more powered second.
    // It firing proves every sample crossed into the reducer at one per second.
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Recording(RecordingState::Started)
    );
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Workout(WorkoutState::Started)
    );
    assert_eq!(
        harness.counters.connects.load(Ordering::SeqCst),
        2,
        "reconnected once"
    );
}

#[test]
fn an_intentional_disconnect_is_never_reconnected() {
    let mut harness = Harness::start(vec![watts(200), watts(200), watts(200), watts(200)], None);
    harness.connect();
    harness.next();
    harness.next();

    harness.send(SessionCommand::DisconnectDevice);
    assert_eq!(
        harness.device(),
        (DeviceStatus::Disconnecting, Some(NAME.to_string()))
    );
    assert_eq!(harness.device(), (DeviceStatus::Disconnected, None));

    // A scan is answered once the trainer thread is idle again, so this event fences
    // the end of the ride and proves nothing polled the closed link afterwards.
    harness.send(SessionCommand::ScanDevices);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Devices(vec![device()])
    );
    assert_eq!(
        harness.counters.connects.load(Ordering::SeqCst),
        1,
        "no reconnect"
    );
    assert_eq!(
        harness.counters.intentional_closes.load(Ordering::SeqCst),
        1
    );
    assert_eq!(harness.counters.polls_after_close.load(Ordering::SeqCst), 0);
}

#[test]
fn a_failed_connect_reports_disconnected_after_the_retry_budget() {
    let mut harness = Harness::scripted(Vec::new(), None, true);
    harness.send(SessionCommand::ConnectDeviceById(ID.to_string()));
    assert_eq!(
        harness.device(),
        (DeviceStatus::Connecting, None),
        "the first attempt publishes the intent"
    );
    assert_eq!(
        harness.device(),
        (DeviceStatus::Disconnected, None),
        "the exhausted budget lands Disconnected, not a vanished spinner"
    );
    assert_eq!(
        harness.counters.connects.load(Ordering::SeqCst),
        3,
        "the initial attempt plus the two configured retries"
    );
}

#[test]
fn connecting_the_trainer_by_role_routes_to_the_trainer_channel() {
    let mut harness = Harness::start(vec![], None);
    harness.send(SessionCommand::ConnectDeviceWithRole {
        id: ID.to_string(),
        role: DeviceRole::Controllable,
    });
    assert_eq!(harness.device(), (DeviceStatus::Connecting, None));
    assert_eq!(
        harness.device(),
        (DeviceStatus::Connected, Some(NAME.to_string()))
    );
    assert_eq!(
        harness.counters.connects.load(Ordering::SeqCst),
        1,
        "the chooser's Controllable connect reaches the trainer radio"
    );
}
