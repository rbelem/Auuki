//! Pure adapters between the domain session and wire/FIT state.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use auuki_fit as fit;

use crate::restore::restore;
use crate::rpc::{Metrics, RecordingState, WorkoutState};
use crate::session::{Effect, Session};
use crate::session::{WatchStatus, WorkoutStatus};

/// One second of ride data. Power stays the trainer reducer's value, so the file
/// agrees with what auto-pause counted. Cadence, heart rate, speed and distance come
/// from the merged metrics sample, which carries them once a sensor reports them; a
/// metric no sensor reported stays None, which `Sample` treats as absent, not zero.
pub(crate) fn sample(session: &Session, metrics: Option<Metrics>) -> fit::Sample {
    let metrics = metrics.unwrap_or_default();
    fit::Sample {
        power: session.power.clamp(0, i32::from(u16::MAX)) as u16,
        cadence: metrics.cadence_rpm.and_then(|rpm| u8::try_from(rpm).ok()),
        heart_rate: metrics
            .heart_rate_bpm
            .and_then(|bpm| u8::try_from(bpm).ok()),
        // FIT record fields are metres per second and metres.
        speed: metrics.speed_kph.map(|kph| kph / 3.6),
        distance: metrics.distance_km.map(|km| km * 1000.0),
        ..fit::Sample::default()
    }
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
        Effect::SetControlMode(_) | Effect::DispatchEvent(_) | Effect::Persist => None,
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

/// Read a persisted session, or return a fresh one. Every failure mode is safe: a corrupt or
/// unreadable file is logged and treated as no session, so the service always starts.
pub(crate) fn load_session(path: &Path) -> Session {
    match std::fs::read(path) {
        Ok(bytes) => match restore(&bytes) {
            Ok(session) => {
                eprintln!("restored session from {}", path.display());
                session
            }
            Err(error) => {
                eprintln!("restore {}: {error}; starting fresh", path.display());
                Session::new()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Session::new(),
        Err(error) => {
            eprintln!("restore {}: {error}; starting fresh", path.display());
            Session::new()
        }
    }
}
