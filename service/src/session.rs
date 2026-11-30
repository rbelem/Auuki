//! Recording session state machine.
//!
//! Port of formalism/session.qnt plus the parts of src/watch.js the model
//! abstracts. transition() is pure: it takes the current state and an event and
//! returns the next state plus the effects the shell must run. There is no I/O
//! in this module. An event whose guard fails leaves the state untouched and
//! produces no effects, mirroring a disabled Quint action.
//!
//! Two behaviours are implemented from src/watch.js where the model's literal
//! effect assignment contradicts its own helpers; see on_power_sample().

use auuki_protocol::{ControlMode, Target};
use serde::{Deserialize, Serialize};

/// Recording state. Mirrors WatchStatus in session.qnt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchStatus {
    Stopped,
    Started,
    Paused,
}

/// Workout state. Mirrors WorkoutStatus in session.qnt; the wire names keep
/// the JS spelling (src/db.js stores "stopped"/"started"/"done").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkoutStatus {
    #[serde(rename = "stopped")]
    WStopped,
    #[serde(rename = "started")]
    WStarted,
    #[serde(rename = "done")]
    WDone,
}

/// The session's full state. Construct with Session::new(); mutate only
/// through transition() so invariants_hold() stays true.
///
/// Fields are flat and named after the Quint variables. The model is the spec,
/// and a one-to-one mapping keeps Rust and Quint reviewable side by side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub watch_status: WatchStatus,
    pub workout_status: WorkoutStatus,
    pub interval_index: u32,
    /// 3 -> 2 -> 1 -> 0 -> -1. -1 is the latched "auto-start already fired".
    pub auto_start_counter: i8,
    /// Consecutive zero-power seconds while recording.
    pub auto_pause_counter: u8,
    pub has_been_auto_paused: bool,
    /// False for Test-category workouts (commit 443c7f7).
    pub auto_pause_enabled: bool,
    pub auto_start_enabled: bool,
    pub power: i32,
}

impl Session {
    /// Exactly init in session.qnt.
    pub fn new() -> Self {
        Self {
            watch_status: WatchStatus::Stopped,
            workout_status: WorkoutStatus::WStopped,
            interval_index: 0,
            auto_start_counter: 3,
            auto_pause_counter: 0,
            has_been_auto_paused: false,
            auto_pause_enabled: true,
            auto_start_enabled: true,
            power: 0,
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

/// Inputs to the reducer. UI events come over RPC; PowerSample comes from the
/// trainer's 1-second power stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    UiWatchStart,
    UiWorkoutStart,
    UiWatchPause,
    UiWatchResume,
    UiWatchStop,
    WorkoutDone,
    NextInterval,
    PreviousInterval,
    StepWithSlope,
    StepWithPower,
    ForceTestCategory,
    EnableAutoPause,
    PowerSample(i32),
}

/// Work the shell performs after a transition. The service records the ones it
/// does not implement yet, so the reducer's contract is explicit.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    StartTimer,
    StopTimer,
    /// Enter a mode without a new amount. The shell keeps the target it already
    /// holds if it belongs to that mode; `ControlState.target` is the only stored
    /// mode.
    SetControlMode(ControlMode),
    /// Make a target authoritative. The reducer owns the amount it chose (a
    /// slope step), so the shell never reads a second copy from the session.
    SetControlTarget(Target),
    /// A domain event the reducer synthesized from a power sample (auto-start,
    /// auto-pause, auto-resume). Subsystems observe it without re-entering the
    /// reducer.
    DispatchEvent(Event),
    Persist,
}

/// Pure reducer. Same guard semantics as the Quint actions: a failed guard
/// returns the input unchanged with no effects.
pub fn transition(state: Session, event: Event) -> (Session, Vec<Effect>) {
    debug_assert!(
        invariants_hold(&state),
        "transition entered with an illegal state: {:?}",
        state
    );

    let mut next = state.clone();
    let mut effects = Vec::new();

    match event {
        Event::UiWatchStart => match (state.watch_status, state.workout_status) {
            // src/watch.js start(): recording with no workout in progress pauses.
            (WatchStatus::Started, WorkoutStatus::WStarted) => {}
            (WatchStatus::Started, _) => {
                next.watch_status = WatchStatus::Paused;
                effects.push(Effect::StopTimer);
            }
            (WatchStatus::Paused, _) | (WatchStatus::Stopped, _) => {
                next.watch_status = WatchStatus::Started;
                effects.push(Effect::StartTimer);
            }
        },

        Event::UiWorkoutStart => {
            // Commit 1c89d44: never start a workout twice. A finished workout can
            // only be replaced after it advanced past interval 0.
            let blocked = state.workout_status == WorkoutStatus::WStarted
                || (state.workout_status == WorkoutStatus::WDone && state.interval_index == 0);
            if !blocked {
                next.workout_status = WorkoutStatus::WStarted;
                // A fresh workout always begins at interval 0, including after a
                // finished one that advanced past the first interval.
                next.interval_index = 0;
                if state.watch_status != WatchStatus::Started {
                    // src/watch.js startWorkout() starts the clock as well.
                    next.watch_status = WatchStatus::Started;
                    effects.push(Effect::StartTimer);
                }
            }
        }

        Event::UiWatchPause => {
            if state.watch_status == WatchStatus::Started {
                next.watch_status = WatchStatus::Paused;
                effects.push(Effect::StopTimer);
            }
        }

        Event::UiWatchResume => {
            if state.watch_status == WatchStatus::Paused {
                next.watch_status = WatchStatus::Started;
                // src/watch.js resume(): a manual resume ends the auto-pause, so
                // a later manual pause cannot be auto-resumed.
                next.has_been_auto_paused = false;
                effects.push(Effect::StartTimer);
            }
        }

        Event::UiWatchStop => {
            if state.watch_status != WatchStatus::Stopped {
                next.watch_status = WatchStatus::Stopped;
                next.workout_status = WorkoutStatus::WStopped;
                next.interval_index = 0;
                next.auto_start_counter = 3;
                next.auto_pause_counter = 0;
                next.has_been_auto_paused = false;
                effects.push(Effect::StopTimer);
            }
        }

        // Commit ac0ec21: finishing a workout keeps the recording running.
        Event::WorkoutDone => {
            if state.workout_status == WorkoutStatus::WStarted {
                next.workout_status = WorkoutStatus::WDone;
                // A done workout returns the trainer to a flat simulation target.
                effects.push(Effect::SetControlTarget(Target::Sim { grade_pct: 0.0 }));
            }
        }

        Event::NextInterval => {
            if state.workout_status == WorkoutStatus::WStarted {
                next.interval_index = state.interval_index + 1;
            }
        }

        // The previous-interval control. It never moves before the first interval.
        Event::PreviousInterval => {
            if state.workout_status == WorkoutStatus::WStarted && state.interval_index > 0 {
                next.interval_index = state.interval_index - 1;
            }
        }

        // src/watch.js:441-471: a slope target wins over a power target.
        Event::StepWithSlope => {
            if state.workout_status == WorkoutStatus::WStarted {
                effects.push(Effect::SetControlTarget(Target::Sim { grade_pct: 7.0 }));
            }
        }

        Event::StepWithPower => {
            if state.workout_status == WorkoutStatus::WStarted {
                effects.push(Effect::SetControlMode(ControlMode::Erg));
            }
        }

        // Commit 443c7f7: Test workouts never auto-pause. Clearing the latch is
        // required so the invariant also holds when a Test workout is loaded
        // while the previous one was auto-paused.
        Event::ForceTestCategory => {
            next.auto_pause_enabled = false;
            next.has_been_auto_paused = false;
        }

        Event::EnableAutoPause => {
            next.auto_pause_enabled = true;
        }

        Event::PowerSample(power) => {
            on_power_sample(&mut next, power, &mut effects);
        }
    }

    if next != state {
        effects.push(Effect::Persist);
        debug_assert!(
            invariants_hold(&next),
            "transition produced an illegal state: {:?} from {:?} via {:?}",
            next,
            state,
            event
        );
    }

    (next, effects)
}

/// One authoritative 1-second power sample drives pause, resume, and auto-start
/// atomically (src/watch.js:112-151, onPower1s in session.qnt).
///
/// The model assigns Started to watchStatus for every trigger, which would make
/// its own shouldResume (guarded on Paused) unreachable. This port implements
/// the intended behaviour: a pause pauses, a resume resumes, and auto-start
/// starts. The pause threshold is the fourth consecutive zero sample, matching
/// src/watch.js and the "4 zero-power samples pause" table.
fn on_power_sample(state: &mut Session, power: i32, effects: &mut Vec<Effect>) {
    let watch = state.watch_status;

    let pause_counter = if state.auto_pause_enabled && watch == WatchStatus::Started && power == 0 {
        state.auto_pause_counter.saturating_add(1)
    } else {
        0
    };
    let auto_pause =
        state.auto_pause_enabled && watch == WatchStatus::Started && pause_counter >= 4;
    let auto_resume = state.auto_pause_enabled
        && state.has_been_auto_paused
        && power > 40
        && watch == WatchStatus::Paused;
    let auto_start = state.auto_start_enabled
        && watch == WatchStatus::Stopped
        && state.auto_start_counter >= 0
        && power > 40
        && state.auto_start_counter == 0;

    state.power = power;
    state.auto_pause_counter = if auto_pause { 0 } else { pause_counter };
    state.auto_start_counter = next_auto_start_counter(state, power);

    if auto_pause {
        state.watch_status = WatchStatus::Paused;
        state.has_been_auto_paused = true;
        effects.push(Effect::StopTimer);
        effects.push(Effect::DispatchEvent(Event::UiWatchPause));
    } else if auto_resume {
        state.watch_status = WatchStatus::Started;
        state.has_been_auto_paused = false;
        effects.push(Effect::StartTimer);
        effects.push(Effect::DispatchEvent(Event::UiWatchResume));
    } else if auto_start {
        // Fires once; -1 latches until a stop resets the counter to 3.
        state.watch_status = WatchStatus::Started;
        state.workout_status = WorkoutStatus::WStarted;
        state.auto_start_counter = -1;
        effects.push(Effect::StartTimer);
        effects.push(Effect::DispatchEvent(Event::UiWatchStart));
        effects.push(Effect::DispatchEvent(Event::UiWorkoutStart));
    }
}

/// newAutoStartCounter in session.qnt.
fn next_auto_start_counter(state: &Session, power: i32) -> i8 {
    if !(state.auto_start_enabled && state.watch_status == WatchStatus::Stopped) {
        return state.auto_start_counter;
    }
    if state.auto_start_counter < 0 {
        return state.auto_start_counter;
    }
    if power == 0 {
        3
    } else if power > 40 && state.auto_start_counter == 0 {
        -1
    } else if power > 40 {
        state.auto_start_counter - 1
    } else {
        state.auto_start_counter
    }
}

/// Every invariant at the bottom of session.qnt, as one predicate. The reducer
/// asserts it in debug builds; tests assert it after arbitrary events.
pub fn invariants_hold(s: &Session) -> bool {
    // 443c7f7: a Test workout can never have latched an auto-pause.
    let test_workout_never_auto_pauses = s.auto_pause_enabled || !s.has_been_auto_paused;
    // 1c89d44: no duplicate workout start. A latched auto-start (-1) never
    // coexists with a stopped watch, so it cannot fire a second time. The
    // model's literal form (WStarted && interval > 0 && counter == -1) is
    // reachable by advancing a legitimately auto-started workout, so it is a
    // guard property of the reducer, not a state invariant; a test covers it.
    let no_duplicate_workout_start =
        !(s.watch_status == WatchStatus::Stopped && s.auto_start_counter == -1);
    // ac0ec21: a done workout while recording continues is legal.
    let valid_state_pair = !(s.watch_status == WatchStatus::Paused
        && s.workout_status == WorkoutStatus::WStopped
        && s.interval_index > 0);
    // -1 is absorbing while stopped: exactly one auto-start per session.
    let auto_start_latched = !(s.auto_start_counter == -1
        && s.watch_status == WatchStatus::Stopped
        && s.workout_status == WorkoutStatus::WStarted
        && s.interval_index == 0);
    let counter_bounds = (-1..=3).contains(&s.auto_start_counter) && s.auto_pause_counter <= 4;
    // A stopped recording never leaves an orphan started workout.
    let stop_resets_workout =
        !(s.watch_status == WatchStatus::Stopped && s.workout_status == WorkoutStatus::WStarted);

    test_workout_never_auto_pauses
        && no_duplicate_workout_start
        && valid_state_pair
        && auto_start_latched
        && counter_bounds
        && stop_resets_workout
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut state: Session, events: &[Event]) -> Session {
        for event in events {
            state = transition(state, *event).0;
        }
        state
    }

    #[test]
    fn watch_start_without_a_workout_pauses_the_recording() {
        let started = run(Session::new(), &[Event::UiWatchStart]);
        assert_eq!(started.watch_status, WatchStatus::Started);

        let paused = run(started, &[Event::UiWatchStart]);
        assert_eq!(paused.watch_status, WatchStatus::Paused);
    }

    #[test]
    fn auto_start_fires_on_the_fourth_high_power_sample_and_latches() {
        let waiting = run(Session::new(), &[Event::PowerSample(45); 3]);
        assert_eq!(waiting.watch_status, WatchStatus::Stopped);

        let (started, effects) = transition(waiting, Event::PowerSample(45));
        assert_eq!(started.watch_status, WatchStatus::Started);
        assert_eq!(started.workout_status, WorkoutStatus::WStarted);
        assert_eq!(started.auto_start_counter, -1);
        assert!(effects.contains(&Effect::StartTimer));

        let (again, _) = transition(started.clone(), Event::PowerSample(45));
        assert_eq!(again, started);
    }

    #[test]
    fn test_workout_never_auto_pauses() {
        let state = run(
            Session::new(),
            &[Event::ForceTestCategory, Event::UiWorkoutStart],
        );
        let state = run(state, &[Event::PowerSample(0); 10]);

        assert_eq!(state.watch_status, WatchStatus::Started);
        assert!(!state.has_been_auto_paused);
        assert!(invariants_hold(&state));
    }

    #[test]
    fn four_zero_samples_pause_and_power_resumes() {
        let riding = run(Session::new(), &[Event::UiWorkoutStart]);
        let paused = run(riding, &[Event::PowerSample(0); 4]);
        assert_eq!(paused.watch_status, WatchStatus::Paused);
        assert!(paused.has_been_auto_paused);

        let resumed = run(paused, &[Event::PowerSample(45)]);
        assert_eq!(resumed.watch_status, WatchStatus::Started);
        assert!(!resumed.has_been_auto_paused);
    }

    #[test]
    fn a_manual_resume_clears_the_auto_pause_latch() {
        let auto_paused = run(
            run(Session::new(), &[Event::UiWorkoutStart]),
            &[Event::PowerSample(0); 4],
        );
        assert!(auto_paused.has_been_auto_paused);

        let resumed = run(auto_paused, &[Event::UiWatchResume]);
        let manually_paused = run(resumed, &[Event::UiWatchPause]);
        let high_power = run(manually_paused, &[Event::PowerSample(45)]);

        assert_eq!(high_power.watch_status, WatchStatus::Paused);
    }

    #[test]
    fn stop_resets_the_workout_and_the_counters() {
        let state = run(
            Session::new(),
            &[
                Event::UiWorkoutStart,
                Event::NextInterval,
                Event::UiWatchStop,
            ],
        );

        assert_eq!(state.watch_status, WatchStatus::Stopped);
        assert_eq!(state.workout_status, WorkoutStatus::WStopped);
        assert_eq!(state.interval_index, 0);
        assert_eq!(state.auto_start_counter, 3);
    }

    #[test]
    fn the_session_does_not_store_a_second_control_mode_or_slope() {
        // ControlState.target is the only stored mode. A persisted session that
        // grew its own copy would be the bug this test pins.
        let value = serde_json::to_value(Session::new()).expect("session serializes");
        let object = value.as_object().expect("a session is an object");
        for key in ["control_mode", "controlMode", "slope_target", "slopeTarget"] {
            assert!(
                !object.contains_key(key),
                "the session must not carry {key}; ControlState.target owns the mode"
            );
        }
    }

    #[test]
    fn a_done_workout_keeps_recording_and_returns_to_flat_sim() {
        let riding = run(
            Session::new(),
            &[
                Event::UiWorkoutStart,
                Event::StepWithPower,
                Event::WorkoutDone,
            ],
        );

        assert_eq!(riding.workout_status, WorkoutStatus::WDone);
        assert_eq!(riding.watch_status, WatchStatus::Started);

        let before = run(
            Session::new(),
            &[Event::UiWorkoutStart, Event::StepWithPower],
        );
        let (_, effects) = transition(before, Event::WorkoutDone);
        assert!(
            effects.contains(&Effect::SetControlTarget(Target::Sim { grade_pct: 0.0 })),
            "a done workout returns a flat simulation target: {effects:?}"
        );
    }

    #[test]
    fn a_second_workout_start_is_ignored() {
        let started = run(Session::new(), &[Event::UiWorkoutStart]);
        let (same, effects) = transition(started.clone(), Event::UiWorkoutStart);

        assert_eq!(same, started);
        assert!(effects.is_empty());
    }

    #[test]
    fn a_slope_step_targets_sim_and_power_switches_the_mode_back() {
        let before = run(
            Session::new(),
            &[Event::UiWorkoutStart, Event::StepWithPower],
        );
        let (climbing, effects) = transition(before, Event::StepWithSlope);
        assert!(
            effects.contains(&Effect::SetControlTarget(Target::Sim { grade_pct: 7.0 })),
            "a slope step carries its amount: {effects:?}"
        );

        let (pulling, effects) = transition(climbing, Event::StepWithPower);
        assert!(
            effects.contains(&Effect::SetControlMode(ControlMode::Erg)),
            "a power step only selects a mode; the amount stays in ControlState: {effects:?}"
        );
        assert_eq!(pulling.watch_status, WatchStatus::Started);
    }

    #[test]
    fn no_single_event_breaks_an_invariant_from_a_reachable_state() {
        let seeds = [
            Session::new(),
            run(Session::new(), &[Event::UiWorkoutStart]),
            run(
                Session::new(),
                &[
                    Event::UiWorkoutStart,
                    Event::StepWithSlope,
                    Event::NextInterval,
                ],
            ),
            run(Session::new(), &[Event::PowerSample(45); 4]),
            run(Session::new(), &[Event::UiWorkoutStart, Event::WorkoutDone]),
        ];
        let events = [
            Event::UiWatchStart,
            Event::UiWorkoutStart,
            Event::UiWatchPause,
            Event::UiWatchResume,
            Event::UiWatchStop,
            Event::WorkoutDone,
            Event::NextInterval,
            Event::PreviousInterval,
            Event::StepWithSlope,
            Event::StepWithPower,
            Event::ForceTestCategory,
            Event::EnableAutoPause,
            Event::PowerSample(0),
            Event::PowerSample(10),
            Event::PowerSample(45),
        ];

        for seed in &seeds {
            for event in events {
                let (next, _) = transition(seed.clone(), event);
                assert!(
                    invariants_hold(&next),
                    "{:?} from {:?} broke an invariant: {:?}",
                    event,
                    seed,
                    next
                );
            }
        }
    }
}
