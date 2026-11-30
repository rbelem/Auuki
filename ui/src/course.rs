//! Load a FIT course through the host's open dialog and show its progress.
//!
//! The UI never decodes the route: it reads the chosen file and sends the bytes,
//! and the service owns the course and the slope it drives. That keeps one
//! authority for what the trainer does and lets a headless client load a course
//! the same way.

use rune::{FileDialogOptions, Tx};

use crate::State;
use crate::protocol::{CourseState, SessionCommand};

/// MIME type registered for a FIT file. The same type an activity export uses.
const MIME_TYPE: &str = "application/vnd.garmin.fit";
const FILTER_NAME: &str = "FIT course";

/// The open dialog: a FIT filter and no starting directory.
pub(crate) fn open_options() -> FileDialogOptions {
    FileDialogOptions {
        title: "Load FIT course".to_owned(),
        ..FileDialogOptions::default()
    }
    .filter(FILTER_NAME, &[MIME_TYPE])
}

/// Open the picker, read the chosen bytes and hand them to the service.
/// Cancelling is a normal answer and changes nothing.
pub(crate) fn request_load(_s: &mut State, tx: &mut Tx) {
    tx.pick_file(open_options(), |s: &mut State, answer, _tx| match answer {
        Ok(None) => {}
        Ok(Some(handle)) => match handle.read_bytes() {
            Ok(bytes) => {
                s.service_error = None;
                s.send(SessionCommand::LoadCourse { bytes });
            }
            Err(error) => s.service_error = Some(format!("course read failed: {error}")),
        },
        Err(error) => s.service_error = Some(format!("course picker failed: {error}")),
    });
}

/// One line for the course bar: its name, progress and whether it still owns
/// the slope. An absent course reads as `NONE` instead of a blank tile.
pub(crate) fn label(course: &CourseState) -> String {
    let Some(name) = &course.name else {
        return "NONE".to_owned();
    };
    let percent = match (course.progress_m, course.distance_m) {
        (Some(progress), Some(distance)) if distance > 0.0 => {
            (progress / distance * 100.0).clamp(0.0, 100.0)
        }
        _ => 0.0,
    };
    let state = if course.active { "RIDING" } else { "DONE" };
    format!("{name} {percent:.0}% {state}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_course_reads_as_none() {
        assert_eq!(label(&CourseState::default()), "NONE");
    }

    #[test]
    fn a_loaded_course_shows_its_name_and_progress() {
        let course = CourseState {
            name: Some("Alpe".to_owned()),
            distance_m: Some(1_000.0),
            progress_m: Some(250.0),
            grade_pct: Some(8.0),
            active: true,
        };
        assert_eq!(label(&course), "Alpe 25% RIDING");
    }

    #[test]
    fn a_finished_course_reads_as_done() {
        let course = CourseState {
            name: Some("Alpe".to_owned()),
            distance_m: Some(1_000.0),
            progress_m: Some(1_000.0),
            grade_pct: Some(0.0),
            active: false,
        };
        assert_eq!(label(&course), "Alpe 100% DONE");
    }
}
