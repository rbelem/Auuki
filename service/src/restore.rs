//! Resume policy for a session left on disk by a process that died.
//!
//! A snapshot on disk means the previous process stopped mid-ride. `src/watch.js`
//! `restoreWorkout()` restores the workout and pauses recording: the clock and the trainer
//! link are gone, so the rider has to press play again. This module applies the same rule and
//! treats every snapshot it cannot trust as "no session", so startup always succeeds.
//!
//! The document is a versioned envelope around the session plus the derived ride state. The
//! second part is what lets a recording survive a crash: the open [fit::Recorder] (samples,
//! laps and timer events), the odometer, the rider's target and the elapsed clock. A restore
//! pauses the recorder at its last timestamp, so resume appends to the same file rather than
//! starting a second one. A bare `Session` document from an older build still restores.
//!
//! Restored values: the session, the rider's target, elapsed time, the odometer, laps, and
//! the open recorder. Deliberately reset: the live 3-second and lap rolling averages in
//! [RideStats](crate::stats::RideStats), because a gap of unknown length makes them false;
//! they rebuild from the next sample.

use std::fmt;

use serde::{Deserialize, Serialize};

use auuki_fit as fit;
use auuki_protocol::{ControlState, LapSummary};

use crate::ride::RidePath;
use crate::session::{invariants_hold, Session, WatchStatus, WorkoutStatus};

/// Bump when the persisted shape changes. A missing version means a bare
/// `Session` left by a build before this envelope.
pub const SNAPSHOT_VERSION: u32 = 2;

/// Why a snapshot was not resumed. The caller logs this and starts fresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// The bytes are not a snapshot JSON document.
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

/// The open recording and the clock it was stamped with. The recorder carries
/// every sample taken before the crash, so the next stop writes one complete file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordedRide {
    pub recorder: fit::Recorder,
    pub started_at: fit::Timestamp,
}

/// Everything a new process needs to continue the ride the old one was recording.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Restored {
    pub session: Session,
    #[serde(default)]
    pub ride: Option<RecordedRide>,
    #[serde(default)]
    pub elapsed_s: f64,
    #[serde(default)]
    pub control: ControlState,
    #[serde(default)]
    pub path: RidePath,
    #[serde(default)]
    pub laps: Vec<LapSummary>,
    #[serde(default)]
    pub interval_started_s: f64,
    #[serde(default)]
    pub lap_started_s: f64,
}

/// The on-disk document. The version is separate from the state so an old
/// document is still readable.
#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    #[serde(flatten)]
    state: Restored,
}

impl Restored {
    /// The state a new core starts from: the session, paused if it was running,
    /// and the recorder paused at its last timestamp.
    fn recovered(mut self) -> Result<Self, RestoreError> {
        if !invariants_hold(&self.session) {
            return Err(RestoreError::Illegal);
        }
        if self.session.watch_status == WatchStatus::Stopped
            && self.session.workout_status == WorkoutStatus::WStopped
        {
            return Ok(Self::default());
        }

        self.session.watch_status = WatchStatus::Paused;
        // A partially counted zero-power second is not a fact about the new process, and the
        // auto-resume latch must not turn the first power sample into an implicit play press.
        self.session.auto_pause_counter = 0;
        self.session.has_been_auto_paused = false;

        if let Some(ride) = self.ride.as_mut() {
            let at = ride
                .recorder
                .open()
                .map(fit::Recording::last_at)
                .unwrap_or(ride.started_at);
            // The crash is an implicit pause. The recorder gets a stop event at the last
            // sample so the resumed start is a distinct event and the paused gap does not
            // count as timer time. If it was already paused this is a no-op.
            ride.recorder.apply(fit::Effect::Paused(at));
            // Resume from the newest timestamp, not from the old process's tick counter:
            // a fresh timer counts from one again.
            ride.started_at = at;
            if ride.recorder.open().is_none() {
                self.ride = None;
            }
        }

        if !invariants_hold(&self.session) {
            return Err(RestoreError::Illegal);
        }
        Ok(self)
    }
}

/// Encode the current state for the next process.
pub fn encode(restored: &Restored) -> Result<Vec<u8>, RestoreError> {
    serde_json::to_vec_pretty(&Document {
        version: SNAPSHOT_VERSION,
        state: restored.clone(),
    })
    .map_err(|error| RestoreError::Malformed(error.to_string()))
}

/// Decode a persisted document and put it in the state a new process may start from.
///
/// - a recording that was running is paused, so a dead process never leaves the view claiming
///   a ride is live;
/// - an already-stopped session is discarded, because there is nothing to resume and its
///   counters belong to the finished ride;
/// - the auto-resume latch is cleared, because `src/watch.js` does not persist it: only the
///   rider restarts a restored recording;
/// - the interval index, workout state, target, elapsed clock, odometer, laps and open
///   recorder survive, so the ride continues where it stopped.
///
/// The pause is checked against the invariants again: a snapshot that only became legal while
/// running does not get to bypass them after a crash.
pub fn restore(bytes: &[u8]) -> Result<Restored, RestoreError> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| RestoreError::Malformed(error.to_string()))?;

    let restored = if value.get("version").is_some() && value.get("session").is_some() {
        serde_json::from_value::<Document>(value)
            .map(|document| document.state)
            .map_err(|error| RestoreError::Malformed(error.to_string()))?
    } else {
        // A bare Session document from a build before the envelope existed. Samples were
        // never written, so the recording cannot be rehydrated; resume starts fresh.
        let session: Session = serde_json::from_value(value)
            .map_err(|error| RestoreError::Malformed(error.to_string()))?;
        Restored {
            session,
            ..Restored::default()
        }
    };

    restored.recovered()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{transition, Event};

    fn at(secs: u32) -> fit::Timestamp {
        fit::Timestamp::from_wire(secs)
    }

    #[test]
    fn an_envelope_round_trips_the_open_recorder_and_target() {
        let mut session = transition(Session::new(), Event::UiWorkoutStart).0;
        session.watch_status = WatchStatus::Started;
        let mut recorder = fit::Recorder::new();
        recorder.apply(fit::Effect::Started(at(0)));
        recorder.tick(
            at(1),
            fit::Sample {
                power: 200,
                ..fit::Sample::default()
            },
        );

        let state = Restored {
            session,
            ride: Some(RecordedRide {
                recorder,
                started_at: at(0),
            }),
            elapsed_s: 1.0,
            control: ControlState {
                target: Some(auuki_protocol::Target::Erg { watts: 210 }),
                locked: false,
            },
            ..Restored::default()
        };

        let restored = restore(&encode(&state).expect("encode")).expect("restore");
        assert_eq!(restored.session.watch_status, WatchStatus::Paused);
        assert_eq!(restored.elapsed_s, 1.0);
        assert_eq!(
            restored.control.target,
            Some(auuki_protocol::Target::Erg { watts: 210 })
        );
        let ride = restored.ride.expect("the open recorder survives");
        assert_eq!(ride.started_at, at(1));
        let open = ride.recorder.open().expect("still open");
        assert_eq!(open.samples().len(), 1);
        assert_eq!(open.state(), fit::RecordingState::Paused);
    }
}
