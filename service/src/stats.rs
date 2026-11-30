//! Recording-wide and lap statistics, accumulated once per started second.
//!
//! The service is the only writer. Every value is optional because a sensor that
//! never reported has no average to show: the view must render `--`, not a zero
//! that looks measured. The accumulators are pure and take the service's clock as
//! data, so a test drives a whole ride without sleeping.
//!
//! Three-second power is a three-sample window, matching what a rider expects on a
//! short effort. Lap aggregates reset when a lap closes; the recording-wide ones do
//! not.

use auuki_protocol::{LapSummary, Metrics};

/// One tick of the metrics the statistics consume.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatsSample {
    pub power_watts: Option<i32>,
    pub heart_rate_bpm: Option<u32>,
    pub cadence_rpm: Option<u32>,
}

/// The current statistics for one ride.
#[derive(Clone, Debug, Default)]
pub struct RideStats {
    window: [Option<i32>; 3],
    next: usize,
    power: Aggregate<i32>,
    lap_power: Aggregate<i32>,
    heart_rate: Aggregate<u32>,
    lap_heart_rate: Aggregate<u32>,
    cadence: Aggregate<u32>,
    lap_cadence: Aggregate<u32>,
}

impl RideStats {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one started second in. Paused and stopped seconds never reach here.
    pub fn record(&mut self, sample: StatsSample) {
        self.window[self.next] = sample.power_watts;
        self.next = (self.next + 1) % self.window.len();

        self.power.add(sample.power_watts);
        self.lap_power.add(sample.power_watts);
        self.heart_rate.add(sample.heart_rate_bpm);
        self.lap_heart_rate.add(sample.heart_rate_bpm);
        self.cadence.add(sample.cadence_rpm);
        self.lap_cadence.add(sample.cadence_rpm);
    }

    /// Close a lap: build its summary and reset only the lap accumulators.
    pub fn close_lap(&mut self, index: u16, elapsed_s: f64) -> LapSummary {
        let summary = LapSummary {
            index,
            elapsed_s,
            power_avg_watts: self.lap_power.mean().map(|mean| mean as i32),
            power_max_watts: self.lap_power.max(),
            heart_rate_avg_bpm: self.lap_heart_rate.mean().map(|mean| mean as u32),
            heart_rate_max_bpm: self.lap_heart_rate.max(),
            cadence_avg_rpm: self.lap_cadence.mean().map(|mean| mean as u32),
            cadence_max_rpm: self.lap_cadence.max(),
        };
        self.lap_power.reset();
        self.lap_heart_rate.reset();
        self.lap_cadence.reset();
        summary
    }

    /// Write the statistics onto a metrics sample. `elapsed_s` is the ride's moving
    /// time; energy uses it so the number matches the FIT session for the same ride.
    pub fn decorate(&self, metrics: &mut Metrics, elapsed_s: f64) {
        metrics.power_3s_watts = self.three_second_power();
        metrics.power_lap_avg_watts = self.lap_power.mean().map(|mean| mean as i32);
        metrics.power_avg_watts = self.power.mean().map(|mean| mean as i32);
        metrics.power_max_watts = self.power.max();
        metrics.heart_rate_lap_avg_bpm = self.lap_heart_rate.mean().map(|mean| mean as u32);
        metrics.heart_rate_avg_bpm = self.heart_rate.mean().map(|mean| mean as u32);
        metrics.heart_rate_max_bpm = self.heart_rate.max();
        metrics.cadence_lap_avg_rpm = self.lap_cadence.mean().map(|mean| mean as u32);
        metrics.cadence_avg_rpm = self.cadence.mean().map(|mean| mean as u32);
        metrics.cadence_max_rpm = self.cadence.max();
        metrics.energy_kcal = self.energy_kcal(elapsed_s);
    }

    /// Reset everything, including the recording-wide aggregates.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn three_second_power(&self) -> Option<i32> {
        let mut sum = 0i64;
        let mut count = 0i64;
        for power in self.window.iter().flatten() {
            sum += i64::from(*power);
            count += 1;
        }
        (count > 0).then(|| (sum / count) as i32)
    }

    /// The same formula the FIT writer uses for session calories: average power
    /// times moving seconds, floored.
    fn energy_kcal(&self, elapsed_s: f64) -> Option<f64> {
        let average = self.power.mean()? as f64;
        let seconds = elapsed_s.floor().max(0.0);
        Some((average * seconds * 0.001).floor())
    }
}

/// Sum, count and maximum over the samples that carry a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Aggregate<T> {
    sum: i64,
    count: u64,
    max: Option<T>,
}

impl<T> Default for Aggregate<T> {
    fn default() -> Self {
        Self {
            sum: 0,
            count: 0,
            max: None,
        }
    }
}

impl<T> Aggregate<T>
where
    T: Copy + Into<i64> + Ord,
{
    fn add(&mut self, value: Option<T>) {
        let Some(value) = value else {
            return;
        };
        self.sum += value.into();
        self.count += 1;
        self.max = Some(match self.max {
            Some(max) => max.max(value),
            None => value,
        });
    }

    fn mean(&self) -> Option<i64> {
        (self.count > 0).then(|| self.sum / self.count as i64)
    }

    fn max(&self) -> Option<T> {
        self.max
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(power: i32, heart_rate: Option<u32>, cadence: Option<u32>) -> StatsSample {
        StatsSample {
            power_watts: Some(power),
            heart_rate_bpm: heart_rate,
            cadence_rpm: cadence,
        }
    }

    #[test]
    fn three_second_power_follows_the_last_three_samples() {
        let mut stats = RideStats::new();
        stats.record(sample(100, None, None));
        stats.record(sample(200, None, None));
        stats.record(sample(300, None, None));
        let mut metrics = Metrics::default();
        stats.decorate(&mut metrics, 3.0);
        assert_eq!(metrics.power_3s_watts, Some(200));

        stats.record(sample(400, None, None));
        stats.decorate(&mut metrics, 4.0);
        assert_eq!(metrics.power_3s_watts, Some(300));
    }

    #[test]
    fn recording_and_lap_aggregates_are_separate() {
        let mut stats = RideStats::new();
        stats.record(sample(100, Some(100), Some(80)));
        stats.record(sample(200, Some(120), Some(90)));

        let lap = stats.close_lap(0, 2.0);
        assert_eq!(lap.index, 0);
        assert_eq!(lap.elapsed_s, 2.0);
        assert_eq!(lap.power_avg_watts, Some(150));
        assert_eq!(lap.power_max_watts, Some(200));
        assert_eq!(lap.heart_rate_avg_bpm, Some(110));
        assert_eq!(lap.heart_rate_max_bpm, Some(120));
        assert_eq!(lap.cadence_avg_rpm, Some(85));
        assert_eq!(lap.cadence_max_rpm, Some(90));

        stats.record(sample(600, Some(160), Some(100)));
        let mut metrics = Metrics::default();
        stats.decorate(&mut metrics, 3.0);
        assert_eq!(metrics.power_lap_avg_watts, Some(600));
        assert_eq!(metrics.power_avg_watts, Some(300));
        assert_eq!(metrics.power_max_watts, Some(600));
        assert_eq!(metrics.heart_rate_lap_avg_bpm, Some(160));
        assert_eq!(metrics.heart_rate_avg_bpm, Some(126));
        assert_eq!(metrics.heart_rate_max_bpm, Some(160));
        assert_eq!(metrics.cadence_lap_avg_rpm, Some(100));
        assert_eq!(metrics.cadence_avg_rpm, Some(90));
        assert_eq!(metrics.cadence_max_rpm, Some(100));
    }

    #[test]
    fn a_sensor_that_never_reported_has_no_average() {
        let mut stats = RideStats::new();
        stats.record(StatsSample {
            power_watts: Some(200),
            heart_rate_bpm: None,
            cadence_rpm: None,
        });

        let mut metrics = Metrics::default();
        stats.decorate(&mut metrics, 1.0);
        assert_eq!(metrics.power_avg_watts, Some(200));
        assert_eq!(metrics.heart_rate_avg_bpm, None);
        assert_eq!(metrics.heart_rate_max_bpm, None);
        assert_eq!(metrics.cadence_avg_rpm, None);
        assert_eq!(metrics.cadence_max_rpm, None);

        let lap = stats.close_lap(0, 1.0);
        assert_eq!(lap.heart_rate_avg_bpm, None);
        assert_eq!(lap.cadence_max_rpm, None);
    }

    #[test]
    fn energy_matches_the_fit_session_formula() {
        let mut stats = RideStats::new();
        for _ in 0..10 {
            stats.record(sample(200, None, None));
        }

        let mut metrics = Metrics::default();
        stats.decorate(&mut metrics, 10.0);
        // 200 W for 10 s is 2 kcal, the same floor the FIT writer applies.
        assert_eq!(metrics.energy_kcal, Some(2.0));
    }

    #[test]
    fn reset_clears_the_next_ride() {
        let mut stats = RideStats::new();
        stats.record(sample(200, None, None));
        stats.reset();

        let mut metrics = Metrics::default();
        stats.decorate(&mut metrics, 1.0);
        assert_eq!(metrics.power_avg_watts, None);
        assert_eq!(metrics.power_3s_watts, None);
        assert_eq!(metrics.energy_kcal, None);
    }
}
