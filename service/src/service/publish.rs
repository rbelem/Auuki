//! Snapshot, persistence and broadcast helpers for the core.
//!
//! Split out of \`service.rs\` to stay under the 600-line guardrail. Each is an
//! \`impl Core\` method and only touches state the core already owns.

use std::sync::atomic::Ordering;

use crate::restore::{encode, RecordedRide, Restored};
use crate::rpc::{
    Seq, ServiceEvent, ServiceEventBody, SessionSnapshot, SettingsPatch, SyncSnapshot, UiEvent,
};
use crate::settings as settings_doc;
use crate::state::{recording, workout};

use super::Core;

/// Events a resync missed when the client's last sequence trails the head. A
/// client that reports a future sequence missed nothing this service sent, so
/// the count is zero.
pub(super) fn missed_events(after: Seq, head: Seq) -> u64 {
    head.0.saturating_sub(after.0)
}

impl Core {
    /// Subscribe a client and answer with the current snapshot. A new client takes
    /// over from any other attached client, which receives `Detached`.
    pub(super) fn attach(&mut self, id: u64) {
        self.take_over(id);
        self.set_attached(id, true);
        let snapshot = self.snapshot();
        self.publish(ServiceEventBody::Snapshot(snapshot));
        // The session snapshot has no sync field, so a fresh client also needs the
        // current cloud state. Send it only when there is something to say.
        if self.sync_state != SyncSnapshot::default() {
            let sync = self.sync_state.clone();
            self.publish(ServiceEventBody::Sync(sync));
        }
        // The snapshot already carries the library; the explicit event keeps the
        // "published on attach" contract. An empty library needs no second frame.
        let workouts = self.workouts.wire();
        if !workouts.workouts.is_empty() {
            self.publish(ServiceEventBody::Workouts(workouts));
        }
    }

    /// Catch up after a gap. `after` is the client's last sequence; the service
    /// reports how many events that missed and answers with a fresh snapshot at
    /// the head of the stream either way.
    pub(super) fn resync(&mut self, id: u64, after: Seq) {
        let missed = missed_events(after, self.seq);
        if missed > 0 {
            eprintln!(
                "client {id}: resync after {} missed {missed} events",
                after.0
            );
        }
        self.attach(id);
    }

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
            workouts: self.workouts.wire(),
            timeline: self.timeline_wire(),
            series: self.series.points().to_vec(),
            history: self.history.history(),
            planned: self.planned.clone(),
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

    /// A newly attached client takes the subscription from every other attached
    /// client, as the protocol's `Detached` documents. The old client keeps its
    /// socket and may resync, which would take over in turn.
    pub(super) fn take_over(&mut self, id: u64) {
        let others: Vec<u64> = self
            .subscribers
            .iter()
            .filter(|(other, sub)| **other != id && sub.attached.load(Ordering::Relaxed))
            .map(|(other, _)| *other)
            .collect();
        for other in others {
            if let Some(sub) = self.subscribers.get(&other) {
                let _ = sub.tx.send(UiEvent::Detached);
                sub.attached.store(false, Ordering::Relaxed);
            }
        }
    }

    /// The service is shutting down. Every live subscription ends before the
    /// process drops the sockets.
    pub(super) fn shutdown(&mut self) {
        let attached: Vec<u64> = self
            .subscribers
            .iter()
            .filter(|(_, sub)| sub.attached.load(Ordering::Relaxed))
            .map(|(id, _)| *id)
            .collect();
        for id in attached {
            if let Some(sub) = self.subscribers.get(&id) {
                let _ = sub.tx.send(UiEvent::Detached);
                sub.attached.store(false, Ordering::Relaxed);
            }
        }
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
    /// Merge a patch over the current document, validate the result, then replace it. An
    /// invalid patch is logged and dropped whole, so the previous document stays in force.
    /// The reducer's two switches follow the document, and the physics model follows its mass.
    pub(super) fn update_settings(&mut self, patch: SettingsPatch) {
        let next = patch.apply(&self.settings);
        if let Err(error) = next.validate() {
            eprintln!("settings patch rejected: {error}");
            return;
        }
        if next == self.settings {
            return;
        }
        self.settings = next;
        settings_doc::apply_to_session(&mut self.session, &self.settings);
        self.physics = settings_doc::physics_model(&self.settings);
        self.persist_settings();
        // The reducer's flags changed, so the persisted session must agree with them.
        self.persist();
        self.publish(ServiceEventBody::Settings(self.settings.clone()));
    }

    pub(super) fn persist_settings(&self) {
        let Some(path) = &self.settings_path else {
            return;
        };
        if let Err(error) = settings_doc::persist(path, &self.settings) {
            eprintln!("persist settings failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resync_after_a_real_gap_reports_the_missed_count() {
        assert_eq!(missed_events(Seq(4), Seq(9)), 5);
        assert_eq!(missed_events(Seq(9), Seq(9)), 0);
        assert_eq!(
            missed_events(Seq(12), Seq(9)),
            0,
            "a future sequence is not a gap in this stream"
        );
    }
}
