//! The bounded one-second series the Home graph draws.

use serde::{Deserialize, Serialize};

use super::Metrics;

/// How many one-second points the live graph series keeps. Bounded so a long ride cannot
/// grow the wire payload without limit; 120 points is two minutes at 1 Hz.
pub const LIVE_SERIES_LEN: usize = 120;

/// One point of the bounded live series the Home graph draws. A point carries only the
/// metrics a graph needs, so the series stays small: power, heart rate and muscle oxygen.
/// The service and the UI derive it from the same decorated sample, so a reattach draws the
/// same shape the live view had.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesPoint {
    /// Seconds elapsed when the sample was taken. The graph's time axis.
    pub elapsed_s: f64,
    pub power_watts: Option<i32>,
    pub heart_rate_bpm: Option<u32>,
    pub smo2_percent: Option<f64>,
}

impl SeriesPoint {
    /// Project one decorated sample into the graph's shape. Pure, so the service and the UI
    /// cannot disagree about what a point is.
    pub fn sample(metrics: &Metrics) -> Self {
        Self {
            elapsed_s: metrics.elapsed_s,
            power_watts: metrics.power_watts,
            heart_rate_bpm: metrics.heart_rate_bpm,
            smo2_percent: metrics.smo2_percent,
        }
    }

    /// True when the point has nothing a graph can draw.
    pub fn is_empty(&self) -> bool {
        self.power_watts.is_none() && self.heart_rate_bpm.is_none() && self.smo2_percent.is_none()
    }

    /// Append one point to a bounded ring. A repeated second replaces its point instead of
    /// adding a second one, a clock that goes backwards starts a new ride, and the oldest
    /// point is dropped past [`LIVE_SERIES_LEN`]. The service and the UI share this policy
    /// so a live view and a reattached one draw the same shape.
    pub fn record(series: &mut Vec<Self>, point: Self) {
        if let Some(last) = series.last_mut() {
            if point.elapsed_s == last.elapsed_s {
                *last = point;
                return;
            }
            if point.elapsed_s < last.elapsed_s {
                series.clear();
            }
        }
        series.push(point);
        if series.len() > LIVE_SERIES_LEN {
            let excess = series.len() - LIVE_SERIES_LEN;
            series.drain(..excess);
        }
    }
}
