//! The Home live sensor graph.
//!
//! The service keeps the bounded history; this module draws it as power, heart-rate and
//! muscle-oxygen polylines on one shared time axis. Each line has its own fixed-step
//! auto-scale, so a new maximum widens the axis by whole steps instead of rescaling every
//! frame. With no drawable point the card says so rather than drawing an empty box.

use crate::design::{BORDER, GRAY, RED, TILE_LABEL, WHITE, ZONE_BLUE};
use crate::protocol::{LIVE_SERIES_LEN, Metrics, RecordingState, SeriesPoint, SessionSnapshot};
use rune::{Color, El, Shape, canvas_with, col, text};

/// The time axis in seconds: the whole bounded history.
const WINDOW_S: f64 = LIVE_SERIES_LEN as f64;

/// The graph body: the empty state, or a canvas sized by its card.
pub(crate) fn view(series: &[SeriesPoint]) -> El {
    if series.iter().all(SeriesPoint::is_empty) {
        return col()
            .key("live-graph-empty")
            .w_full()
            .h_full()
            .center()
            .child(text("WAITING FOR DATA").font(TILE_LABEL).color(GRAY));
    }

    let points = series.to_vec();
    canvas_with(move |size, _scale| series_shape(&points, size))
        .key("live-graph")
        .role("image")
        .label("Live sensor graph")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
}

/// Replace the view's history with the service's snapshot, so a reattach draws at once.
pub(crate) fn apply_snapshot(series: &mut Vec<SeriesPoint>, snapshot: &SessionSnapshot) {
    *series = snapshot.series.clone();
}

/// Append one live sample. The shared ring policy keeps a repeated second from drawing twice.
pub(crate) fn apply_metrics(series: &mut Vec<SeriesPoint>, metrics: &Metrics) {
    SeriesPoint::record(series, SeriesPoint::sample(metrics));
}

/// A fresh ride starts with an empty graph, not the previous ride's shape.
pub(crate) fn recording_changed(
    series: &mut Vec<SeriesPoint>,
    previous: RecordingState,
    next: RecordingState,
) {
    if next == RecordingState::Started && previous == RecordingState::Stopped {
        series.clear();
    }
}

/// The shape painted inside the laid-out canvas. Pure: the same series and size always give
/// the same shape, which is what the headless scenes rely on.
fn series_shape(series: &[SeriesPoint], size: [f32; 2]) -> Shape {
    let [width, height] = size;
    let mut shape = Shape::new().rect([0.0, height - 1.0, width, 1.0], BORDER);
    for line in [Line::Power, Line::HeartRate, Line::SmO2] {
        let points = points(series, size, line);
        if points.len() >= 2 {
            shape = shape.stroke(points, 1.5, line.color());
        }
    }
    shape
}

/// One drawable metric and its own scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Power,
    HeartRate,
    SmO2,
}

impl Line {
    fn value(self, point: &SeriesPoint) -> Option<f64> {
        match self {
            Self::Power => point.power_watts.map(f64::from),
            Self::HeartRate => point.heart_rate_bpm.map(f64::from),
            Self::SmO2 => point.smo2_percent,
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Power => WHITE,
            Self::HeartRate => RED,
            Self::SmO2 => ZONE_BLUE,
        }
    }

    /// The vertical domain. The ceiling only moves in whole steps, so the line stays put
    /// while a rider holds a steady effort.
    fn domain(self, series: &[SeriesPoint]) -> (f64, f64) {
        let values: Vec<f64> = series
            .iter()
            .filter_map(|point| self.value(point))
            .filter(|value| value.is_finite())
            .collect();
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        match self {
            Self::Power => (0.0, ceiling(high, 250.0, 50.0)),
            Self::HeartRate => (floor_step(low, 20.0), ceiling(high, 200.0, 20.0)),
            Self::SmO2 => (0.0, 100.0),
        }
    }
}

/// Points for one line in canvas coordinates. A series with no value for this metric draws
/// nothing, so a rider without a heart-rate strap does not get a flat line at the bottom.
fn points(series: &[SeriesPoint], size: [f32; 2], line: Line) -> Vec<[f32; 2]> {
    let [width, height] = size;
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let (low, high) = line.domain(series);
    let span = (high - low).max(1.0);
    let last = series.last().map(|point| point.elapsed_s).unwrap_or(0.0);
    let margin = 2.0_f32;

    series
        .iter()
        .filter_map(|point| {
            let value = line.value(point)?;
            if !value.is_finite() {
                return None;
            }
            let ago = (last - point.elapsed_s).max(0.0);
            let x = (f64::from(width) * (1.0 - ago / WINDOW_S)).clamp(0.0, f64::from(width));
            let fraction = ((value - low) / span).clamp(0.0, 1.0) as f32;
            let y = height - margin - fraction * (height - 2.0 * margin);
            Some([x as f32, y])
        })
        .collect()
}

/// Raised to the next multiple of step, never below floor.
fn ceiling(value: f64, floor: f64, step: f64) -> f64 {
    let value = if value.is_finite() { value } else { floor };
    ((value / step).ceil() * step).max(floor)
}

/// Lowered to the previous multiple of step.
fn floor_step(value: f64, step: f64) -> f64 {
    if value.is_finite() {
        (value / step).floor() * step
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(second: f64, watts: i32, bpm: u32) -> SeriesPoint {
        SeriesPoint {
            elapsed_s: second,
            power_watts: Some(watts),
            heart_rate_bpm: Some(bpm),
            smo2_percent: None,
        }
    }

    fn series() -> Vec<SeriesPoint> {
        (0..10)
            .map(|i| point(f64::from(i), 100 + i * 20, u32::try_from(100 + i).unwrap()))
            .collect()
    }

    #[test]
    fn a_series_with_no_drawable_value_has_no_line() {
        let empty = vec![SeriesPoint::default(); 5];
        assert!(points(&empty, [420.0, 120.0], Line::Power).is_empty());
    }

    #[test]
    fn points_stay_inside_the_canvas_and_move_left_to_right() {
        let points = points(&series(), [420.0, 120.0], Line::Power);
        assert_eq!(points.len(), 10);
        assert!(points.windows(2).all(|pair| pair[0][0] <= pair[1][0]));
        for [x, y] in points {
            assert!((0.0..=420.0).contains(&x));
            assert!((0.0..=120.0).contains(&y));
        }
    }

    #[test]
    fn the_ceiling_moves_in_whole_steps_not_every_sample() {
        assert_eq!(ceiling(251.0, 250.0, 50.0), 300.0);
        assert_eq!(ceiling(299.0, 250.0, 50.0), 300.0);
        assert_eq!(ceiling(301.0, 250.0, 50.0), 350.0);
        assert_eq!(ceiling(f64::NAN, 250.0, 50.0), 250.0);
    }

    #[test]
    fn a_missing_metric_draws_no_line() {
        let no_hr: Vec<SeriesPoint> = series()
            .into_iter()
            .map(|mut point| {
                point.heart_rate_bpm = None;
                point
            })
            .collect();
        assert!(points(&no_hr, [420.0, 120.0], Line::HeartRate).is_empty());
        assert!(!points(&no_hr, [420.0, 120.0], Line::Power).is_empty());
    }

    #[test]
    fn smo2_is_drawn_only_when_the_sample_carries_it() {
        let mut with_smo2 = series();
        with_smo2[3].smo2_percent = Some(53.3);
        assert_eq!(points(&with_smo2, [420.0, 120.0], Line::SmO2).len(), 1);
        assert!(points(&series(), [420.0, 120.0], Line::SmO2).is_empty());
    }

    #[test]
    fn the_ring_keeps_one_point_per_second_and_is_bounded() {
        let mut buffer = Vec::new();
        SeriesPoint::record(&mut buffer, point(1.0, 180, 100));
        SeriesPoint::record(&mut buffer, point(1.0, 220, 101));
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer[0].power_watts, Some(220));

        for second in 2..=u32::try_from(LIVE_SERIES_LEN).unwrap() + 2 {
            SeriesPoint::record(&mut buffer, point(f64::from(second), 180, 100));
        }
        assert_eq!(buffer.len(), LIVE_SERIES_LEN);
        assert_eq!(buffer.last().map(|p| p.elapsed_s), Some(122.0));
    }

    #[test]
    fn a_backwards_clock_restarts_the_ring() {
        let mut buffer = Vec::new();
        SeriesPoint::record(&mut buffer, point(50.0, 180, 100));
        SeriesPoint::record(&mut buffer, point(1.0, 200, 110));
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer[0].elapsed_s, 1.0);
    }
}
