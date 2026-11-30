//! Named headless scenes for Rune's `--scene` flag and the UI tests.
//!
//! Kept out of `lib.rs` to stay under the 600-line guardrail.

use crate::protocol;
use crate::protocol::{
    DeviceRole, DeviceSlot, DeviceStatus, RecordingState, Seq, SeriesPoint, ServiceEvent,
    ServiceEventBody, SessionSnapshot, Settings,
};
use crate::{Screen, State};

/// A named headless scene: Rune's AppSpec takes a slice of these.
pub type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("home", home_scene),
    ("settings", settings_scene),
    ("workouts", workouts_scene),
    ("attached", attached),
    ("paused", paused),
    ("finished", finished),
    ("desynced", desynced),
];

/// `--scene home`: the loaded Home screen.
pub fn home_scene(s: &mut State) {
    s.screen = Screen::Home;
}

/// `--scene settings`: the Settings screen with live cards and a full document.
pub fn settings_scene(s: &mut State) {
    s.screen = Screen::Settings;
    s.apply(event(settings_snapshot()));
    s.devices = vec![
        protocol::DeviceInfo {
            id: "AA:10".to_owned(),
            name: "ASSIOMA 221".to_owned(),
            role: DeviceRole::PowerMeter,
        },
        protocol::DeviceInfo {
            id: "AA:11".to_owned(),
            name: "MOXY 5".to_owned(),
            role: DeviceRole::SmO2,
        },
    ];
}

/// `--scene workouts`: the Workouts screen.
pub fn workouts_scene(s: &mut State) {
    s.screen = Screen::Workouts;
}

fn event(snapshot: SessionSnapshot) -> ServiceEvent {
    ServiceEvent {
        seq: Seq(1),
        body: ServiceEventBody::Snapshot(snapshot),
    }
}

fn slot(id: &str, role: DeviceRole, name: &str) -> DeviceSlot {
    DeviceSlot {
        id: id.to_owned(),
        role,
        status: DeviceStatus::Connected,
        name: Some(name.to_owned()),
    }
}

fn live_metrics() -> protocol::Metrics {
    protocol::Metrics {
        power_watts: Some(179),
        cadence_rpm: Some(82),
        speed_kph: Some(18.8),
        heart_rate_bpm: Some(115),
        smo2_percent: Some(53.3),
        total_hemoglobin_gdl: Some(12.16),
        core_temp_c: Some(38.12),
        skin_temp_c: Some(38.47),
        distance_km: Some(13.78),
        slope_pct: Some(2.1),
        elapsed_s: 754.0,
        power_3s_watts: Some(182),
        power_lap_avg_watts: Some(190),
        power_avg_watts: Some(181),
        power_max_watts: Some(310),
        heart_rate_lap_avg_bpm: Some(118),
        heart_rate_avg_bpm: Some(115),
        heart_rate_max_bpm: Some(131),
        cadence_lap_avg_rpm: Some(84),
        cadence_avg_rpm: Some(82),
        cadence_max_rpm: Some(96),
        interval_s: 348.0,
        energy_kcal: Some(425.0),
        gear: Some(4),
        target_ftp_percent: Some(72.0),
    }
}

/// A deterministic 90-second graph history for the Headless scenes. The shape repeats, so a
/// regenerated golden differs only when the renderer changes, never because a clock moved.
fn live_series() -> Vec<SeriesPoint> {
    let points = 90;
    (0..points)
        .map(|index| {
            let i = index as i64;
            SeriesPoint {
                elapsed_s: 754.0 - f64::from(points - 1 - index),
                power_watts: Some(179 + (i * 7 % 41) as i32 - 20),
                heart_rate_bpm: Some(u32::try_from(115 + i * 3 % 20).unwrap()),
                smo2_percent: Some(53.3 + (i % 7) as f64 * 0.1),
            }
        })
        .collect()
}

fn live_snapshot() -> SessionSnapshot {
    SessionSnapshot {
        device: protocol::DeviceState {
            status: DeviceStatus::Connected,
            name: Some("KICKR CORE 8A2F".to_owned()),
            devices: vec![
                slot("AA:01", DeviceRole::Controllable, "KICKR CORE 8A2F"),
                slot("AA:02", DeviceRole::HeartRate, "POLAR H10"),
            ],
        },
        recording: RecordingState::Started,
        workout: protocol::WorkoutState::Started,
        control: protocol::ControlState {
            target: Some(protocol::Target::Erg { watts: 180 }),
            locked: false,
        },
        elapsed_s: 754.0,
        metrics: Some(live_metrics()),
        activity: None,
        settings: Settings::default(),
        laps: Vec::new(),
        series: live_series(),
    }
}

fn settings_snapshot() -> SessionSnapshot {
    let mut snapshot = live_snapshot();
    snapshot.device.devices = vec![
        slot("AA:01", DeviceRole::Controllable, "KICKR CORE 8A2F"),
        slot("AA:02", DeviceRole::PowerMeter, "ASSIOMA 221"),
        slot("AA:03", DeviceRole::SpeedCadence, "WAHOO CADENCE"),
        slot("AA:04", DeviceRole::HeartRate, "POLAR H10"),
        slot("AA:05", DeviceRole::SmO2, "MOXY 5"),
        slot("AA:06", DeviceRole::CoreTemp, "CORE 0A1B"),
    ];
    snapshot.settings = Settings {
        ftp_watts: 250,
        weight_kg: 78.5,
        ..Settings::default()
    };
    snapshot
}

/// The shape of a live ride, delivered through [`State::apply`] like a real service event, so
/// the scene exercises the subscribe path without a socket.
pub fn attached(s: &mut State) {
    s.apply(event(live_snapshot()));
}

/// `--scene paused`: mid-workout pause.
pub fn paused(s: &mut State) {
    attached(s);
    s.session.recording = RecordingState::Paused;
}

/// `--scene finished`: a stopped ride with a written activity ready to save. The absolute
/// path is a fixture for the service's private file; the view must never render it.
pub fn finished(s: &mut State) {
    attached(s);
    s.session.recording = RecordingState::Stopped;
    s.session.elapsed_s = 0.0;
    s.session.activity = Some(std::path::PathBuf::from(
        "/data/user/0/dev.rune.hello/files/auuki-activity.fit",
    ));
}

/// `--scene desynced`: after a missed event, what the resync banner looks like.
pub fn desynced(s: &mut State) {
    attached(s);
    s.needs_resync = true;
}

pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}
