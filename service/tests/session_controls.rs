//! Interval-index controls on the pure session reducer.
//!
//! These exercise the public reducer without the service core, so a regression in
//! the previous-interval guard or the fresh-start reset fails here first.

use auuki_service::{invariants_hold, transition, Event, Session, WorkoutStatus};

fn run(mut state: Session, events: &[Event]) -> Session {
    for event in events {
        state = transition(state, *event).0;
    }
    state
}

#[test]
fn the_previous_interval_control_moves_back_but_not_before_zero() {
    let advanced = run(
        Session::new(),
        &[
            Event::UiWorkoutStart,
            Event::NextInterval,
            Event::NextInterval,
        ],
    );
    assert_eq!(advanced.interval_index, 2);

    let back = run(advanced.clone(), &[Event::PreviousInterval]);
    assert_eq!(back.interval_index, 1);

    let at_start = run(back, &[Event::PreviousInterval]);
    assert_eq!(at_start.interval_index, 0);
    let (still, effects) = transition(at_start.clone(), Event::PreviousInterval);
    assert_eq!(still, at_start, "the first interval has no predecessor");
    assert!(effects.is_empty());
}

#[test]
fn a_fresh_workout_starts_at_interval_zero_after_a_finished_one() {
    let finished = run(
        Session::new(),
        &[
            Event::UiWorkoutStart,
            Event::NextInterval,
            Event::NextInterval,
            Event::WorkoutDone,
        ],
    );
    assert_eq!(finished.workout_status, WorkoutStatus::WDone);
    assert_eq!(finished.interval_index, 2);

    let restarted = run(finished, &[Event::UiWorkoutStart]);
    assert_eq!(restarted.workout_status, WorkoutStatus::WStarted);
    assert_eq!(restarted.interval_index, 0);
    assert!(invariants_hold(&restarted));
}
