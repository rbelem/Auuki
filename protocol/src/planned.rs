//! Planned workouts from a rider's Intervals.icu calendar.
//!
//! The calendar is fetched around today. Loading, an empty calendar and a failed request
//! are three distinct values, so a view never invents a row or hides an error.

use serde::{Deserialize, Serialize};

use crate::WorkoutPlan;

/// One calendar event, as the service last fetched it. `date` is the event's local
/// calendar date in `YYYY-MM-DD`; the service selects at most one event for today.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlannedWorkout {
    /// The Intervals.icu event id.
    pub id: String,
    /// `YYYY-MM-DD`, the calendar's local date.
    pub date: String,
    pub name: String,
    pub category: String,
    #[serde(default)]
    pub duration_s: f64,
    /// The structured steps when the calendar provides them. Empty otherwise.
    #[serde(default)]
    pub plan: WorkoutPlan,
    pub selected: bool,
}

/// The calendar around today, as the PLANNED section draws it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlannedWorkouts {
    /// A refresh is in flight. The previous rows may still be present.
    #[serde(default)]
    pub loading: bool,
    /// Why the last fetch failed. Set only when the fetch failed.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub workouts: Vec<PlannedWorkout>,
    /// Id of the one event selected for today, when the calendar has one.
    #[serde(default)]
    pub selected: Option<String>,
}
