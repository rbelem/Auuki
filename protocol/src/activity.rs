//! Persisted activity history and the ride report a view draws from it.
//!
//! An activity summary is what the service keeps beside the FIT file: the list row and
//! the report both read it. Laps and the power-zone histogram travel with the summary, so
//! opening a ride never needs a second request or a FIT decode in the UI.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::LapSummary;

/// The PWA's seven power zones. The service writes seconds per zone, low to high.
pub const POWER_ZONE_COUNT: usize = 7;

/// One finished ride, newest first in the history. The private FIT path is for the export
/// action only: a view must never render or log it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivitySummary {
    /// Stable id, also the FIT file stem.
    pub id: String,
    /// The name the report shows, for example `Ride 2026-11-30 18:04`.
    pub name: String,
    /// `YYYY-MM-DD HH:MM`, UTC, for display.
    pub started_at: String,
    /// Unix seconds, for ordering without parsing the display string.
    pub started_unix: i64,
    /// Moving seconds, the same value the FIT session writes as total timer time.
    pub duration_s: f64,
    pub distance_m: f64,
    #[serde(default)]
    pub average_power_watts: Option<i32>,
    #[serde(default)]
    pub max_power_watts: Option<i32>,
    #[serde(default)]
    pub average_heart_rate_bpm: Option<u32>,
    #[serde(default)]
    pub max_heart_rate_bpm: Option<u32>,
    /// Per-lap rows for the report, in ride order.
    #[serde(default)]
    pub laps: Vec<LapSummary>,
    /// Seconds in each of the seven power zones, low to high. Always `POWER_ZONE_COUNT`
    /// entries when the service wrote the summary.
    #[serde(default)]
    pub power_zones_s: Vec<f64>,
    /// The app-private FIT file, so the report can export it. Never rendered.
    #[serde(default)]
    pub fit: Option<PathBuf>,
}

/// Every recorded ride the service can list, plus a load or delete problem. An error never
/// hides the rows that remain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityHistory {
    #[serde(default)]
    pub activities: Vec<ActivitySummary>,
    #[serde(default)]
    pub error: Option<String>,
}

impl ActivityHistory {
    /// True when the list has no rows and no problem to report.
    pub fn is_empty(&self) -> bool {
        self.activities.is_empty() && self.error.is_none()
    }
}
