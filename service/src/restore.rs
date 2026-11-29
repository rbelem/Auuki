//! Resume policy for a session left on disk by a process that died.
//!
//! A snapshot on disk means the previous process stopped mid-ride. `src/watch.js`
//! `restoreWorkout()` restores the workout and pauses recording: the clock and the trainer
//! link are gone, so the rider has to press play again. This module applies the same rule and
//! treats every snapshot it cannot trust as "no session", so startup always succeeds.

use std::fmt;

use crate::session::{invariants_hold, Session, WatchStatus, WorkoutStatus};

/// Why a snapshot was not resumed. The caller logs this and starts fresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// The bytes are not a `Session` JSON document.
    Malformed(String),
    /// The document decoded but breaks a session invariant.
    Illegal,
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RestoreError::Malformed(message) => write!(f, "malformed session snapshot: {message}"),
            RestoreError::Illegal => write!(f, "session snapshot breaks an invariant"),
        }
    }
}

impl std::error::Error for RestoreError {}

/// Decode a persisted session and put it in the state a new process may start from.
///
/// - a recording that was running is paused, so a dead process never leaves the view claiming
///   a ride is live;
/// - an already-stopped session is discarded, because there is nothing to resume and its
///   counters belong to the finished ride;
/// - the auto-resume latch is cleared, because `src/watch.js` does not persist it: only the
///   rider restarts a restored recording;
/// - the interval index, workout state and settings survive, so the workout continues where
///   it stopped.
///
/// The pause is checked against the invariants again: a snapshot that only became legal while
/// running does not get to bypass them after a crash.
pub fn restore(bytes: &[u8]) -> Result<Session, RestoreError> {
    let session: Session = serde_json::from_slice(bytes)
        .map_err(|error| RestoreError::Malformed(error.to_string()))?;
    if !invariants_hold(&session) {
        return Err(RestoreError::Illegal);
    }
    if session.watch_status == WatchStatus::Stopped
        && session.workout_status == WorkoutStatus::WStopped
    {
        return Ok(Session::new());
    }

    let mut restored = session;
    restored.watch_status = WatchStatus::Paused;
    // A partially counted zero-power second is not a fact about the new process, and the
    // auto-resume latch must not turn the first power sample into an implicit play press.
    restored.auto_pause_counter = 0;
    restored.has_been_auto_paused = false;
    if !invariants_hold(&restored) {
        return Err(RestoreError::Illegal);
    }
    Ok(restored)
}
