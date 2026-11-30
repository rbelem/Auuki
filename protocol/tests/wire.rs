//! Wire-shape tests: every command and event survives a JSON round trip, and the
//! names the UI pins stay stable.

use std::fmt::Debug;

use auuki_protocol::{
    Command, ControlMode, ControlState, DeviceState, DeviceStatus, LapSummary, Metrics,
    RecordingState, RpcError, Seq, ServiceEvent, ServiceEventBody, SessionCommand, SessionSnapshot,
    Target, UiEvent, WorkoutState,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T) {
    let json = serde_json::to_value(&value).expect("serialize");
    let back: T = serde_json::from_value(json.clone()).expect("deserialize");
    assert_eq!(back, value, "json was {json}");
}

fn render<T: Serialize>(value: T) -> serde_json::Value {
    serde_json::to_value(value).expect("serialize")
}

#[test]
fn every_command_round_trips() {
    round_trip(Command::Auth {
        token: "0123456789abcdef0123456789abcdef".to_owned(),
    });
    round_trip(Command::Attach);
    round_trip(Command::Detach);
    round_trip(Command::Resync { after: Seq(41) });
    for command in [
        SessionCommand::StartRecording,
        SessionCommand::PauseRecording,
        SessionCommand::ResumeRecording,
        SessionCommand::StopRecording,
        SessionCommand::StartWorkout,
        SessionCommand::FinishWorkout,
        SessionCommand::Lap,
        SessionCommand::ConnectDevice,
        SessionCommand::DisconnectDevice,
        SessionCommand::SetTarget(Target::Sim { grade_pct: 4.5 }),
        SessionCommand::SetControlLock { locked: true },
    ] {
        round_trip(Command::SendCommand(command));
    }
}

#[test]
fn every_event_body_round_trips() {
    let bodies = [
        ServiceEventBody::Snapshot(SessionSnapshot {
            device: DeviceState {
                status: DeviceStatus::Connected,
                name: Some("KICKR CORE 8A2F".to_owned()),
                devices: vec![],
            },
            recording: RecordingState::Paused,
            workout: WorkoutState::Started,
            control: ControlState {
                target: Some(Target::Sim { grade_pct: 4.5 }),
                locked: false,
            },
            elapsed_s: 754.0,
            metrics: None,
            laps: vec![LapSummary {
                index: 0,
                elapsed_s: 120.0,
                power_avg_watts: Some(210),
                power_max_watts: Some(330),
                heart_rate_avg_bpm: Some(140),
                heart_rate_max_bpm: Some(155),
                cadence_avg_rpm: Some(90),
                cadence_max_rpm: Some(98),
            }],
        }),
        ServiceEventBody::Recording(RecordingState::Started),
        ServiceEventBody::Workout(WorkoutState::Done),
        ServiceEventBody::Device(DeviceState {
            status: DeviceStatus::Connecting,
            name: Some("KICKR CORE 8A2F".to_owned()),
            devices: vec![],
        }),
        ServiceEventBody::Control(ControlState {
            target: Some(Target::VirtualGear { gear: 7 }),
            locked: true,
        }),
        ServiceEventBody::Tick { elapsed_s: 1.5 },
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(248),
            cadence_rpm: Some(91),
            speed_kph: Some(31.4),
            heart_rate_bpm: Some(142),
            smo2_percent: Some(53.3),
            total_hemoglobin_gdl: Some(12.16),
            core_temp_c: Some(38.12),
            skin_temp_c: Some(38.47),
            distance_km: Some(7.51),
            slope_pct: Some(3.5),
            elapsed_s: 120.0,
            power_3s_watts: Some(246),
            power_lap_avg_watts: Some(240),
            power_avg_watts: Some(235),
            power_max_watts: Some(410),
            heart_rate_lap_avg_bpm: Some(140),
            heart_rate_avg_bpm: Some(138),
            heart_rate_max_bpm: Some(161),
            cadence_lap_avg_rpm: Some(89),
            cadence_avg_rpm: Some(88),
            cadence_max_rpm: Some(101),
            interval_s: 45.0,
            energy_kcal: Some(128.0),
            gear: Some(7),
            target_ftp_percent: Some(95.0),
        }),
        ServiceEventBody::Lap(LapSummary {
            index: 1,
            elapsed_s: 60.0,
            power_avg_watts: Some(200),
            power_max_watts: Some(250),
            heart_rate_avg_bpm: Some(140),
            heart_rate_max_bpm: Some(150),
            cadence_avg_rpm: Some(88),
            cadence_max_rpm: Some(92),
        }),
        ServiceEventBody::Error {
            message: "trainer cannot express resistance".to_owned(),
        },
    ];
    for (index, body) in bodies.into_iter().enumerate() {
        round_trip(UiEvent::ServiceEvent(ServiceEvent {
            seq: Seq(index as u64 + 1),
            body,
        }));
    }
    round_trip(UiEvent::Detached);
}

#[test]
fn command_names_and_target_encoding_are_pinned() {
    assert_eq!(
        render(Command::Auth {
            token: "abc".to_owned()
        }),
        serde_json::json!({ "auth": { "token": "abc" } })
    );
    assert_eq!(render(Command::Detach), serde_json::json!("detach"));
    assert_eq!(
        render(Command::Resync { after: Seq(9) }),
        serde_json::json!({ "resync": { "after": 9 } })
    );
    assert_eq!(
        render(Command::SendCommand(SessionCommand::StartRecording)),
        serde_json::json!({ "send_command": "start_recording" })
    );
    assert_eq!(
        render(Command::SendCommand(SessionCommand::SetTarget(
            Target::Resistance { level: 3 }
        ))),
        serde_json::json!({ "send_command": { "set_target": { "resistance": { "level": 3 } } } })
    );
    assert_eq!(
        render(Command::SendCommand(SessionCommand::SetControlLock {
            locked: true
        })),
        serde_json::json!({ "send_command": { "set_control_lock": { "locked": true } } })
    );
}

#[test]
fn event_envelope_and_names_are_pinned() {
    assert_eq!(render(UiEvent::Detached), serde_json::json!("detached"));
    let tick = UiEvent::ServiceEvent(ServiceEvent {
        seq: Seq(7),
        body: ServiceEventBody::Tick { elapsed_s: 1.5 },
    });
    let pinned = serde_json::json!({ "service_event": { "seq": 7, "body": { "tick": { "elapsed_s": 1.5 } } } });
    assert_eq!(render(tick), pinned);
}

#[test]
fn metrics_round_trip_and_keep_their_wire_names() {
    let metrics = Metrics {
        power_watts: Some(248),
        cadence_rpm: Some(91),
        speed_kph: Some(31.4),
        heart_rate_bpm: Some(142),
        smo2_percent: Some(53.3),
        total_hemoglobin_gdl: Some(12.16),
        core_temp_c: Some(38.12),
        skin_temp_c: Some(38.47),
        distance_km: Some(7.51),
        slope_pct: Some(3.5),
        elapsed_s: 120.0,
        power_3s_watts: Some(246),
        power_lap_avg_watts: Some(240),
        power_avg_watts: Some(235),
        power_max_watts: Some(410),
        heart_rate_lap_avg_bpm: Some(140),
        heart_rate_avg_bpm: Some(138),
        heart_rate_max_bpm: Some(161),
        cadence_lap_avg_rpm: Some(89),
        cadence_avg_rpm: Some(88),
        cadence_max_rpm: Some(101),
        interval_s: 45.0,
        energy_kcal: Some(128.0),
        gear: Some(7),
        target_ftp_percent: Some(95.0),
    };
    round_trip(metrics);
    assert_eq!(
        render(ServiceEventBody::Metrics(metrics)),
        serde_json::json!({
            "metrics": {
                "power_watts": 248,
                "cadence_rpm": 91,
                "speed_kph": 31.4,
                "heart_rate_bpm": 142,
                "smo2_percent": 53.3,
                "total_hemoglobin_gdl": 12.16,
                "core_temp_c": 38.12,
                "skin_temp_c": 38.47,
                "distance_km": 7.51,
                "slope_pct": 3.5,
                "elapsed_s": 120.0,
                "power_3s_watts": 246,
                "power_lap_avg_watts": 240,
                "power_avg_watts": 235,
                "power_max_watts": 410,
                "heart_rate_lap_avg_bpm": 140,
                "heart_rate_avg_bpm": 138,
                "heart_rate_max_bpm": 161,
                "cadence_lap_avg_rpm": 89,
                "cadence_avg_rpm": 88,
                "cadence_max_rpm": 101,
                "interval_s": 45.0,
                "energy_kcal": 128.0,
                "gear": 7,
                "target_ftp_percent": 95.0
            }
        })
    );
}

#[test]
fn a_default_snapshot_is_the_detached_idle_view() {
    let snapshot = SessionSnapshot::default();
    assert_eq!(snapshot.recording, RecordingState::Stopped);
    assert_eq!(snapshot.workout, WorkoutState::Stopped);
    assert_eq!(snapshot.device.status, DeviceStatus::Disconnected);
    assert_eq!(snapshot.device.name, None);
    assert_eq!(snapshot.elapsed_s, 0.0);
    assert_eq!(snapshot.metrics, None);
    assert_eq!(snapshot.control.target, None);
    assert_eq!(snapshot.control.mode(), None);
}

#[test]
fn a_target_carries_exactly_one_mode() {
    let cases = [
        (Target::Erg { watts: 180 }, ControlMode::Erg),
        (Target::Sim { grade_pct: 4.5 }, ControlMode::Sim),
        (Target::Resistance { level: 3 }, ControlMode::Resistance),
        (Target::VirtualGear { gear: 7 }, ControlMode::VirtualGear),
    ];
    for (target, mode) in cases {
        assert_eq!(target.mode(), mode, "target {target:?}");
        assert_eq!(
            ControlState {
                target: Some(target),
                locked: false
            }
            .mode(),
            Some(mode)
        );
    }
}

#[test]
fn rpc_errors_keep_their_tagged_shape() {
    for error in [
        RpcError::Disconnected,
        RpcError::NotAttached,
        RpcError::Unauthorized,
        RpcError::Io {
            message: "broken pipe".to_owned(),
        },
        RpcError::FrameTooLarge { len: 5, max: 4 },
        RpcError::MalformedJson {
            message: "expected".to_owned(),
        },
    ] {
        round_trip(error);
    }
    assert_eq!(
        render(RpcError::FrameTooLarge { len: 5, max: 4 }),
        serde_json::json!({ "kind": "frame_too_large", "len": 5, "max": 4 })
    );
}
