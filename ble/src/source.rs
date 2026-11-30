//! The seam between a radio and the session.
//!
//! [`PowerSource::next_sample`] returns at most one sample per second, because that
//! is the rate the session's auto-pause and auto-start counters were built for: four
//! consecutive zero samples pause, and a burst of 4 Hz notifications must not count
//! as four seconds. [`PowerSampler`] is that 1 Hz gate, and it takes the clock as an
//! argument so it can be tested without sleeping.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::target::TrainerTarget;

/// What a device is for. Mirrors the PWA's `src/ble/enums.js` device types so
/// several links can be held at once and each metric comes from the right one.
///
/// A role comes from advertised services, never from the name: the Zwift Hub
/// advertises heart rate but is still a controllable trainer. See
/// [`crate::profile::infer_role`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DeviceRole {
    Controllable,
    SpeedCadence,
    PowerMeter,
    HeartRate,
    SmO2,
    CoreTemp,
    OpenBikeControl,
    RaceController,
    Generic,
}

impl DeviceRole {
    /// The role implied by the services a device advertises.
    pub fn from_services(profile: &crate::profile::ServiceProfile) -> Self {
        crate::profile::infer_role(profile)
    }
}

/// One device an adapter listed. `id` is the platform handle used to connect
/// again (a BlueZ address, an Android MAC, a CoreBluetooth UUID); callers treat it
/// as opaque and only hand it back to the adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub role: DeviceRole,
}

/// Exactly what the service needs from a device: power, and the optional
/// companion metrics that share a frame.
///
/// `heart_rate_bpm` is how a heart rate strap reaches the service: its own link
/// carries no power, so `watts` stays zero and only this field is set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PowerSample {
    pub watts: i16,
    pub cadence_rpm: Option<f64>,
    pub speed_kph: Option<f64>,
    pub heart_rate_bpm: Option<u16>,
    /// R-R intervals that arrived with the beats, in seconds.
    pub rr_interval_s: RrIntervals,
}

/// The R-R intervals one heart-rate notification carried, in seconds.
///
/// Fixed capacity is what keeps [`PowerSample`] `Copy`: the 1 Hz sampler and the
/// trainer path hold samples by value. Five is what a FIT hrv record can hold for
/// one second, so a frame with more beats than that drops the extras it could not
/// record anyway instead of growing the sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RrIntervals {
    seconds: [f64; Self::CAPACITY],
    len: u8,
}

impl RrIntervals {
    pub const CAPACITY: usize = 5;

    pub fn from_seconds(seconds: impl IntoIterator<Item = f64>) -> Self {
        let mut intervals = Self::default();
        for seconds in seconds.into_iter().take(Self::CAPACITY) {
            intervals.seconds[usize::from(intervals.len)] = seconds;
            intervals.len += 1;
        }
        intervals
    }

    pub fn as_slice(&self) -> &[f64] {
        &self.seconds[..usize::from(self.len)]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl From<crate::hrs::HeartRateMeasurement> for PowerSample {
    /// A strap carries beats only. Power stays zero so the session's auto-pause path
    /// is unaffected; the service reads [`PowerSample::heart_rate_bpm`] and
    /// [`PowerSample::rr_interval_s`].
    fn from(measurement: crate::hrs::HeartRateMeasurement) -> Self {
        Self {
            heart_rate_bpm: Some(measurement.heart_rate),
            rr_interval_s: RrIntervals::from_seconds(measurement.rr_interval_s),
            ..Self::default()
        }
    }
}

/// Failures at the radio boundary. Protocol errors are values, not panics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    /// The link ended, or the notification stream closed.
    LinkClosed,
    /// No peripheral matched the scan.
    DeviceNotFound,
    /// The target has no encoding for the selected control service.
    UnsupportedTarget,
    /// A frame did not decode.
    Protocol(crate::DecodeError),
    /// A platform or adapter failure, as reported by the BLE stack.
    Transport(String),
}

impl From<crate::DecodeError> for SourceError {
    fn from(error: crate::DecodeError) -> Self {
        SourceError::Protocol(error)
    }
}

impl From<crate::EncodeError> for SourceError {
    fn from(_: crate::EncodeError) -> Self {
        SourceError::UnsupportedTarget
    }
}

impl core::fmt::Display for SourceError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            SourceError::LinkClosed => write!(f, "link closed"),
            SourceError::DeviceNotFound => write!(f, "no matching device"),
            SourceError::UnsupportedTarget => write!(f, "target not supported by this trainer"),
            SourceError::Protocol(error) => write!(f, "protocol error: {error}"),
            SourceError::Transport(message) => write!(f, "transport error: {message}"),
        }
    }
}

impl std::error::Error for SourceError {}

/// Read side. Blocking on purpose: the service is a thread-per-role design, and a
/// blocking call keeps async runtimes out of the session's way. Implementations
/// may use a runtime internally.
pub trait PowerSource {
    /// The next 1-second sample, or `Ok(None)` when the stream has ended.
    fn next_sample(&mut self) -> Result<Option<PowerSample>, SourceError>;
}

/// Forward every sample to `sink` until the source ends.
///
/// This is the whole transport-to-service bridge: the caller's sink is
/// `|sample| { let _ = inbox.send(CoreMsg::PowerSample(sample.watts.into())); }`.
/// Kept here so the looping, error handling and stop condition have one test.
pub fn pump_samples(
    source: &mut impl PowerSource,
    mut sink: impl FnMut(PowerSample),
) -> Result<(), SourceError> {
    while let Some(sample) = source.next_sample()? {
        sink(sample);
    }
    Ok(())
}

/// Write side. A power meter implements [`PowerSource`] only.
pub trait TrainerControl {
    fn set_target(&mut self, target: TrainerTarget) -> Result<(), SourceError>;
    /// Leave the trainer in a neutral state before the link drops. FTMS only.
    fn reset(&mut self) -> Result<(), SourceError>;
}

/// Turns arbitrary-rate notifications into one sample per second.
#[derive(Debug, Default)]
pub struct PowerSampler {
    latest: Option<PowerSample>,
    last_emit: Option<Instant>,
}

impl PowerSampler {
    pub fn observe(&mut self, sample: PowerSample) {
        self.latest = Some(sample);
    }

    /// The latest sample if a second has passed since the last emission.
    ///
    /// Repeats the last reading when new notifications are sparse, which is what
    /// `power1s` in `src/watch.js` does: the counter sees one value per second,
    /// not one per notification.
    pub fn emit(&mut self, now: Instant) -> Option<PowerSample> {
        let sample = self.latest?;
        if let Some(last) = self.last_emit {
            if now.saturating_duration_since(last) < Duration::from_secs(1) {
                return None;
            }
        }
        self.last_emit = Some(now);
        Some(sample)
    }
}

/// A scripted power source. Never pretends to be a radio: the constructor is
/// named after the script, and every sample comes from the vector it was built
/// with.
#[derive(Debug, Default)]
pub struct SimulatedPowerSource {
    samples: VecDeque<PowerSample>,
    targets: Vec<TrainerTarget>,
}

impl SimulatedPowerSource {
    pub fn from_watts(watts: impl IntoIterator<Item = i16>) -> Self {
        Self {
            samples: watts
                .into_iter()
                .map(|watts| PowerSample {
                    watts,
                    ..PowerSample::default()
                })
                .collect(),
            targets: Vec::new(),
        }
    }

    pub fn from_samples(samples: impl IntoIterator<Item = PowerSample>) -> Self {
        Self {
            samples: samples.into_iter().collect(),
            targets: Vec::new(),
        }
    }

    /// Targets the script accepted, in order. Lets a test assert what was written.
    pub fn targets(&self) -> &[TrainerTarget] {
        &self.targets
    }
}

impl PowerSource for SimulatedPowerSource {
    fn next_sample(&mut self) -> Result<Option<PowerSample>, SourceError> {
        Ok(self.samples.pop_front())
    }
}

impl TrainerControl for SimulatedPowerSource {
    fn set_target(&mut self, target: TrainerTarget) -> Result<(), SourceError> {
        self.targets.push(target);
        Ok(())
    }

    fn reset(&mut self) -> Result<(), SourceError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scripted_source_hands_back_its_samples_in_order() {
        let mut source = SimulatedPowerSource::from_watts([0, 0, 45]);
        assert_eq!(sample_watts(&mut source), Some(0));
        assert_eq!(sample_watts(&mut source), Some(0));
        assert_eq!(sample_watts(&mut source), Some(45));
        assert_eq!(sample_watts(&mut source), None);
    }

    #[test]
    fn pumping_a_script_forwards_every_sample_and_stops() {
        let mut source = SimulatedPowerSource::from_watts([0, 0, 0, 0, 45]);
        let mut forwarded = Vec::new();
        pump_samples(&mut source, |sample| forwarded.push(sample.watts))
            .expect("the script ends cleanly");
        assert_eq!(forwarded, vec![0, 0, 0, 0, 45]);
    }

    #[test]
    fn the_sampler_emits_at_most_once_per_second() {
        let t0 = Instant::now();
        let mut sampler = PowerSampler::default();
        assert_eq!(sampler.emit(t0), None, "nothing observed yet");

        sampler.observe(PowerSample {
            watts: 120,
            cadence_rpm: Some(85.0),
            speed_kph: Some(24.0),
            heart_rate_bpm: None,
            rr_interval_s: Default::default(),
        });
        assert_eq!(sampler.emit(t0).map(|s| s.watts), Some(120));
        sampler.observe(PowerSample {
            watts: 130,
            ..PowerSample::default()
        });
        assert_eq!(sampler.emit(t0 + Duration::from_millis(999)), None);
        assert_eq!(
            sampler.emit(t0 + Duration::from_secs(1)).map(|s| s.watts),
            Some(130)
        );
    }

    #[test]
    fn a_heart_rate_measurement_becomes_a_sample_carrying_only_beats() {
        let measurement = crate::hrs::decode(&[0x00, 81]).expect("the golden frame decodes");
        let sample = PowerSample::from(measurement);

        assert_eq!(sample.heart_rate_bpm, Some(81));
        assert_eq!(sample.watts, 0, "a strap carries no power");
        assert_eq!(sample.cadence_rpm, None);
        assert_eq!(sample.speed_kph, None);
        assert!(
            sample.rr_interval_s.is_empty(),
            "the frame carried no intervals"
        );
    }

    #[test]
    fn a_heart_rate_measurement_keeps_the_rr_intervals_it_decoded() {
        // The three-interval golden frame from `hrs`: 882, 906 and 1173 ticks.
        let measurement = crate::hrs::decode(&[0b00010000, 103, 114, 3, 138, 3, 149, 4])
            .expect("the golden frame decodes");
        let sample = PowerSample::from(measurement);

        assert_eq!(sample.heart_rate_bpm, Some(103));
        assert_eq!(
            sample.rr_interval_s.as_slice(),
            &[882.0 / 1024.0, 906.0 / 1024.0, 1173.0 / 1024.0],
            "the RR series must survive the heart-rate boundary"
        );
    }

    #[test]
    fn an_rr_series_larger_than_a_fit_record_holds_is_truncated() {
        let intervals = RrIntervals::from_seconds([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);

        assert_eq!(intervals.as_slice(), &[1.0, 2.0, 3.0, 4.0, 5.0]);
    }

    fn sample_watts(source: &mut impl PowerSource) -> Option<i16> {
        source
            .next_sample()
            .expect("script never fails")
            .map(|s| s.watts)
    }
}
