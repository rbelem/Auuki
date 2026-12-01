//! The Home workout chart, built from the selected plan.
//!
//! A loaded workout draws one bar per interval: width by duration (or distance),
//! height by target intensity, colour by power zone. With no workout loaded the
//! card is empty; there is no sample silhouette.

use crate::design::{YELLOW, ZONE_BLUE, ZONE_GRAY, ZONE_ORANGE, ZONE_RED};
use crate::protocol::{PlanTarget, WorkoutPlan};
use rune::{Color, El, el, row};

/// The tallest bar at height scale 1.
const MAX_BAR_HEIGHT: f32 = 96.0;
/// A target of zero (free ride) still shows a thin baseline.
const MIN_BAR_HEIGHT: f32 = 6.0;
/// The percentage that maps to MAX_BAR_HEIGHT.
const MAX_PERCENT: f64 = 160.0;

/// An empty chart body, for a rider with no workout selected.
pub fn empty() -> El {
    el().w_full().h_full()
}

/// A bottom-aligned bar chart for one plan, width points wide.
pub fn from_plan(plan: &WorkoutPlan, width: f32, height_scale: f32, playhead: Option<f64>) -> El {
    let specs = bar_specs(plan, width);
    if specs.is_empty() {
        return empty();
    }
    let mut bars = row().w_full().h_full().items_end();
    bars = playhead_overlay(bars, width, playhead);
    for (bar_width, height, color) in specs {
        bars = bars.child(
            el().w(bar_width)
                .h((height * height_scale).max(MIN_BAR_HEIGHT))
                .fill(color),
        );
    }
    bars
}

/// Width, height and colour for every interval. Pure, so the mapping is testable.
fn bar_specs(plan: &WorkoutPlan, width: f32) -> Vec<(f32, f32, Color)> {
    if plan.intervals.is_empty() {
        return Vec::new();
    }
    let weights: Vec<f32> = plan.intervals.iter().map(interval_weight).collect();
    let total: f32 = weights.iter().sum::<f32>().max(1.0);
    plan.intervals
        .iter()
        .zip(weights)
        .map(|(interval, weight)| {
            (
                (width * weight / total).max(1.0),
                bar_height(&interval.target),
                zone_color(interval.target.ftp_percent),
            )
        })
        .collect()
}

/// A timed interval weighs its seconds; a distance interval converts at roughly
/// 36 km/h so it still occupies a sensible slice.
fn interval_weight(interval: &crate::protocol::PlanInterval) -> f32 {
    if interval.duration_s > 0.0 {
        interval.duration_s as f32
    } else {
        interval
            .distance_m
            .map(|metres| (metres / 10.0) as f32)
            .unwrap_or(1.0)
            .max(1.0)
    }
}

fn bar_height(target: &PlanTarget) -> f32 {
    let percent = target
        .ftp_percent
        .or_else(|| target.watts.map(|watts| f64::from(watts) / 2.0));
    match percent {
        Some(percent) => {
            let clamped = percent.clamp(0.0, MAX_PERCENT);
            ((clamped / MAX_PERCENT) as f32 * MAX_BAR_HEIGHT).max(MIN_BAR_HEIGHT)
        }
        // Slope or free ride: a baseline bar, not a guess about watts.
        None => MIN_BAR_HEIGHT,
    }
}

fn zone_color(ftp_percent: Option<f64>) -> Color {
    match ftp_percent.unwrap_or(0.0) {
        percent if percent < 56.0 => ZONE_GRAY,
        percent if percent < 91.0 => ZONE_BLUE,
        percent if percent < 106.0 => YELLOW,
        percent if percent < 121.0 => ZONE_ORANGE,
        _ => ZONE_RED,
    }
}

fn playhead_overlay(mut bars: El, width: f32, playhead: Option<f64>) -> El {
    if let Some(progress) = playhead {
        let x = (progress.clamp(0.0, 1.0) as f32 * width).clamp(0.0, width);
        bars = bars
            .child(
                el().absolute(0.0, 0.0)
                    .w(x)
                    .h_full()
                    .fill(YELLOW.alpha(0.06)),
            )
            .child(
                el().key("chart-playhead")
                    .absolute((x - 0.5).max(0.0), 0.0)
                    .w(1.0)
                    .h_full()
                    .fill(ZONE_ORANGE),
            );
    }
    bars
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{PlanInterval, WorkoutStepKind};

    fn interval(seconds: f64, ftp: Option<f64>) -> PlanInterval {
        PlanInterval {
            duration_s: seconds,
            distance_m: None,
            kind: WorkoutStepKind::Steady,
            target: PlanTarget {
                ftp_percent: ftp,
                ..PlanTarget::default()
            },
            end_target: None,
            messages: Vec::new(),
        }
    }

    fn plan(intervals: Vec<PlanInterval>) -> WorkoutPlan {
        WorkoutPlan { intervals }
    }

    #[test]
    fn an_empty_plan_draws_nothing() {
        assert!(bar_specs(&plan(Vec::new()), 420.0).is_empty());
    }

    #[test]
    fn widths_follow_duration_and_sum_to_the_chart() {
        let specs = bar_specs(
            &plan(vec![
                interval(60.0, Some(60.0)),
                interval(180.0, Some(90.0)),
            ]),
            400.0,
        );
        assert_eq!(specs.len(), 2);
        assert!((specs[0].0 - 100.0).abs() < 0.01);
        assert!((specs[1].0 - 300.0).abs() < 0.01);
        assert!((specs[0].0 + specs[1].0 - 400.0).abs() < 0.01);
    }

    #[test]
    fn height_follows_intensity() {
        let easy = bar_height(&PlanTarget {
            ftp_percent: Some(50.0),
            ..PlanTarget::default()
        });
        let hard = bar_height(&PlanTarget {
            ftp_percent: Some(120.0),
            ..PlanTarget::default()
        });
        assert!(hard > easy);
        assert!(easy >= MIN_BAR_HEIGHT);
    }

    #[test]
    fn zones_follow_the_ftp_bands() {
        assert_eq!(zone_color(None), ZONE_GRAY);
        assert_eq!(zone_color(Some(40.0)), ZONE_GRAY);
        assert_eq!(zone_color(Some(70.0)), ZONE_BLUE);
        assert_eq!(zone_color(Some(100.0)), YELLOW);
        assert_eq!(zone_color(Some(115.0)), ZONE_ORANGE);
        assert_eq!(zone_color(Some(130.0)), ZONE_RED);
    }

    #[test]
    fn a_distance_interval_still_gets_a_slice() {
        let mut distance = interval(0.0, Some(70.0));
        distance.distance_m = Some(1_000.0);
        let specs = bar_specs(&plan(vec![interval(100.0, Some(70.0)), distance]), 200.0);
        assert_eq!(specs.len(), 2);
        assert!(specs[1].0 > 0.0);
    }
}
