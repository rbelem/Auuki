//! Workout library, plan, timeline and editor payloads.
//!
//! The wire form of the domain workout: a view never parses ZWO, and the service
//! converts a draft to the typed model before it writes a file.

use serde::{Deserialize, Serialize};

/// One workout in the library, as the list and the editor see it. `error` is set
/// when the file could not be parsed, so a malformed file is a row with a message
/// instead of a hidden list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkoutSummary {
    /// File stem, which is how a command names the workout.
    pub id: String,
    pub name: String,
    pub category: String,
    /// Sum of the timed intervals, seconds.
    pub duration_s: f64,
    pub selected: bool,
    #[serde(default)]
    pub error: Option<String>,
    /// The document metadata, so opening a workout in the editor keeps it.
    #[serde(default)]
    pub meta: WorkoutMeta,
    /// The typed plan the preview, the editor and the chart read.
    #[serde(default)]
    pub plan: WorkoutPlan,
}

/// The document metadata a saved workout keeps. An absent ZWO element is an empty
/// string; the parser's own defaults were already applied when the file loaded.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkoutMeta {
    pub author: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub subcategory: String,
    pub sport_type: String,
    pub tags: String,
}

/// Every workout the service found in its directory. An empty list is a real answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkoutLibrary {
    #[serde(default)]
    pub workouts: Vec<WorkoutSummary>,
    /// Id of the selected workout, when one exists.
    #[serde(default)]
    pub selected: Option<String>,
}

/// An ordered interval plan. This is the wire form of the domain model, so a view
/// never has to parse a ZWO document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkoutPlan {
    #[serde(default)]
    pub intervals: Vec<PlanInterval>,
}

/// One interval, with the target the trainer should hold and the coach messages
/// whose offsets are measured from this interval's start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanInterval {
    /// Seconds. A timed interval's total length.
    pub duration_s: f64,
    /// Metres, for a distance interval; `duration_s` is then a zero.
    #[serde(default)]
    pub distance_m: Option<f64>,
    pub kind: WorkoutStepKind,
    pub target: PlanTarget,
    /// The far end of a ramp, when the interval rises or falls.
    #[serde(default)]
    pub end_target: Option<PlanTarget>,
    #[serde(default)]
    pub messages: Vec<PlanMessage>,
}

/// What the trainer should hold for one interval. A flat record because a ramp can
/// carry power and slope at once; absent fields mean the workout does not set them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanTarget {
    /// Fraction of FTP as a percentage, for example `88.0`.
    pub ftp_percent: Option<f64>,
    /// Absolute watts, resolved from FTP by the service when the plan starts.
    pub watts: Option<u16>,
    pub slope_percent: Option<f32>,
    pub cadence_rpm: Option<u32>,
}

/// The ZWO element an interval came from. A view branches on this for its label
/// and colour; FreeRide is a Steady element whose target is unconstrained.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkoutStepKind {
    #[default]
    Steady,
    Warmup,
    Cooldown,
    Interval,
    Recovery,
    Ramp,
    FreeRide,
}

/// A coach message. `offset_s` is measured from the interval's start; the
/// service computes the workout-global window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanMessage {
    pub offset_s: f64,
    /// Seconds the message stays up, or `None` for the rest of the step.
    #[serde(default)]
    pub duration_s: Option<u32>,
    pub message: String,
}

/// The interval clock of the selected workout. The plan travels with it, so a
/// client that attaches mid-ride has every interval without a second request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkoutTimeline {
    pub workout_id: String,
    pub plan: WorkoutPlan,
    /// Zero-based index into `plan.intervals`.
    pub interval_index: usize,
    pub interval_elapsed_s: f64,
    pub interval_remaining_s: f64,
    /// The coach message that is up right now.
    #[serde(default)]
    pub text: Option<String>,
    /// Seconds left in the pre-ride countdown (3..1), or `None` while riding.
    #[serde(default)]
    pub auto_start_s: Option<u8>,
    /// Zero-based index of the open lap.
    #[serde(default)]
    pub lap_index: u16,
    /// True once the last interval elapsed; the workout state is then Done.
    #[serde(default)]
    pub finished: bool,
}

/// What the workout editor sends to create or replace a workout. The service
/// converts it to the typed domain model, validates it, and only then writes a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkoutDraft {
    /// Existing file stem when editing; `None` for a new workout.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub author: String,
    pub description: String,
    pub category: String,
    pub subcategory: String,
    pub sport_type: String,
    pub tags: String,
    #[serde(default)]
    pub intervals: Vec<DraftInterval>,
}

/// One editable interval row. A ramp carries its start in `target` and its end
/// in `end_target`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftInterval {
    pub kind: WorkoutStepKind,
    pub duration_s: f64,
    pub target: PlanTarget,
    #[serde(default)]
    pub end_target: Option<PlanTarget>,
    #[serde(default)]
    pub messages: Vec<PlanMessage>,
}
