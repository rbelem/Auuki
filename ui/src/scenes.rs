//! Named headless scenes for Rune's `--scene` flag and the UI tests.
//!
//! Kept out of `lib.rs` to stay under the 600-line guardrail.

use crate::protocol;
use crate::protocol::{
    ActivityHistory, ActivitySummary, DeviceRole, DeviceSlot, DeviceStatus, LapSummary,
    POWER_ZONE_COUNT, PlanInterval, PlanTarget, PlannedWorkout, PlannedWorkouts, RecordingState,
    Seq, SeriesPoint, ServiceEvent, ServiceEventBody, SessionSnapshot, Settings, WorkoutLibrary,
    WorkoutMeta, WorkoutPlan, WorkoutStepKind, WorkoutSummary, WorkoutTimeline,
};
use crate::{Screen, State};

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

/// `--scene workouts`: the Workouts screen with a library on the wire.
pub fn workouts_scene(s: &mut State) {
    s.screen = Screen::Workouts;
    s.session.workouts = workout_library();
    s.session.planned = planned_fixture();
    s.session.history = history_fixture();
    s.workouts.expanded_activity = Some("activity-1".to_owned());
    s.workouts.report = Some("activity-1".to_owned());
}

fn planned_fixture() -> PlannedWorkouts {
    PlannedWorkouts {
        loading: false,
        error: None,
        workouts: vec![PlannedWorkout {
            id: "i9001".to_owned(),
            date: "2026-11-30".to_owned(),
            name: "Sweet Spot 3x12".to_owned(),
            category: "WORKOUT".to_owned(),
            duration_s: 3600.0,
            plan: WorkoutPlan {
                intervals: vec![plan_interval(1200.0, WorkoutStepKind::Steady, 88.0)],
            },
            selected: true,
        }],
        selected: Some("i9001".to_owned()),
    }
}

fn history_fixture() -> ActivityHistory {
    ActivityHistory {
        activities: vec![ActivitySummary {
            id: "activity-1".to_owned(),
            name: "Ride 2026-11-29 18:04".to_owned(),
            started_at: "2026-11-29 18:04".to_owned(),
            started_unix: 1_800_000_000,
            duration_s: 2700.0,
            distance_m: 21_400.0,
            average_power_watts: Some(196),
            max_power_watts: Some(412),
            average_heart_rate_bpm: Some(141),
            max_heart_rate_bpm: Some(172),
            laps: vec![
                LapSummary {
                    index: 0,
                    elapsed_s: 900.0,
                    power_avg_watts: Some(190),
                    power_max_watts: Some(380),
                    heart_rate_avg_bpm: Some(138),
                    heart_rate_max_bpm: Some(160),
                    cadence_avg_rpm: Some(88),
                    cadence_max_rpm: Some(95),
                },
                LapSummary {
                    index: 1,
                    elapsed_s: 900.0,
                    power_avg_watts: Some(202),
                    power_max_watts: Some(412),
                    heart_rate_avg_bpm: Some(144),
                    heart_rate_max_bpm: Some(172),
                    cadence_avg_rpm: Some(90),
                    cadence_max_rpm: Some(98),
                },
            ],
            power_zones_s: vec![60.0; POWER_ZONE_COUNT],
            fit: Some(std::path::PathBuf::from(
                "/data/user/0/dev.rune.hello/files/activity-1.fit",
            )),
        }],
        error: None,
    }
}

/// `--scene workouts_empty`: the honest empty state of a library with no files.
pub fn workouts_empty_scene(s: &mut State) {
    s.screen = Screen::Workouts;
    s.session.workouts = WorkoutLibrary::default();
}

/// `--scene editor`: the workout editor on the EDITOR tab.
pub fn editor_scene(s: &mut State) {
    s.screen = Screen::Workouts;
    s.session.workouts = workout_library();
    s.workouts.tab = crate::workouts::WorkoutsTab::Editor;
    s.workouts.editor = crate::workouts::Editor::from_summary(&workout_library().workouts[0]);
}

fn plan_interval(duration_s: f64, kind: WorkoutStepKind, ftp: f64) -> PlanInterval {
    PlanInterval {
        duration_s,
        distance_m: None,
        kind,
        target: PlanTarget {
            ftp_percent: Some(ftp),
            ..PlanTarget::default()
        },
        end_target: None,
        messages: Vec::new(),
    }
}

fn dijon_plan() -> WorkoutPlan {
    WorkoutPlan {
        intervals: vec![
            plan_interval(300.0, WorkoutStepKind::Warmup, 55.0),
            plan_interval(60.0, WorkoutStepKind::Interval, 121.0),
            plan_interval(60.0, WorkoutStepKind::Recovery, 60.0),
            plan_interval(60.0, WorkoutStepKind::Interval, 121.0),
            plan_interval(60.0, WorkoutStepKind::Recovery, 60.0),
            plan_interval(300.0, WorkoutStepKind::Cooldown, 50.0),
        ],
    }
}

fn workout_library() -> WorkoutLibrary {
    WorkoutLibrary {
        workouts: vec![
            WorkoutSummary {
                id: "dijon".to_owned(),
                name: "Dijon".to_owned(),
                category: "VO2 Max".to_owned(),
                duration_s: 840.0,
                selected: true,
                error: None,
                meta: WorkoutMeta {
                    author: "Auuki".to_owned(),
                    name: "Dijon".to_owned(),
                    description: "60/60s or 60 sec ON at 121% of FTP followed by 60 sec OFF."
                        .to_owned(),
                    category: "VO2 Max".to_owned(),
                    subcategory: String::new(),
                    sport_type: "bike".to_owned(),
                    tags: String::new(),
                },
                plan: dijon_plan(),
            },
            WorkoutSummary {
                id: "chili".to_owned(),
                name: "Chili Pepper".to_owned(),
                category: "VO2 Max".to_owned(),
                duration_s: 1800.0,
                selected: false,
                error: None,
                meta: WorkoutMeta {
                    name: "Chili Pepper".to_owned(),
                    category: "VO2 Max".to_owned(),
                    sport_type: "bike".to_owned(),
                    ..WorkoutMeta::default()
                },
                plan: WorkoutPlan {
                    intervals: vec![plan_interval(1800.0, WorkoutStepKind::Steady, 88.0)],
                },
            },
            WorkoutSummary {
                id: "broken".to_owned(),
                name: "broken".to_owned(),
                category: String::new(),
                duration_s: 0.0,
                selected: false,
                error: Some("missing <workout> element".to_owned()),
                meta: WorkoutMeta {
                    name: "broken".to_owned(),
                    ..WorkoutMeta::default()
                },
                plan: WorkoutPlan::default(),
            },
        ],
        selected: Some("dijon".to_owned()),
    }
}

fn live_timeline() -> WorkoutTimeline {
    WorkoutTimeline {
        workout_id: "dijon".to_owned(),
        plan: dijon_plan(),
        interval_index: 1,
        interval_elapsed_s: 20.0,
        interval_remaining_s: 40.0,
        text: Some("Hold 121%".to_owned()),
        auto_start_s: None,
        lap_index: 1,
        finished: false,
    }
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
        course: Default::default(),
        workouts: workout_library(),
        timeline: Some(live_timeline()),
        series: live_series(),
        history: ActivityHistory::default(),
        planned: PlannedWorkouts::default(),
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
