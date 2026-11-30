//! The recording reducer: samples, timer events, and laps.
//!
//! One [Recording] spans one start..stop cycle and produces one [Activity].
//! [Recording::stop] fixes the ordering bug from commit ac0ec21: the stop event
//! is recorded first, then the final lap, and only then does the recording
//! close. Writing the activity before those two lost both on every save.
//!
//! [Recording::lap] fixes commit ea21917: the in-flight lap sample counter is
//! cleared only when a lap is actually pushed, so skipping a lap does not
//! duplicate or drop samples.

use crate::messages;
use crate::value::Timestamp;
use crate::FitWriter;

/// One second of ride data, as the device gave it. Absent sensor values are
/// None, not zero.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub power: u16,
    pub cadence: Option<u8>,
    pub heart_rate: Option<u8>,
    pub speed: Option<f64>,
    pub distance: Option<f64>,
    pub altitude: Option<f64>,
    pub grade: Option<f64>,
    /// Moxy muscle oxygen saturation, percent.
    pub smo2_percent: Option<f64>,
    /// Moxy total haemoglobin, g/dL.
    pub total_hemoglobin_gdl: Option<f64>,
    /// CORE body temperature, Celsius.
    pub core_temp_c: Option<f64>,
    /// CORE skin temperature, Celsius. Written as a developer field because the
    /// FIT profile has no standard record field for it.
    pub skin_temp_c: Option<f64>,
    /// R-R intervals in milliseconds. Written as the hrv message's time array.
    pub hrv: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordSample {
    pub at: Timestamp,
    pub sample: Sample,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Start,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerEvent {
    pub at: Timestamp,
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingState {
    Started,
    Paused,
    Stopped,
}

/// A closed lap. samples is the number of records that fell inside it, which is
/// what makes a skipped lap observable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lap {
    pub start: Timestamp,
    pub end: Timestamp,
    /// Seconds not covered by a stop..start event pair inside the lap.
    pub timer: u32,
    pub samples: u32,
}

impl Lap {
    pub fn elapsed(&self) -> u32 {
        self.start.secs_until(self.end)
    }
}

/// Seconds of the lap that a stop..start pair covers.
///
/// This is calcLapTotalTimerTime from src/fit/local-activity.js as a pure
/// function: stop events overlapping the lap, paired with the next event.
pub fn lap_timer(start: Timestamp, end: Timestamp, events: &[TimerEvent]) -> u32 {
    let elapsed = start.secs_until(end);
    let mut paused = 0;
    for (index, event) in events.iter().enumerate() {
        if event.kind != EventKind::Stop {
            continue;
        }
        let resumed = events.get(index + 1).map(|e| e.at).unwrap_or(end);
        let from = event.at.max(start);
        let to = resumed.min(end);
        paused += from.secs_until(to);
    }
    elapsed.saturating_sub(paused.min(elapsed))
}

#[derive(Clone, Debug)]
pub struct Recording {
    state: RecordingState,
    start: Timestamp,
    lap_start: Timestamp,
    lap_samples: u32,
    events: Vec<TimerEvent>,
    laps: Vec<Lap>,
    samples: Vec<RecordSample>,
}

impl Recording {
    pub fn start(at: Timestamp) -> Self {
        Self {
            state: RecordingState::Started,
            start: at,
            lap_start: at,
            lap_samples: 0,
            events: vec![TimerEvent {
                at,
                kind: EventKind::Start,
            }],
            laps: Vec::new(),
            samples: Vec::new(),
        }
    }

    pub fn state(&self) -> RecordingState {
        self.state
    }

    pub fn events(&self) -> &[TimerEvent] {
        &self.events
    }

    pub fn laps(&self) -> &[Lap] {
        &self.laps
    }

    pub fn samples(&self) -> &[RecordSample] {
        &self.samples
    }

    /// Record a timer event. A repeated type is ignored, matching
    /// models.session.event, so pausing then stopping leaves one stop.
    /// The recording state does not change here; pause/resume/stop do that.
    pub fn event(&mut self, kind: EventKind, at: Timestamp) {
        if self.events.last().map(|e| e.kind) == Some(kind) {
            return;
        }
        self.events.push(TimerEvent { at, kind });
    }

    pub fn pause(&mut self, at: Timestamp) {
        if self.state == RecordingState::Started {
            self.event(EventKind::Stop, at);
            self.state = RecordingState::Paused;
        }
    }

    pub fn resume(&mut self, at: Timestamp) {
        if self.state == RecordingState::Paused {
            self.event(EventKind::Start, at);
            self.state = RecordingState::Started;
        }
    }

    /// Append one 1 Hz sample. Ignored while paused or stopped.
    pub fn record(&mut self, at: Timestamp, sample: Sample) {
        if self.state != RecordingState::Started {
            return;
        }
        self.samples.push(RecordSample { at, sample });
        self.lap_samples += 1;
    }

    /// Close the current lap at at, if any time passed.
    ///
    /// The sample counter is cleared only inside the pushed branch (ea21917).
    /// lap_start always moves to at, as src/models/models.js does.
    pub fn lap(&mut self, at: Timestamp) {
        if self.state == RecordingState::Stopped {
            return;
        }
        if self.lap_start.secs_until(at) > 0 {
            self.laps.push(Lap {
                start: self.lap_start,
                end: at,
                timer: lap_timer(self.lap_start, at, &self.events),
                samples: self.lap_samples,
            });
            self.lap_samples = 0;
        }
        self.lap_start = at;
    }

    /// Event, then lap, then close (ac0ec21).
    pub fn stop(&mut self, at: Timestamp) {
        if self.state == RecordingState::Stopped {
            return;
        }
        self.event(EventKind::Stop, at);
        self.lap(at);
        self.state = RecordingState::Stopped;
    }

    pub fn finish(self) -> Activity {
        Activity {
            start: self.start,
            samples: self.samples,
            laps: self.laps,
            events: self.events,
            threshold_power: None,
        }
    }
}

/// Aggregates for the session message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub start: Timestamp,
    pub end: Timestamp,
    pub elapsed: u32,
    pub timer: u32,
    pub laps: u16,
    pub avg_power: u16,
    pub max_power: u16,
    pub avg_cadence: Option<u8>,
    pub max_cadence: Option<u8>,
    pub avg_heart_rate: Option<u8>,
    pub max_heart_rate: Option<u8>,
    pub avg_speed: Option<f64>,
    pub max_speed: Option<f64>,
    pub distance: Option<f64>,
    pub calories: u16,
    pub threshold_power: Option<u16>,
}

/// One finished activity, ready to encode.
#[derive(Clone, Debug)]
pub struct Activity {
    start: Timestamp,
    samples: Vec<RecordSample>,
    laps: Vec<Lap>,
    events: Vec<TimerEvent>,
    threshold_power: Option<u16>,
}

impl Activity {
    pub fn with_threshold_power(mut self, watts: u16) -> Self {
        self.threshold_power = Some(watts);
        self
    }

    pub fn samples(&self) -> &[RecordSample] {
        &self.samples
    }

    pub fn laps(&self) -> &[Lap] {
        &self.laps
    }

    pub fn events(&self) -> &[TimerEvent] {
        &self.events
    }

    pub fn start(&self) -> Timestamp {
        self.events
            .first()
            .map(|e| e.at)
            .or_else(|| self.samples.first().map(|s| s.at))
            .unwrap_or(self.start)
    }

    pub fn end(&self) -> Timestamp {
        self.laps
            .last()
            .map(|l| l.end)
            .or_else(|| self.samples.last().map(|s| s.at))
            .unwrap_or_else(|| self.start())
    }

    /// Wall-clock span. Whole seconds (155ad5a), not a float seconds value.
    pub fn total_elapsed(&self) -> u32 {
        self.start().secs_until(self.end())
    }

    /// Time the watch was running: start..stop event pairs, falling back to the
    /// first and last record when no events exist (calcTotalTimerTime).
    pub fn total_timer(&self) -> u32 {
        if self.events.is_empty() {
            return match (self.samples.first(), self.samples.last()) {
                (Some(first), Some(last)) => first.at.secs_until(last.at),
                _ => 0,
            };
        }

        let mut total = 0;
        let mut started: Option<Timestamp> = None;
        for event in &self.events {
            match event.kind {
                EventKind::Start => started = Some(event.at),
                EventKind::Stop => {
                    if let Some(from) = started.take() {
                        total += from.secs_until(event.at);
                    }
                }
            }
        }
        total
    }

    pub fn summary(&self) -> Summary {
        let count = self.samples.len() as u64;
        let power_sum: u64 = self.samples.iter().map(|s| u64::from(s.sample.power)).sum();

        let mut cadence = Counts::default();
        let mut heart_rate = Counts::default();
        let mut speed = Floats::default();
        for sample in &self.samples {
            cadence.add(sample.sample.cadence.map(u64::from));
            heart_rate.add(sample.sample.heart_rate.map(u64::from));
            speed.add(sample.sample.speed);
        }

        let avg_power = power_sum.checked_div(count).unwrap_or(0) as u16;
        let max_power = self
            .samples
            .iter()
            .map(|s| s.sample.power)
            .max()
            .unwrap_or(0);
        let timer = self.total_timer();
        let calories = (f64::from(avg_power) * f64::from(timer) * 0.001)
            .floor()
            .min(f64::from(u16::MAX)) as u16;

        Summary {
            start: self.start(),
            end: self.end(),
            elapsed: self.total_elapsed(),
            timer,
            laps: self.laps.len() as u16,
            avg_power,
            max_power,
            avg_cadence: cadence.mean(),
            max_cadence: cadence.max(),
            avg_heart_rate: heart_rate.mean(),
            max_heart_rate: heart_rate.max(),
            avg_speed: speed.mean(),
            max_speed: speed.max(),
            distance: self.samples.last().and_then(|s| s.sample.distance),
            calories,
            threshold_power: self.threshold_power,
        }
    }

    /// Encode the whole FIT file: header, file_id, file_creator, records, hrv,
    /// events, laps, session, activity, file CRC.
    pub fn encode(&self) -> Vec<u8> {
        let summary = self.summary();
        let mut writer = FitWriter::new();

        writer.push(&messages::file_id(summary.end));
        writer.push(&messages::file_creator());
        writer.push(&messages::developer_data_id());
        writer.push(&messages::field_description());
        for sample in &self.samples {
            writer.push(&messages::record(sample));
            if let Some(hrv) = messages::hrv(sample) {
                writer.push(&hrv);
            }
        }
        for event in &self.events {
            writer.push(&messages::event(*event));
        }
        for (index, lap) in self.laps.iter().enumerate() {
            writer.push(&messages::lap(lap, index as u16));
        }
        writer.push(&messages::session(&summary));
        writer.push(&messages::activity(&summary));

        writer.finish()
    }

    /// Every historically fixed bug, as one predicate. The recorder asserts it
    /// in debug builds and tests assert it on real activities.
    pub fn invariants_hold(&self) -> bool {
        // ac0ec21: events alternate, start first, so each stop has an opener.
        let events_alternate = self
            .events
            .first()
            .map(|e| e.kind == EventKind::Start)
            .unwrap_or(true)
            && self.events.windows(2).all(|w| w[0].kind != w[1].kind);
        // ea21917: a lap always covers time, and laps never overlap.
        let laps_do_not_overlap = self.laps.iter().all(|l| l.start < l.end)
            && self.laps.windows(2).all(|w| w[0].end <= w[1].start);
        // A lap starts where the recording did, or where the last lap ended.
        // Its end may pass the last event: pause then stop records one stop, and
        // the final lap still closes at the stop time (ac0ec21).
        let laps_start_where_the_recording_did = match (self.laps.first(), self.events.first()) {
            (Some(lap), Some(event)) => lap.start == event.at,
            (None, _) => true,
            (Some(_), None) => false,
        };
        // ea21917: a sample belongs to at most one lap. The sum is allowed to
        // fall short because a sample ticked in the same second as a stop has no
        // lap with time in it; src/models/models.js drops it the same way. The
        // skipped-lap regression is pinned in tests/behavior.rs, where a lap with
        // pending samples must not clear the counter without pushing.
        let no_sample_is_counted_twice =
            self.laps.iter().map(|l| l.samples).sum::<u32>() <= self.samples.len() as u32;
        // 155ad5a: a duration never exceeds the wall-clock span it came from.
        let timer_is_not_above_elapsed = self.total_timer() <= self.total_elapsed();

        events_alternate
            && laps_do_not_overlap
            && laps_start_where_the_recording_did
            && no_sample_is_counted_twice
            && timer_is_not_above_elapsed
    }
}

/// Mean and max over the samples that carry an integer value.
#[derive(Default)]
struct Counts {
    count: u64,
    sum: u64,
    max: u64,
}

impl Counts {
    fn add(&mut self, value: Option<u64>) {
        let Some(value) = value else { return };
        self.count += 1;
        self.sum += value;
        self.max = self.max.max(value);
    }

    fn mean(&self) -> Option<u8> {
        (self.count > 0).then(|| (self.sum / self.count) as u8)
    }

    fn max(&self) -> Option<u8> {
        (self.count > 0).then_some(self.max as u8)
    }
}

/// Mean and max over the samples that carry a float value.
#[derive(Default)]
struct Floats {
    count: u64,
    sum: f64,
    max: f64,
}

impl Floats {
    fn add(&mut self, value: Option<f64>) {
        let Some(value) = value else { return };
        self.count += 1;
        self.sum += value;
        self.max = self.max.max(value);
    }

    fn mean(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / self.count as f64)
    }

    fn max(&self) -> Option<f64> {
        (self.count > 0).then_some(self.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u32) -> Timestamp {
        Timestamp::from_wire(secs)
    }

    /// Pausing then stopping records one stop event, and the final lap still
    /// closes at the stop time with the paused span excluded from its timer.
    #[test]
    fn stop_after_a_pause_closes_the_lap_at_the_stop_time() {
        let mut recording = Recording::start(at(0));
        recording.record(
            at(1),
            Sample {
                power: 200,
                ..Sample::default()
            },
        );
        recording.pause(at(10));
        recording.stop(at(20));

        let activity = recording.finish();
        assert_eq!(activity.events().len(), 2); // start, then the deduplicated stop
        assert_eq!(activity.laps().len(), 1);
        assert_eq!(activity.laps()[0].end, at(20));
        assert_eq!(activity.laps()[0].timer, 10);
        assert!(activity.invariants_hold());
    }

    /// A ride with no strap and no cadence sensor has no average or maximum for
    /// either, and the FIT session writes the invalid sentinel, not zero.
    #[test]
    fn absent_sensor_averages_stay_absent_in_the_summary_and_file() {
        let mut recording = Recording::start(at(0));
        recording.record(
            at(1),
            Sample {
                power: 200,
                ..Sample::default()
            },
        );
        recording.stop(at(2));

        let activity = recording.finish();
        let summary = activity.summary();
        assert_eq!(summary.avg_heart_rate, None);
        assert_eq!(summary.max_heart_rate, None);
        assert_eq!(summary.avg_cadence, None);
        assert_eq!(summary.max_cadence, None);
        assert_eq!(summary.avg_power, 200);

        let file = crate::decode::decode(&activity.encode()).expect("the file decodes");
        let session = file
            .records
            .iter()
            .find(|record| record.global == crate::messages::GLOBAL_SESSION)
            .expect("session");
        for field in [16u8, 17, 18, 19] {
            assert_eq!(
                session.raw(field),
                Some(&[0xFF][..]),
                "field {field} must use the invalid sentinel"
            );
        }
    }

    /// A strap and a cadence sensor that did report keep their real averages.
    #[test]
    fn reported_sensor_averages_are_written() {
        let mut recording = Recording::start(at(0));
        recording.record(
            at(1),
            Sample {
                power: 200,
                cadence: Some(90),
                heart_rate: Some(150),
                ..Sample::default()
            },
        );
        recording.record(
            at(2),
            Sample {
                power: 220,
                cadence: Some(94),
                heart_rate: Some(154),
                ..Sample::default()
            },
        );
        recording.stop(at(3));

        let summary = recording.finish().summary();
        assert_eq!(summary.avg_heart_rate, Some(152));
        assert_eq!(summary.max_heart_rate, Some(154));
        assert_eq!(summary.avg_cadence, Some(92));
        assert_eq!(summary.max_cadence, Some(94));
    }

    /// The paused span is subtracted only where it overlaps the lap.
    #[test]
    fn lap_timer_subtracts_only_the_overlapping_pause() {
        let events = [
            TimerEvent {
                at: at(10),
                kind: EventKind::Start,
            },
            TimerEvent {
                at: at(20),
                kind: EventKind::Stop,
            },
            TimerEvent {
                at: at(30),
                kind: EventKind::Start,
            },
        ];
        assert_eq!(lap_timer(at(0), at(40), &events), 30);
        assert_eq!(lap_timer(at(15), at(35), &events), 10);
        assert_eq!(lap_timer(at(30), at(40), &events), 10);
    }
}
