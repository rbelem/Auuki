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

    /// Whether this crate has a decoder for the role's input. A controller has
    /// a codec that produces control messages; a role without one can be
    /// discovered and labelled but not linked.
    pub fn has_measurement_codec(self) -> bool {
        match self {
            Self::HeartRate
            | Self::SpeedCadence
            | Self::PowerMeter
            | Self::SmO2
            | Self::CoreTemp
            | Self::OpenBikeControl
            | Self::RaceController => true,
            Self::Controllable | Self::Generic => false,
        }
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

/// Exactly what the trainer channel needs: power, and the optional companion
/// metrics that share an FTMS frame.
///
/// A role link no longer flattens into this type: a heart-rate strap emits
/// [`SensorReading::HeartRate`]. `heart_rate_bpm` stays for a trainer that
/// carries beats in its own frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PowerSample {
    pub watts: i16,
    pub cadence_rpm: Option<f64>,
    pub speed_kph: Option<f64>,
    pub heart_rate_bpm: Option<u16>,
}

/// One 1 Hz report from one role link, tagged with the role that produced it.
///
/// A variant exists only for a measurement role this crate has a codec for, so a
/// recognised role that cannot be decoded has no way to produce a reading. A
/// controller role (OpenBikeControl, Race Controller) has a codec but produces
/// [`LinkEvent::Control`] instead, because its input is a command, not a number.
/// The trainer channel keeps its own [`PowerSample`]; [`SensorReading::Trainer`]
/// is how its companion metrics join the merge without pretending to be a role link.
#[derive(Clone, Debug, PartialEq)]
pub enum SensorReading {
    /// The trainer channel. FTMS frames may carry power plus companion metrics.
    Trainer {
        power_watts: Option<i32>,
        cadence_rpm: Option<u32>,
        speed_kph: Option<f64>,
        heart_rate_bpm: Option<u32>,
    },
    /// A heart-rate role link. RR intervals are an owned series, not a scalar.
    HeartRate { bpm: u32, rr_interval_s: Vec<f64> },
    /// A cycling speed and cadence role link. Either metric may be absent: a
    /// cadence-only sensor reports no speed, and a wheel-only sensor reports no
    /// cadence. A frame with neither is not emitted at all.
    SpeedCadence {
        cadence_rpm: Option<u32>,
        speed_kph: Option<f64>,
    },
    /// A standalone power meter role link. CPS crank and wheel revolutions are
    /// derived into cadence and speed at the boundary; either may be absent when
    /// the meter does not report that counter.
    Power {
        watts: i32,
        cadence_rpm: Option<u32>,
        speed_kph: Option<f64>,
    },
    /// A Moxy muscle-oxygen role link. SmO2 is a percentage; total haemoglobin is
    /// the companion value the PWA graphs next to it. The previous sample is
    /// decoded by the codec but deliberately not carried here: no view graphs it.
    SmO2 {
        sensor_count: u16,
        current_percent: f64,
        total_hemoglobin_gdl: f64,
    },
    /// A CORE body-temperature role link, in Celsius. Skin temperature is absent
    /// when the frame does not carry it. Heart rate is the frame's own beats: a
    /// lower-priority heart-rate source than a strap or the trainer.
    CoreTemp {
        core_c: f64,
        skin_c: Option<f64>,
        heart_rate_bpm: Option<u32>,
    },
}

/// What a role link produced. Most roles produce a reading; a controller produces
/// button input, which becomes a session command only once the service knows the
/// current mode and watch status.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    Reading(SensorReading),
    Control(ControlMessage),
}

/// Button input from a controller role link.
#[derive(Clone, Debug, PartialEq)]
pub enum ControlMessage {
    /// OpenBikeControl button reports in frame order.
    Buttons(Vec<crate::ButtonMessage>),
    /// One Race Controller measurement.
    RaceController(crate::RaceControllerMessage),
}

impl SensorReading {
    /// The role this reading came from. Trainer readings carry the controllable role.
    pub fn role(&self) -> DeviceRole {
        match self {
            Self::Trainer { .. } => DeviceRole::Controllable,
            Self::HeartRate { .. } => DeviceRole::HeartRate,
            Self::SpeedCadence { .. } => DeviceRole::SpeedCadence,
            Self::Power { .. } => DeviceRole::PowerMeter,
            Self::SmO2 { .. } => DeviceRole::SmO2,
            Self::CoreTemp { .. } => DeviceRole::CoreTemp,
        }
    }
}

impl From<crate::moxy::Smo2Measurement> for SensorReading {
    fn from(measurement: crate::moxy::Smo2Measurement) -> Self {
        Self::SmO2 {
            sensor_count: measurement.sensor_count,
            current_percent: measurement.current_percent,
            total_hemoglobin_gdl: measurement.total_hemoglobin_gdl,
        }
    }
}

impl From<crate::core_temp::CoreTempMeasurement> for SensorReading {
    fn from(measurement: crate::core_temp::CoreTempMeasurement) -> Self {
        Self::CoreTemp {
            core_c: measurement.core_c,
            skin_c: measurement.skin_c,
            heart_rate_bpm: measurement.heart_rate_bpm.map(u32::from),
        }
    }
}

impl From<crate::hrs::HeartRateMeasurement> for SensorReading {
    fn from(measurement: crate::hrs::HeartRateMeasurement) -> Self {
        Self::HeartRate {
            bpm: u32::from(measurement.heart_rate),
            rr_interval_s: measurement.rr_interval_s,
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

/// Why a connection attempt ended without a link, or which service a device
/// lacked. Reported by the radio; the service's link machine decides the status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    Timeout,
    Refused,
    AdapterUnavailable,
    /// The device offered none of the services this crate can drive.
    NoSupportedService,
}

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
    fn a_heart_rate_measurement_becomes_a_tagged_reading() {
        let measurement = crate::hrs::decode(&[0x00, 81]).expect("the golden frame decodes");
        let reading = SensorReading::from(measurement);

        assert_eq!(
            reading,
            SensorReading::HeartRate {
                bpm: 81,
                rr_interval_s: Vec::new(),
            }
        );
        assert_eq!(reading.role(), DeviceRole::HeartRate);
    }

    #[test]
    fn rr_intervals_survive_the_heart_rate_seam() {
        // flags 0b00010000, heart rate 67, one RR interval of 882 ticks.
        let measurement = crate::hrs::decode(&[0b00010000, 67, 114, 3]).expect("frame decodes");
        let reading = SensorReading::from(measurement);

        assert_eq!(
            reading,
            SensorReading::HeartRate {
                bpm: 67,
                rr_interval_s: vec![882.0 / 1024.0],
            }
        );
    }

    fn sample_watts(source: &mut impl PowerSource) -> Option<i16> {
        source
            .next_sample()
            .expect("script never fails")
            .map(|s| s.watts)
    }
}
