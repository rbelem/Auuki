//! Course mode: the loaded route owns the Sim target while it runs.
//!
//! The service keeps the decoded route and advances its grade from the odometer,
//! so a rider sees the same slope the FIT record carries. Loading a course saves
//! the target that was active, takes control of the trainer, and hands the target
//! back when the route ends or the rider clears the course. A bad file is an
//! `Error` event, never a silent flat ride.

use auuki_fit::course::{decode_course, Course};
use auuki_protocol::{CourseState, Target};

use super::Core;

/// One loaded route plus the target it borrowed.
pub(super) struct LoadedCourse {
    name: String,
    route: Course,
    saved_target: Option<Target>,
    active: bool,
    progress_m: f64,
}

impl Core {
    /// Decode and install a course. The old target is saved so it can come back
    /// when the route finishes.
    pub(super) fn load_course(&mut self, bytes: &[u8]) {
        let route = match decode_course(bytes) {
            Ok(route) => route,
            Err(error) => {
                self.publish(auuki_protocol::ServiceEventBody::Error {
                    message: format!("course: {error}"),
                });
                return;
            }
        };
        let distance = self.path.distance_m().unwrap_or(0.0);
        let grade = route.grade_at(distance);
        let name = route.name().to_owned();
        self.course = Some(LoadedCourse {
            name: name.clone(),
            route,
            saved_target: self.control.target,
            active: true,
            progress_m: distance,
        });
        // Course mode overrides the rider's lock: it is an explicit load, not a
        // mode change racing the rider.
        self.install_target(Target::Sim {
            grade_pct: grade as f32,
        });
        self.publish_course();
        eprintln!("course loaded: {name}");
    }

    /// Forget the route and give the borrowed target back.
    pub(super) fn clear_course(&mut self) {
        let saved = self
            .course
            .take()
            .and_then(|course| course.active.then_some(course.saved_target))
            .flatten();
        self.restore_target(saved);
        self.publish_course();
    }

    /// Advance the course one tick. Called before the odometer integrates, so the
    /// grade written to this second is the grade the route asks for at the
    /// distance already travelled.
    pub(super) fn update_course(&mut self) {
        let Some(course) = self.course.as_mut() else {
            return;
        };
        if !course.active {
            return;
        }

        let distance = self.path.distance_m().unwrap_or(0.0);
        let total = course.route.distance_m();
        if distance >= total {
            course.active = false;
            course.progress_m = total;
            let saved = course.saved_target;
            self.publish_course();
            self.restore_target(saved);
            return;
        }

        let grade = course.route.grade_at(distance);
        course.progress_m = distance;
        if self.active_slope() != Some(grade) {
            self.install_target(Target::Sim {
                grade_pct: grade as f32,
            });
        }
        self.publish_course();
    }

    /// The course as the wire carries it.
    pub(super) fn course_state(&self) -> CourseState {
        match &self.course {
            None => CourseState::default(),
            Some(course) => {
                let distance = course.progress_m;
                CourseState {
                    name: Some(course.name.clone()),
                    distance_m: Some(course.route.distance_m()),
                    progress_m: Some(distance),
                    grade_pct: Some(course.route.grade_at(distance) as f32),
                    active: course.active,
                }
            }
        }
    }

    fn publish_course(&mut self) {
        let state = self.course_state();
        self.publish(auuki_protocol::ServiceEventBody::Course(state));
    }

    /// Put back the target the course borrowed, or clear it when there was none.
    fn restore_target(&mut self, target: Option<Target>) {
        match target {
            Some(target) => self.install_target(target),
            None => {
                if self.control.target.is_some() {
                    self.control.target = None;
                    self.publish(auuki_protocol::ServiceEventBody::Control(self.control));
                    self.persist();
                }
            }
        }
    }
}
