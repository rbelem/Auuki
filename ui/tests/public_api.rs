//! Integration tests over auuki-ui's public surface.
//!
//! These run with cargo test, no GPU, no window and no service. They pin the parts another
//! client can observe: the clock formatter, the control-mode mapping, the wire shapes the UI
//! writes, and the shared protocol re-export.

use auuki_ui::clock;
use auuki_ui::protocol::{
    Command, ControlMode, ControlState, DeviceState, DeviceStatus, RecordingState, Seq,
    ServiceEvent, ServiceEventBody, SessionCommand, SessionSnapshot, Settings, Target,
    WorkoutState,
};

#[test]
fn the_clock_renders_minutes_and_seconds_and_clamps_negative_time() {
    assert_eq!(clock(0.0), "00:00");
    assert_eq!(clock(59.9), "00:59");
    assert_eq!(clock(60.0), "01:00");
    assert_eq!(clock(754.9), "12:34");
    assert_eq!(clock(-3.0), "00:00");
}

#[test]
fn every_target_supplies_the_matching_control_mode() {
    let cases = [
        (Target::Erg { watts: 180 }, ControlMode::Erg),
        (Target::Sim { grade_pct: 4.5 }, ControlMode::Sim),
        (Target::Resistance { level: 3 }, ControlMode::Resistance),
        (Target::VirtualGear { gear: 7 }, ControlMode::VirtualGear),
    ];
    for (target, expected) in cases {
        assert_eq!(target.mode(), expected, "target {target:?}");
        let control = ControlState {
            target: Some(target),
            locked: false,
        };
        assert_eq!(control.mode(), Some(expected), "control for {target:?}");
    }
    assert_eq!(ControlState::default().mode(), None);
    assert!(
        !ControlState::default().locked,
        "the initial control is unlocked"
    );
}

#[test]
fn commands_keep_their_wire_shape_through_json() {
    let commands = [
        Command::Auth {
            token: "0123456789abcdef0123456789abcdef".to_owned(),
        },
        Command::Attach,
        Command::Detach,
        Command::Resync { after: Seq(41) },
        Command::SendCommand(SessionCommand::SetTarget(Target::Erg { watts: 210 })),
        Command::SendCommand(SessionCommand::PauseRecording),
    ];
    for command in commands {
        let json = serde_json::to_string(&command).expect("serialize command");
        let back: Command = serde_json::from_str(&json).expect("deserialize command");
        assert_eq!(back, command, "json was {json}");
    }
}

#[test]
fn service_events_keep_their_wire_shape_through_json() {
    let event = ServiceEvent {
        seq: Seq(3),
        body: ServiceEventBody::Tick { elapsed_s: 1.5 },
    };
    let json = serde_json::to_string(&event).expect("serialize event");
    let back: ServiceEvent = serde_json::from_str(&json).expect("deserialize event");
    assert_eq!(back, event, "json was {json}");
}

#[test]
fn a_snapshot_round_trips_through_json_unchanged() {
    let snapshot = SessionSnapshot {
        device: DeviceState {
            status: DeviceStatus::Connected,
            name: Some("KICKR CORE 8A2F".to_owned()),
            devices: Vec::new(),
        },
        recording: RecordingState::Paused,
        workout: WorkoutState::Started,
        control: ControlState {
            target: Some(Target::Sim { grade_pct: 4.5 }),
            locked: false,
        },
        elapsed_s: 754.0,
        metrics: None,
        activity: None,
        settings: Settings::default(),
        laps: Vec::new(),
        course: Default::default(),
        workouts: Default::default(),
        timeline: None,
        series: Vec::new(),
        history: Default::default(),
        planned: Default::default(),
    };
    let json = serde_json::to_string(&snapshot).expect("serialize snapshot");
    let back: SessionSnapshot = serde_json::from_str(&json).expect("deserialize snapshot");
    assert_eq!(back, snapshot);
}

#[test]
fn the_default_snapshot_is_the_detached_idle_view() {
    let snapshot = SessionSnapshot::default();
    assert_eq!(snapshot.recording, RecordingState::Stopped);
    assert_eq!(snapshot.workout, WorkoutState::Stopped);
    assert_eq!(snapshot.device.status, DeviceStatus::Disconnected);
    assert_eq!(snapshot.device.name, None);
    assert_eq!(snapshot.elapsed_s, 0.0);
    assert_eq!(snapshot.metrics, None);
    assert_eq!(snapshot.activity, None);
    assert_eq!(snapshot.control.target, None);
    assert_eq!(snapshot.control.mode(), None);
    assert_eq!(snapshot.settings, Settings::default());
}
