//! Pure adapters between the domain session and wire/FIT state.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use auuki_fit as fit;

use crate::rpc::{RecordingState, WorkoutState};
use crate::session::{WatchStatus, WorkoutStatus};
use crate::restore::restore;
use crate::session::{Effect, Session};

/// One second of ride data. Only power reaches the service today; cadence,
/// heart rate and speed would first have to arrive on `CoreMsg`. They stay
/// None, which `Sample` treats as absent rather than zero.
pub(crate) fn sample(session: &Session) -> fit::Sample {
    fit::Sample {
        power: session.power.clamp(0, i32::from(u16::MAX)) as u16,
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

