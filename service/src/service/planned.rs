//! The core's planned-workout slice: the last calendar, its refresh request and the
//! selection that loads a planned plan into the library as the active workout.
//!
//! The worker owns the network. This module only stores what it reported and translates a
//! rider's selection into a library entry.

use crate::rpc::{PlannedWorkouts, ServiceEventBody};
use crate::sync::runtime::Request as SyncRequest;

use super::Core;

impl Core {
    /// Store and publish the calendar only when it changed. The worker reports after a
    /// failed fetch too, so a no-op must not advance the sequence.
    pub(super) fn set_planned(&mut self, planned: PlannedWorkouts) {
        if planned != self.planned {
            self.planned = planned.clone();
            self.publish(ServiceEventBody::Planned(planned));
        }
    }

    /// Ask the worker for the calendar again. The loading flag is published before the
    /// request so the PLANNED section can say what it is doing.
    pub(super) fn begin_planned_refresh(&mut self) {
        if self.sync.is_none() {
            self.planned.loading = false;
            self.planned.error = Some("Cloud sync is not configured.".to_owned());
            let planned = self.planned.clone();
            self.publish(ServiceEventBody::Planned(planned));
            return;
        }
        self.planned.loading = true;
        self.planned.error = None;
        let planned = self.planned.clone();
        self.publish(ServiceEventBody::Planned(planned));
        self.request_sync(SyncRequest::RefreshPlanned);
    }

    /// Select one calendar event and make its structured plan the active library workout.
    /// An event without steps is reported instead of pretending there is a plan.
    pub(super) fn select_planned(&mut self, id: &str) {
        let Some(workout) = self
            .planned
            .workouts
            .iter()
            .find(|workout| workout.id == id)
            .cloned()
        else {
            self.report_error(format!("unknown planned workout: {id}"));
            return;
        };
        if workout.plan.intervals.is_empty() {
            self.report_error("this planned workout has no structured steps".to_owned());
            return;
        }
        for planned in &mut self.planned.workouts {
            planned.selected = planned.id == workout.id;
        }
        self.planned.selected = Some(workout.id.clone());
        let planned = self.planned.clone();
        self.publish(ServiceEventBody::Planned(planned));
        self.workouts
            .adopt(&workout.id, &workout.name, &workout.category, workout.plan);
        self.publish(ServiceEventBody::Workouts(self.workouts.wire()));
    }
}
