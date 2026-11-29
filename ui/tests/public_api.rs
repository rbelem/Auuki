//! Integration tests over auuki-ui's public surface.
//!
//! These run with cargo test, no GPU and no window. They pin the parts a service
//! or another client can observe: the clock formatter, the control-mode mapping,
//! and the wire shapes of the protocol. The in-crate unit tests keep covering the
//! private event application loop; these make sure the same contract is still
//! reachable from outside the crate.

use auuki_ui::clock;
use auuki_ui::protocol::{
    ControlMode, ControlState, DeviceState, DeviceStatus, RecordingState, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, SessionSnapshot, Target, UiCommand, UiEvent, WorkoutState,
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
        (
            Target::Resistance { level: 3 },
            ControlMode::Resistance,
        ),
        (
            Target::VirtualGear { gear: 7 },
            ControlMode::VirtualGear,
        ),
    ];
    for (target, expected) in cases {
        assert_eq!(target.mode(), expected, "target {target:?}");
        let control = ControlState {
            target: Some(target),
        };
        assert_eq!(control.mode(), Some(expected), "control for {target:?}");
    }
    assert_eq!(ControlState::default().mode(), None);
}

#[test]
fn ui_commands_keep_their_wire_shape_through_json() {
    let commands = [
        UiCommand::Attach,
        UiCommand::Detach,
        UiCommand::Resync { after: Seq(41) },
        UiCommand::SendCommand(SessionCommand::SetTarget(Target::Erg { watts: 210 })),
        UiCommand::SendCommand(SessionCommand::PauseRecording),
    ];
    for command in commands {
        let json = serde_json::to_string(&command).expect("serialize command");
        let back: UiCommand = serde_json::from_str(&json).expect("deserialize command");
        assert_eq!(back, command, "json was {json}");
    }

    let resync = serde_json::to_value(UiCommand::Resync { after: Seq(9) }).unwrap();
    assert_eq!(resync, serde_json::json!({ "resync": { "after": 9 } }));
    let detach = serde_json::to_value(UiCommand::Detach).unwrap();
    assert_eq!(detach, serde_json::json!("detach"));
}

#[test]
fn service_events_keep_their_wire_shape_through_json() {
    let event = UiEvent::ServiceEvent(ServiceEvent {
        seq: Seq(3),
        body: ServiceEventBody::Tick { elapsed_s: 1.5 },
    });
    let json = serde_json::to_string(&event).expect("serialize event");
    let back: UiEvent = serde_json::from_str(&json).expect("deserialize event");
    assert_eq!(back, event, "json was {json}");
    assert_eq!(
        serde_json::to_value(UiEvent::Detached).unwrap(),
        serde_json::json!("detached")
    );
}

#[test]
fn a_snapshot_round_trips_through_json_unchanged() {
    let snapshot = SessionSnapshot {
        device: DeviceState {
            status: DeviceStatus::Connected,
            name: Some("KICKR CORE 8A2F".to_owned()),
        },
        recording: RecordingState::Paused,
        workout: WorkoutState::Started,
        control: ControlState {
            target: Some(Target::Sim { grade_pct: 4.5 }),
        },
        elapsed_s: 754.0,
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
    assert_eq!(snapshot.control.target, None);
    assert_eq!(snapshot.control.mode(), None);
}
