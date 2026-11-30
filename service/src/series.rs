//! The bounded live graph series owned by the service.
//!
//! The Home graph needs history, not only the latest sample, so a client that attaches or
//! resynchronises can draw immediately. The service keeps one point per started second and
//! trims the oldest point past LIVE_SERIES_LEN, so a long ride cannot grow the snapshot
//! without limit. Pure and clock-free: the core hands in a decorated sample on each tick.

use auuki_protocol::SeriesPoint;

/// The service's ring of graph points, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveSeries {
    points: Vec<SeriesPoint>,
}

impl LiveSeries {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop every point, as a fresh recording does.
    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// Append one sample. A repeated second replaces its point instead of adding a second
    /// one, so a sensor update and the tick cannot draw two points at the same x. A sample
    /// whose clock went backwards belongs to a new ride and restarts the series.
    pub fn push(&mut self, point: SeriesPoint) {
        SeriesPoint::record(&mut self.points, point);
    }

    /// The points in draw order, oldest first.
    pub fn points(&self) -> &[SeriesPoint] {
        &self.points
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use auuki_protocol::LIVE_SERIES_LEN;

    fn point(second: f64, watts: i32) -> SeriesPoint {
        SeriesPoint {
            elapsed_s: second,
            power_watts: Some(watts),
            ..SeriesPoint::default()
        }
    }

    #[test]
    fn the_series_keeps_only_the_newest_window() {
        let mut series = LiveSeries::new();
        for second in 1..=u32::try_from(LIVE_SERIES_LEN).unwrap() + 5 {
            series.push(point(f64::from(second), second as i32));
        }

        assert_eq!(series.len(), LIVE_SERIES_LEN, "the series is bounded");
        assert_eq!(
            series.points().first().map(|p| p.elapsed_s),
            Some(6.0),
            "the oldest points are dropped first"
        );
        assert_eq!(
            series.points().last().map(|p| p.elapsed_s),
            Some(f64::from(LIVE_SERIES_LEN as u32 + 5))
        );
    }

    #[test]
    fn a_repeated_second_updates_its_point_instead_of_growing() {
        let mut series = LiveSeries::new();
        series.push(point(1.0, 180));
        series.push(point(1.0, 220));

        assert_eq!(series.len(), 1);
        assert_eq!(series.points()[0].power_watts, Some(220));
    }

    #[test]
    fn a_backwards_clock_starts_a_new_ride() {
        let mut series = LiveSeries::new();
        series.push(point(10.0, 180));
        series.push(point(1.0, 200));

        assert_eq!(series.len(), 1);
        assert_eq!(series.points()[0].elapsed_s, 1.0);
    }

    #[test]
    fn clear_drops_every_point() {
        let mut series = LiveSeries::new();
        series.push(point(1.0, 180));
        series.clear();

        assert!(series.is_empty());
    }
}
