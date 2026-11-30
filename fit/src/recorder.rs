//! The service-facing recorder.
//!
//! The service owns the clock and the watch state machine; this type owns what
//! goes into the FIT file. One open [Recording] at a time, one [Activity] per
//! start..stop cycle.
//!
//! [Effect] is the recording-relevant subset of auuki_service::Effect with the
//! wall-clock stamp attached. The service maps its stream after resolving watch
//! status:
//!
//! * StartTimer + DispatchEvent(UiWatchStart) becomes Started when the watch
//!   had no workout, Paused when it did (src/watch.js start()).
//! * DispatchEvent(UiWatchPause) becomes Paused, UiWatchResume becomes Resumed,
//!   UiWatchStop becomes Stopped.

use serde::{Deserialize, Serialize};

use crate::recording::{Activity, Recording, Sample};
use crate::value::Timestamp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Started(Timestamp),
    Paused(Timestamp),
    Resumed(Timestamp),
    Lap(Timestamp),
    Stopped(Timestamp),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Recorder {
    open: Option<Recording>,
    finished: Vec<Activity>,
    threshold_power: Option<u16>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_threshold_power(watts: u16) -> Self {
        Self {
            threshold_power: Some(watts),
            ..Self::default()
        }
    }

    /// Apply one session effect. Returns the finished activity when the effect
    /// closes a recording.
    pub fn apply(&mut self, effect: Effect) -> Option<Activity> {
        match effect {
            Effect::Started(at) => {
                if self.open.is_none() {
                    self.open = Some(Recording::start(at));
                }
                None
            }
            Effect::Paused(at) => {
                self.map_open(|recording| recording.pause(at));
                None
            }
            Effect::Resumed(at) => {
                self.map_open(|recording| recording.resume(at));
                None
            }
            Effect::Lap(at) => {
                self.map_open(|recording| recording.lap(at));
                None
            }
            Effect::Stopped(at) => self.stop(at),
        }
    }

    /// One authoritative 1 Hz sample. Ignored while paused, stopped, or with no
    /// recording open.
    pub fn tick(&mut self, at: Timestamp, sample: Sample) {
        self.map_open(|recording| recording.record(at, sample));
    }

    /// Close the open recording and hand back the activity to persist.
    pub fn stop(&mut self, at: Timestamp) -> Option<Activity> {
        let mut recording = self.open.take()?;
        recording.stop(at);

        let mut activity = recording.finish();
        if let Some(watts) = self.threshold_power {
            activity = activity.with_threshold_power(watts);
        }
        debug_assert!(
            activity.invariants_hold(),
            "recording broke an invariant: {activity:?}"
        );

        self.finished.push(activity.clone());
        Some(activity)
    }

    pub fn open(&self) -> Option<&Recording> {
        self.open.as_ref()
    }

    pub fn activities(&self) -> &[Activity] {
        &self.finished
    }

    fn map_open(&mut self, update: impl FnOnce(&mut Recording)) {
        if let Some(recording) = self.open.as_mut() {
            update(recording);
        }
    }
}
