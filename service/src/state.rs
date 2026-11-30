//! Pure adapters between the domain session and wire/FIT state.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use auuki_fit as fit;

use crate::restore::{restore, Restored};
use crate::rpc::{Metrics, RecordingState, WorkoutState};
use crate::session::{Effect, Session};
use crate::session::{WatchStatus, WorkoutStatus};

/// The power the rider actually produced. A power meter outranks the trainer, and
/// a trainer reading is the fallback only when no meter reported. The session's own
/// `power` stays the trainer reducer's value, because auto-pause and auto-start count
/// that stream; it is not the number the FIT record should carry.
pub(crate) fn resolved_power(metrics: Option<Metrics>, session: &Session) -> i32 {
    metrics
        .and_then(|metrics| metrics.power_watts)
        .unwrap_or(session.power)
        .clamp(0, i32::from(u16::MAX))
}

/// One second of ride data. Power is the resolved source (meter before trainer), so
/// a power-meter ride does not record 0 W. Cadence, heart rate, speed and distance
/// come from the merged metrics sample; `altitude_m` and `grade_pct` come from the
/// odometer and the active slope. A metric no sensor reported stays None, which
/// `Sample` treats as absent, not zero. `rr_interval_s` is the strap's last R-R
/// series in seconds, which becomes the record's hrv message.
pub(crate) fn sample(
    session: &Session,
    metrics: Option<Metrics>,
    rr_interval_s: &[f64],
    altitude_m: Option<f64>,
    grade_pct: Option<f64>,
) -> fit::Sample {
    let metrics = metrics.unwrap_or_default();
    fit::Sample {
        power: resolved_power(Some(metrics), session) as u16,
        cadence: metrics.cadence_rpm.and_then(|rpm| u8::try_from(rpm).ok()),
        heart_rate: metrics
            .heart_rate_bpm
            .and_then(|bpm| u8::try_from(bpm).ok()),
        // FIT record fields are metres per second and metres.
        speed: metrics.speed_kph.map(|kph| kph / 3.6),
        distance: metrics.distance_km.map(|km| km * 1000.0),
        altitude: altitude_m,
        grade: grade_pct,
        // Moxy and CORE readings pass through unchanged; a link that is not live
        // leaves the field None, which the writer turns into the invalid sentinel.
        smo2_percent: metrics.smo2_percent,
        total_hemoglobin_gdl: metrics.total_hemoglobin_gdl,
        core_temp_c: metrics.core_temp_c,
        skin_temp_c: metrics.skin_temp_c,
        hrv: rr_interval_s.iter().filter_map(|s| rr_millis(*s)).collect(),
    }
}

/// R-R seconds as the FIT hrv field's whole milliseconds.
///
/// A value outside the field is not an interval a heart produced, so it is left
/// out instead of clamped into a number that would look measured. 0xFFFF is the
/// profile's invalid sentinel and is never written as a real value.
fn rr_millis(seconds: f64) -> Option<u16> {
    let millis = (seconds * 1000.0).round();
    (millis.is_finite() && millis > 0.0 && millis < f64::from(u16::MAX)).then_some(millis as u16)
}

/// The recording effect a session effect means, given the watch status on
/// either side of the transition.
/// `StartTimer` starts the file when the watch was not paused and resumes it
/// when it was. `StopTimer` is shared by pause, auto-pause and stop, so the
/// status after the transition decides which one it is. The reducer stays
/// untouched: this is the whole adapter.
pub(crate) fn recording_effect(
    effect: &Effect,
    from: WatchStatus,
    to: WatchStatus,
    at: fit::Timestamp,
) -> Option<fit::Effect> {
    match effect {
        Effect::StartTimer => Some(match from {
            WatchStatus::Paused => fit::Effect::Resumed(at),
            WatchStatus::Started | WatchStatus::Stopped => fit::Effect::Started(at),
        }),
        Effect::StopTimer => Some(match to {
            WatchStatus::Stopped => fit::Effect::Stopped(at),
            WatchStatus::Started | WatchStatus::Paused => fit::Effect::Paused(at),
        }),
        Effect::SetControlMode(_)
        | Effect::SetControlTarget(_)
        | Effect::DispatchEvent(_)
        | Effect::Persist => None,
    }
}

pub(crate) fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn recording(status: WatchStatus) -> RecordingState {
    match status {
        WatchStatus::Stopped => RecordingState::Stopped,
        WatchStatus::Started => RecordingState::Started,
        WatchStatus::Paused => RecordingState::Paused,
    }
}

pub(crate) fn workout(status: WorkoutStatus) -> WorkoutState {
    match status {
        WorkoutStatus::WStopped => WorkoutState::Stopped,
        WorkoutStatus::WStarted => WorkoutState::Started,
        WorkoutStatus::WDone => WorkoutState::Done,
    }
}

/// Read a persisted ride, or return a fresh one. Every failure mode is safe: a corrupt or
/// unreadable file is logged and treated as no session, so the service always starts.
pub(crate) fn load_session(path: &Path) -> Restored {
    match std::fs::read(path) {
        Ok(bytes) => match restore(&bytes) {
            Ok(restored) => {
                eprintln!("restored session from {}", path.display());
                restored
            }
            Err(error) => {
                eprintln!("restore {}: {error}; starting fresh", path.display());
                Restored::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Restored::default(),
        Err(error) => {
            eprintln!("restore {}: {error}; starting fresh", path.display());
            Restored::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three intervals of the HRS golden frame in `hrs`, in seconds.
    fn rr_interval_s() -> [f64; 3] {
        [882.0 / 1024.0, 906.0 / 1024.0, 1173.0 / 1024.0]
    }

    #[test]
    fn rr_intervals_become_the_fit_hrv_milliseconds() {
        let sample = sample(&Session::new(), None, &rr_interval_s(), None, None);

        assert_eq!(sample.hrv, vec![861, 885, 1146]);
    }

    #[test]
    fn an_unusable_rr_interval_is_left_out_of_the_hrv_field() {
        let sample = sample(&Session::new(), None, &[f64::NAN, -0.5, 0.0], None, None);

        assert!(sample.hrv.is_empty());
    }

    #[test]
    fn a_power_meter_outranks_the_trainer_in_the_recorded_sample() {
        let metrics = Metrics {
            power_watts: Some(248),
            ..Metrics::default()
        };
        let sample = sample(&Session::new(), Some(metrics), &[], Some(12.0), Some(4.0));

        assert_eq!(sample.power, 248);
        assert_eq!(sample.altitude, Some(12.0));
        assert_eq!(sample.grade, Some(4.0));
    }

    #[test]
    fn the_trainer_reducer_power_is_the_fallback_when_no_metric_exists() {
        let mut session = Session::new();
        session.power = 210;
        let sample = sample(&session, None, &[], None, None);

        assert_eq!(sample.power, 210);
    }
}
