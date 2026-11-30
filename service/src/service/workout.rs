//! Workout commands and the interval timeline that executes the selected plan.
//!
//! The reducer owns the workout status and the interval index; this module owns the
//! plan clock the reducer does not model. Every transition still goes through
//! [super::Core::step], so one source decides the session status.

use crate::rpc::{ServiceEventBody, WorkoutDraft, WorkoutTimeline};
use crate::session::{Event, WatchStatus, WorkoutStatus};
use crate::workout::{self, Tick, Timeline};

use super::Core;

impl Core {
    /// Start the selected workout with a three-second pre-ride countdown. The
    /// reducer starts the recording clock as well, so the first interval begins on
    /// a started second.
    pub(super) fn start_workout(&mut self) {
        if self.session.workout_status == WorkoutStatus::WStarted {
            return;
        }
        // No library entry still starts the recording, which is the legacy contract
        // for a rider with no plan. The interval clock only exists when a plan does.
        let Some(workout) = self.workouts.selected().cloned() else {
            self.step(Event::UiWorkoutStart);
            return;
        };
        let plan = workout::plan_of(&workout, self.settings.ftp_watts);
        if plan.intervals.is_empty() {
            self.report_error("the selected workout has no intervals".to_owned());
            return;
        }
        let workout_id = self.workouts.selected_id().unwrap_or_default().to_owned();
        self.step(Event::UiWorkoutStart);
        if self.session.workout_status != WorkoutStatus::WStarted {
            return;
        }
        self.timeline = Some(Timeline {
            workout_id,
            plan,
            countdown: Some(3),
            elapsed_s: 0.0,
            text: Some("Starting in 3".to_owned()),
            finished: false,
        });
        self.interval_started_s = self.elapsed_s;
        self.publish_timeline();
    }

    pub(super) fn finish_workout(&mut self) {
        if self.session.workout_status != WorkoutStatus::WStarted {
            return;
        }
        self.step(Event::WorkoutDone);
        if let Some(timeline) = self.timeline.as_mut() {
            timeline.finished = true;
            timeline.countdown = None;
            timeline.text = None;
            timeline.elapsed_s = timeline
                .plan
                .intervals
                .last()
                .map(|interval| interval.duration_s)
                .unwrap_or(0.0);
        }
        self.publish_timeline();
    }

    /// One started second of the workout clock. Called from the core tick after the
    /// recorder wrote its sample, so the interval boundary and the record agree.
    pub(super) fn advance_workout(&mut self) {
        if self.session.workout_status != WorkoutStatus::WStarted
            || self.session.watch_status != WatchStatus::Started
        {
            return;
        }
        let index = self.session.interval_index as usize;
        let tick = self.timeline.as_mut().map(|timeline| timeline.tick(index));
        match tick {
            Some(Tick::Begin(next)) => self.begin_interval(next),
            Some(Tick::Finish) => self.finish_workout(),
            Some(Tick::Continue) | None => self.publish_timeline(),
        }
    }

    /// Move the session's interval index to `index`, apply its target and reset the
    /// interval clock. A target that cannot be expressed is left to the rider; the
    /// timeline still shows it.
    pub(super) fn begin_interval(&mut self, index: usize) {
        let Some(interval) = self
            .timeline
            .as_ref()
            .and_then(|timeline| timeline.plan.intervals.get(index))
            .cloned()
        else {
            self.finish_workout();
            return;
        };
        let current = self.session.interval_index as usize;
        if index > current {
            for _ in current..index {
                self.step(Event::NextInterval);
            }
        } else if index < current {
            for _ in index..current {
                self.step(Event::PreviousInterval);
            }
        }
        if let Some(timeline) = self.timeline.as_mut() {
            timeline.elapsed_s = 0.0;
            timeline.finished = false;
            timeline.text = workout::active_text(&timeline.plan, index, 0.0);
        }
        self.interval_started_s = self.elapsed_s;
        if let Some(target) = workout::control_target(&interval.target) {
            self.set_control_target(target);
        }
        self.publish_timeline();
    }

    pub(super) fn previous_interval(&mut self) {
        if self.session.workout_status != WorkoutStatus::WStarted || self.timeline.is_none() {
            return;
        }
        if self.session.interval_index == 0 {
            return;
        }
        let target = self.session.interval_index - 1;
        self.step(Event::PreviousInterval);
        self.begin_interval(target as usize);
    }

    pub(super) fn next_interval(&mut self) {
        if self.session.workout_status != WorkoutStatus::WStarted || self.timeline.is_none() {
            return;
        }
        let current = self.session.interval_index as usize;
        let count = self
            .timeline
            .as_ref()
            .map(|timeline| timeline.plan.intervals.len())
            .unwrap_or(0);
        if current + 1 >= count {
            self.finish_workout();
        } else {
            self.begin_interval(current + 1);
        }
    }

    pub(super) fn select_workout(&mut self, id: &str) {
        if self.workouts.select(id) {
            self.publish(ServiceEventBody::Workouts(self.workouts.wire()));
        } else {
            self.report_error(format!("unknown workout: {id}"));
        }
    }

    pub(super) fn load_workout(&mut self, name: &str, contents: &str) {
        match self.workouts.import(name, contents) {
            Ok(_) => self.publish(ServiceEventBody::Workouts(self.workouts.wire())),
            Err(message) => self.report_error(format!("workout import failed: {message}")),
        }
    }

    pub(super) fn save_workout(&mut self, draft: &WorkoutDraft) {
        let ftp = self.settings.ftp_watts;
        match self.workouts.save(draft, ftp) {
            Ok(_) => self.publish(ServiceEventBody::Workouts(self.workouts.wire())),
            Err(message) => self.report_error(format!("workout save failed: {message}")),
        }
    }

    /// The current plan plus its clock, or `None` when no workout is loaded.
    pub(super) fn timeline_wire(&self) -> Option<WorkoutTimeline> {
        let timeline = self.timeline.as_ref()?;
        let last = timeline.plan.intervals.len().saturating_sub(1);
        let index = (self.session.interval_index as usize).min(last);
        let duration = timeline
            .plan
            .intervals
            .get(index)
            .map(|interval| interval.duration_s)
            .unwrap_or(0.0);
        Some(WorkoutTimeline {
            workout_id: timeline.workout_id.clone(),
            plan: timeline.plan.clone(),
            interval_index: index,
            interval_elapsed_s: timeline.elapsed_s,
            interval_remaining_s: (duration - timeline.elapsed_s).max(0.0),
            text: timeline.text.clone(),
            auto_start_s: timeline.countdown,
            lap_index: self.laps.len() as u16,
            finished: timeline.finished,
        })
    }

    pub(super) fn publish_timeline(&mut self) {
        if let Some(timeline) = self.timeline_wire() {
            self.publish(ServiceEventBody::WorkoutTimeline(timeline));
        }
    }
}
