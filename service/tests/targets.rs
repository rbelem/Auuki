//! Rider targets reach the trainer control point through the real service path.
//!
//! A scripted adapter stands in for the trainer: it encodes every write with the
//! FTMS codec, so the asserted bytes are the frames a trainer would receive. The
//! core, the reducer effect and the trainer thread all run for real.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use auuki_ble::{encode_target, ControlService, PowerSample, SourceError, TrainerTarget};
use auuki_protocol::{
    Command, DeviceInfo, DeviceRole, Seq, ServiceEvent, ServiceEventBody, SessionCommand, Target,
    UiEvent,
};
use auuki_service::radio::{spawn_radio, Disconnect, Radio, RadioConfig, Radios};
use auuki_service::service::{run_core_with_radio, CoreMsg};

const ID: &str = "AA:BB:CC:DD:EE:FF";
const NAME: &str = "KICKR CORE 8A2F";

/// The frames the scripted trainer received, in write order.
type Writes = Arc<Mutex<Vec<Vec<u8>>>>;

struct ScriptedRadio {
    writes: Writes,
    connected: bool,
    drop_now: Arc<AtomicBool>,
}

impl Radio for ScriptedRadio {
    fn scan(&mut self, _: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        Ok(vec![DeviceInfo {
            id: ID.to_string(),
            name: NAME.to_string(),
            role: DeviceRole::Controllable,
        }])
    }

    fn connect(&mut self, id: &str) -> Result<String, SourceError> {
        assert_eq!(id, ID);
        self.connected = true;
        Ok(NAME.to_string())
    }

    fn poll_sample(&mut self, wait: Duration) -> Result<Option<PowerSample>, SourceError> {
        thread::sleep(wait);
        // A quiet, live link unless the test asks for one dropout.
        if self.drop_now.swap(false, Ordering::SeqCst) {
            self.connected = false;
            return Err(SourceError::LinkClosed);
        }
        Ok(None)
    }

    fn set_target(&mut self, target: TrainerTarget) -> Result<(), SourceError> {
        if !self.connected {
            return Err(SourceError::LinkClosed);
        }
        let frame = encode_target(ControlService::Ftms, target)?;
        self.writes.lock().expect("write log").push(frame);
        Ok(())
    }

    fn close(&mut self, _: Disconnect) {
        self.connected = false;
    }
}

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    writes: Writes,
    drop_now: Arc<AtomicBool>,
    last: Seq,
}

impl Harness {
    fn start() -> Self {
        let writes: Writes = Arc::new(Mutex::new(Vec::new()));
        let drop_now = Arc::new(AtomicBool::new(false));
        let (inbox, core) = mpsc::sync_channel(64);
        let commands = spawn_radio(
            ScriptedRadio {
                writes: writes.clone(),
                connected: false,
                drop_now: drop_now.clone(),
            },
            inbox.clone(),
            RadioConfig {
                scan_timeout: Duration::ZERO,
                poll_wait: Duration::from_millis(2),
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
            writes,
            drop_now,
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
            if matches!(event.body, ServiceEventBody::Metrics(_)) {
                continue;
            }
            return event;
        }
    }

    fn connect(&mut self) {
        self.send(SessionCommand::ConnectDeviceById(ID.to_string()));
        assert!(matches!(self.next().body, ServiceEventBody::Device(_)));
        assert!(matches!(self.next().body, ServiceEventBody::Device(_)));
    }

    /// Set a target and return the authoritative control event it published.
    fn target(&mut self, target: Target) {
        self.send(SessionCommand::SetTarget(target));
        match self.next().body {
            ServiceEventBody::Control(control) => assert_eq!(control.target, Some(target)),
            other => panic!("expected a control event, got {other:?}"),
        }
    }

    fn writes(&self) -> Vec<Vec<u8>> {
        self.writes.lock().expect("write log").clone()
    }

    fn wait_for_writes(&self, count: usize) -> Vec<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let writes = self.writes();
            if writes.len() >= count {
                return writes;
            }
            assert!(Instant::now() < deadline, "trainer writes did not arrive");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn erg_slope_resistance_and_workout_done_write_their_frames() {
    let mut harness = Harness::start();
    harness.connect();

    harness.target(Target::Erg { watts: 250 });
    assert_eq!(
        harness.wait_for_writes(1)[0],
        vec![0x05, 0xFA, 0x00],
        "ERG 250 is the FTMS power-target frame"
    );

    harness.target(Target::Sim { grade_pct: 4.0 });
    assert_eq!(
        harness.wait_for_writes(2)[1],
        vec![0x11, 0x64, 0x00, 0x90, 0x01, 0x28, 0x33],
        "4 percent is grade 400 in the simulation frame"
    );

    harness.target(Target::Resistance { level: 30 });
    assert_eq!(
        harness.wait_for_writes(3)[2],
        vec![0x04, 0x2C, 0x01],
        "resistance 30 is 30 percent"
    );

    // A workout that finishes returns the trainer to simulation at grade 0.
    harness.send(SessionCommand::StartWorkout);
    assert!(matches!(
        harness.next().body,
        ServiceEventBody::Recording(auuki_protocol::RecordingState::Started)
    ));
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Workout(auuki_protocol::WorkoutState::Started)
    );
    harness.send(SessionCommand::FinishWorkout);
    match harness.next().body {
        ServiceEventBody::Control(control) => {
            assert_eq!(control.target, Some(Target::Sim { grade_pct: 0.0 }))
        }
        other => panic!("expected a control event, got {other:?}"),
    }
    assert_eq!(
        harness.wait_for_writes(4)[3],
        vec![0x11, 0x64, 0x00, 0x00, 0x00, 0x28, 0x33],
        "workout done writes a zero-grade simulation frame"
    );
}

#[test]
fn a_locked_control_blocks_mode_changes_but_allows_same_mode_targets() {
    let mut harness = Harness::start();
    harness.connect();
    harness.target(Target::Erg { watts: 200 });
    assert_eq!(harness.wait_for_writes(1)[0], vec![0x05, 0xC8, 0x00]);

    harness.send(SessionCommand::SetControlLock { locked: true });
    match harness.next().body {
        ServiceEventBody::Control(control) => assert!(control.locked),
        other => panic!("expected a control event, got {other:?}"),
    }

    // A different mode is ignored, with no event and no control write.
    harness.send(SessionCommand::SetTarget(Target::Resistance { level: 30 }));
    assert!(
        harness
            .events
            .recv_timeout(Duration::from_millis(100))
            .is_err(),
        "a locked mode change publishes nothing"
    );
    assert_eq!(harness.writes().len(), 1, "and writes nothing");

    // The amount inside the active mode still changes.
    harness.target(Target::Erg { watts: 210 });
    assert_eq!(harness.wait_for_writes(2)[1], vec![0x05, 0xD2, 0x00]);

    harness.send(SessionCommand::SetControlLock { locked: false });
    match harness.next().body {
        ServiceEventBody::Control(control) => assert!(!control.locked),
        other => panic!("expected a control event, got {other:?}"),
    }
    harness.target(Target::Resistance { level: 30 });
    assert_eq!(harness.wait_for_writes(3)[2], vec![0x04, 0x2C, 0x01]);
}

#[test]
fn virtual_gear_is_not_a_control_write() {
    let mut harness = Harness::start();
    harness.connect();

    harness.target(Target::VirtualGear { gear: 7 });
    thread::sleep(Duration::from_millis(50));
    assert!(
        harness.writes().is_empty(),
        "virtual gear is a reported display value, not a trainer target"
    );
}

#[test]
fn a_target_set_before_connecting_is_written_on_link_up() {
    let mut harness = Harness::start();
    harness.target(Target::Erg { watts: 200 });
    assert!(harness.writes().is_empty(), "no link writes nothing");

    harness.connect();
    assert_eq!(
        harness.wait_for_writes(1)[0],
        vec![0x05, 0xC8, 0x00],
        "the authoritative target is written when the trainer connects"
    );
}

#[test]
fn a_reconnect_writes_the_authoritative_target_again() {
    let mut harness = Harness::start();
    harness.connect();
    harness.target(Target::Erg { watts: 210 });
    assert_eq!(harness.wait_for_writes(1)[0], vec![0x05, 0xD2, 0x00]);

    // Drop the link once; the trainer thread reconnects and the core re-sends.
    harness.drop_now.store(true, Ordering::SeqCst);
    let writes = harness.wait_for_writes(2);
    assert_eq!(
        writes[1],
        vec![0x05, 0xD2, 0x00],
        "a reconnect resets the control point, so the target is written again"
    );
}
