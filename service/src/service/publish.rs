//! Snapshot, persistence and broadcast helpers for the core.
//!
//! Split out of \`service.rs\` to stay under the 600-line guardrail. Each is an
//! \`impl Core\` method and only touches state the core already owns.

use std::sync::atomic::Ordering;

use crate::restore::{encode, RecordedRide, Restored};
use crate::rpc::{Seq, ServiceEvent, ServiceEventBody, SessionSnapshot, UiEvent};
use crate::state::{recording, workout};

use super::Core;

impl Core {
    pub(super) fn persist(&self) {
        let Some(path) = &self.state_path else {
            return;
        };
        let document = Restored {
            session: self.session.clone(),
            ride: self.ride.as_ref().map(|ride| RecordedRide {
                recorder: ride.recorder.clone(),
                started_at: ride.started_at,
            }),
            elapsed_s: self.elapsed_s,
            control: self.control,
            path: self.path,
            laps: self.laps.clone(),
            interval_started_s: self.interval_started_s,
            lap_started_s: self.lap_started_s,
        };
        let Ok(bytes) = encode(&document) else {
            return;
        };
        let temp = path.with_extension("tmp");
        if let Err(error) = std::fs::write(&temp, bytes).and_then(|_| std::fs::rename(&temp, path))
        {
            eprintln!("persist failed: {error}");
        }
    }

    pub(super) fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            device: self.device.clone(),
            recording: recording(self.session.watch_status),
            workout: workout(self.session.workout_status),
            control: self.control,
            elapsed_s: self.elapsed_s,
            metrics: self.metrics,
            activity: self.activity.clone(),
            settings: self.settings.clone(),
            laps: self.laps.clone(),
            course: self.course_state(),
        }
    }

    pub(super) fn is_attached(&self, id: u64) -> bool {
        self.subscribers
            .get(&id)
            .map(|sub| sub.attached.load(Ordering::Relaxed))
            .unwrap_or(false)
    }

    pub(super) fn set_attached(&self, id: u64, attached: bool) {
        if let Some(sub) = self.subscribers.get(&id) {
            sub.attached.store(attached, Ordering::Relaxed);
        }
    }

    pub(super) fn attached_count(&self) -> usize {
        self.subscribers
            .values()
            .filter(|sub| sub.attached.load(Ordering::Relaxed))
            .count()
    }

    /// Number one authoritative change and send it to every attached client. A
    /// snapshot is broadcast too, so every client's `seq` stays contiguous; a
    /// client that receives an extra snapshot is simply resynchronised.
    pub(super) fn publish(&mut self, body: ServiceEventBody) {
        self.seq = Seq(self.seq.0 + 1);
        let event = ServiceEvent {
            seq: self.seq,
            body,
        };
        self.broadcast(UiEvent::ServiceEvent(event));
    }

    pub(super) fn broadcast(&mut self, frame: UiEvent) {
        let dead: Vec<u64> = self
            .subscribers
            .iter()
            .filter(|(_, sub)| sub.attached.load(Ordering::Relaxed))
            .filter_map(|(id, sub)| sub.tx.send(frame.clone()).err().map(|_| *id))
            .collect();
        for id in dead {
            self.subscribers.remove(&id);
        }
    }
}
