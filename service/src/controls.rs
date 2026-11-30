//! Controller buttons to session commands.
//!
//! An OpenBikeControl or Race Controller frame is not a metric. The decoder at the
//! BLE boundary says which button moved; this module knows the ride's current
//! target and watch status, and produces the commands the core already validates.
//! Pure: the core passes its state in and applies the commands it gets back.
//!
//! The mapping follows src/ble/obc/controls.js: paddles and difficulty buttons step
//! the active target, pause/resume follow the watch, skip/lap close a lap, and
//! changeMode cycles Erg -> Resistance -> Sim. Buttons with no ride meaning (menu,
//! steering, camera, brake) are ignored rather than invented.
//!
//! Race Controller plus and minus step the active target, the same as the
//! OpenBikeControl paddles, through the same `step_target` helper. The PWA decodes
//! the pod's button frame but maps it to nothing, and the pod reports only plus and
//! minus, so virtual gear has no reference behaviour to follow (ticket #19). Keeping
//! both controller families on one mapping leaves one code path and one test surface.

use auuki_ble::{ButtonAction, ButtonMessage, ButtonState, ControlMessage, RaceControllerMessage};
use auuki_protocol::{SessionCommand, Target};

use crate::session::WatchStatus;

/// Translate one controller report into ordered session commands.
///
/// `target` is the core's current target. The function advances its own copy as
/// it walks the frame, so two paddle presses produce two different targets.
pub fn commands(
    control: &ControlMessage,
    target: Option<Target>,
    watch: WatchStatus,
) -> Vec<SessionCommand> {
    let mut target = target;
    let mut commands = Vec::new();
    match control {
        ControlMessage::Buttons(messages) => {
            for message in messages {
                apply_button(message, &mut target, watch, &mut commands);
            }
        }
        ControlMessage::RaceController(RaceControllerMessage::Buttons { plus, minus }) => {
            if *plus {
                step_target(&mut target, &mut commands, true);
            }
            if *minus {
                step_target(&mut target, &mut commands, false);
            }
        }
        ControlMessage::RaceController(
            RaceControllerMessage::Idle | RaceControllerMessage::Unknown,
        ) => {}
    }
    commands
}

fn apply_button(
    message: &ButtonMessage,
    target: &mut Option<Target>,
    watch: WatchStatus,
    commands: &mut Vec<SessionCommand>,
) {
    let (action, state) = (message.action, message.state);
    match action {
        ButtonAction::ShiftUp | ButtonAction::IncreaseDifficulty
            if state == ButtonState::Pressed =>
        {
            step_target(target, commands, true);
        }
        ButtonAction::ShiftDown | ButtonAction::DecreaseDifficulty
            if state == ButtonState::Pressed =>
        {
            step_target(target, commands, false);
        }
        ButtonAction::GearSet if state == ButtonState::Value => {
            if let Some(value) = message.value {
                let gear = value.round().clamp(1.0, 254.0) as u8;
                *target = Some(Target::VirtualGear { gear });
                commands.push(SessionCommand::SetTarget(Target::VirtualGear { gear }));
            }
        }
        ButtonAction::Pause if state == ButtonState::Pressed && watch == WatchStatus::Started => {
            commands.push(SessionCommand::PauseRecording);
        }
        ButtonAction::Resume if state == ButtonState::Pressed => match watch {
            WatchStatus::Paused => commands.push(SessionCommand::ResumeRecording),
            WatchStatus::Stopped => {
                commands.push(SessionCommand::StartRecording);
                commands.push(SessionCommand::StartWorkout);
            }
            WatchStatus::Started => {}
        },
        ButtonAction::SkipInterval | ButtonAction::Lap if state == ButtonState::Pressed => {
            commands.push(SessionCommand::Lap);
        }
        ButtonAction::ChangeMode if state == ButtonState::Pressed => {
            let next = next_mode(*target);
            *target = Some(next);
            commands.push(SessionCommand::SetTarget(next));
        }
        _ => {}
    }
}

fn step_target(target: &mut Option<Target>, commands: &mut Vec<SessionCommand>, up: bool) {
    let next = stepped(*target, up);
    *target = Some(next);
    commands.push(SessionCommand::SetTarget(next));
}

fn stepped(target: Option<Target>, up: bool) -> Target {
    match target {
        Some(Target::Erg { watts }) => Target::Erg {
            watts: step_i32(i32::from(watts), 10, 0, 4000, up) as u16,
        },
        Some(Target::Sim { grade_pct }) => Target::Sim {
            grade_pct: step_f64(f64::from(grade_pct), 0.5, -40.0, 40.0, up) as f32,
        },
        Some(Target::Resistance { level }) => Target::Resistance {
            level: step_i32(i32::from(level), 10, 0, 100, up) as u8,
        },
        Some(Target::VirtualGear { gear }) => Target::VirtualGear {
            gear: step_gear(gear, up),
        },
        None => Target::Erg {
            watts: if up { 10 } else { 0 },
        },
    }
}

fn next_mode(target: Option<Target>) -> Target {
    match target.map(|target| target.mode()) {
        Some(auuki_protocol::ControlMode::Erg) | None => Target::Resistance { level: 0 },
        Some(auuki_protocol::ControlMode::Resistance) => Target::Sim { grade_pct: 0.0 },
        Some(auuki_protocol::ControlMode::Sim | auuki_protocol::ControlMode::VirtualGear) => {
            Target::Erg { watts: 0 }
        }
    }
}

fn step_i32(value: i32, step: i32, min: i32, max: i32, up: bool) -> i32 {
    if up {
        (value + step).min(max)
    } else {
        (value - step).max(min)
    }
}

fn step_f64(value: f64, step: f64, min: f64, max: f64, up: bool) -> f64 {
    if up {
        (value + step).min(max)
    } else {
        (value - step).max(min)
    }
}

fn step_gear(gear: u8, up: bool) -> u8 {
    if up {
        gear.saturating_add(1).clamp(1, 254)
    } else if gear <= 1 {
        gear
    } else {
        gear - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use auuki_ble::ButtonMessage;

    fn button(action: ButtonAction, state: ButtonState, value: Option<f32>) -> ButtonMessage {
        ButtonMessage {
            id: 0,
            action,
            kind: auuki_ble::ButtonKind::Digital,
            state,
            value,
        }
    }

    fn press(action: ButtonAction) -> ControlMessage {
        ControlMessage::Buttons(vec![button(action, ButtonState::Pressed, None)])
    }

    fn race_controller(plus: bool, minus: bool) -> ControlMessage {
        ControlMessage::RaceController(RaceControllerMessage::Buttons { plus, minus })
    }

    #[test]
    fn a_paddle_steps_the_active_target() {
        let target = Some(Target::Erg { watts: 100 });
        assert_eq!(
            commands(&press(ButtonAction::ShiftUp), target, WatchStatus::Started),
            vec![SessionCommand::SetTarget(Target::Erg { watts: 110 })]
        );
    }

    #[test]
    fn two_presses_in_one_frame_step_twice() {
        let frame = ControlMessage::Buttons(vec![
            button(ButtonAction::ShiftUp, ButtonState::Pressed, None),
            button(ButtonAction::ShiftUp, ButtonState::Pressed, None),
        ]);
        assert_eq!(
            commands(
                &frame,
                Some(Target::Erg { watts: 100 }),
                WatchStatus::Started
            ),
            vec![
                SessionCommand::SetTarget(Target::Erg { watts: 110 }),
                SessionCommand::SetTarget(Target::Erg { watts: 120 }),
            ]
        );
    }

    #[test]
    fn a_released_paddle_does_nothing() {
        let frame = ControlMessage::Buttons(vec![button(
            ButtonAction::ShiftUp,
            ButtonState::Released,
            None,
        )]);
        assert!(commands(
            &frame,
            Some(Target::Erg { watts: 100 }),
            WatchStatus::Started
        )
        .is_empty());
    }

    #[test]
    fn slope_steps_by_half_a_percent() {
        assert_eq!(
            commands(
                &press(ButtonAction::DecreaseDifficulty),
                Some(Target::Sim { grade_pct: 4.0 }),
                WatchStatus::Started
            ),
            vec![SessionCommand::SetTarget(Target::Sim { grade_pct: 3.5 })]
        );
    }

    #[test]
    fn resistance_never_leaves_its_range() {
        assert_eq!(
            commands(
                &press(ButtonAction::IncreaseDifficulty),
                Some(Target::Resistance { level: 95 }),
                WatchStatus::Started
            ),
            vec![SessionCommand::SetTarget(Target::Resistance { level: 100 })]
        );
    }

    #[test]
    fn the_first_press_starts_from_ten_watts() {
        assert_eq!(
            commands(&press(ButtonAction::ShiftUp), None, WatchStatus::Started),
            vec![SessionCommand::SetTarget(Target::Erg { watts: 10 })]
        );
    }

    #[test]
    fn a_direct_gear_pick_becomes_a_virtual_gear_target() {
        let frame = ControlMessage::Buttons(vec![button(
            ButtonAction::GearSet,
            ButtonState::Value,
            Some(7.0),
        )]);
        assert_eq!(
            commands(&frame, None, WatchStatus::Started),
            vec![SessionCommand::SetTarget(Target::VirtualGear { gear: 7 })]
        );
    }

    #[test]
    fn pause_and_resume_follow_the_watch() {
        assert_eq!(
            commands(&press(ButtonAction::Pause), None, WatchStatus::Started),
            vec![SessionCommand::PauseRecording]
        );
        assert!(commands(&press(ButtonAction::Pause), None, WatchStatus::Paused).is_empty());
        assert_eq!(
            commands(&press(ButtonAction::Resume), None, WatchStatus::Paused),
            vec![SessionCommand::ResumeRecording]
        );
        assert_eq!(
            commands(&press(ButtonAction::Resume), None, WatchStatus::Stopped),
            vec![SessionCommand::StartRecording, SessionCommand::StartWorkout]
        );
    }

    #[test]
    fn skip_and_lap_mark_a_lap() {
        assert_eq!(
            commands(
                &press(ButtonAction::SkipInterval),
                None,
                WatchStatus::Started
            ),
            vec![SessionCommand::Lap]
        );
        assert_eq!(
            commands(&press(ButtonAction::Lap), None, WatchStatus::Started),
            vec![SessionCommand::Lap]
        );
    }

    #[test]
    fn change_mode_cycles_erg_resistance_sim() {
        assert_eq!(
            commands(
                &press(ButtonAction::ChangeMode),
                Some(Target::Erg { watts: 180 }),
                WatchStatus::Started
            ),
            vec![SessionCommand::SetTarget(Target::Resistance { level: 0 })]
        );
        assert_eq!(
            commands(
                &press(ButtonAction::ChangeMode),
                Some(Target::Sim { grade_pct: 2.0 }),
                WatchStatus::Started
            ),
            vec![SessionCommand::SetTarget(Target::Erg { watts: 0 })]
        );
    }

    #[test]
    fn race_controller_plus_steps_the_active_target_up() {
        assert_eq!(
            commands(
                &race_controller(true, false),
                Some(Target::Erg { watts: 100 }),
                WatchStatus::Started
            ),
            vec![SessionCommand::SetTarget(Target::Erg { watts: 110 })]
        );
    }

    #[test]
    fn race_controller_minus_steps_the_active_target_down() {
        assert_eq!(
            commands(
                &race_controller(false, true),
                Some(Target::Erg { watts: 100 }),
                WatchStatus::Started
            ),
            vec![SessionCommand::SetTarget(Target::Erg { watts: 90 })]
        );
    }

    #[test]
    fn race_controller_plus_and_minus_step_every_target_mode() {
        for (target, up, down) in [
            (
                Target::Resistance { level: 30 },
                Target::Resistance { level: 40 },
                Target::Resistance { level: 20 },
            ),
            (
                Target::Sim { grade_pct: 4.0 },
                Target::Sim { grade_pct: 4.5 },
                Target::Sim { grade_pct: 3.5 },
            ),
        ] {
            assert_eq!(
                commands(
                    &race_controller(true, false),
                    Some(target),
                    WatchStatus::Started
                ),
                vec![SessionCommand::SetTarget(up)],
                "plus steps {target:?} up"
            );
            assert_eq!(
                commands(
                    &race_controller(false, true),
                    Some(target),
                    WatchStatus::Started
                ),
                vec![SessionCommand::SetTarget(down)],
                "minus steps {target:?} down"
            );
        }
    }

    #[test]
    fn a_race_controller_frame_without_a_press_sends_nothing() {
        for control in [
            race_controller(false, false),
            ControlMessage::RaceController(RaceControllerMessage::Idle),
            ControlMessage::RaceController(RaceControllerMessage::Unknown),
        ] {
            assert!(
                commands(
                    &control,
                    Some(Target::Erg { watts: 100 }),
                    WatchStatus::Started
                )
                .is_empty(),
                "{control:?} must not become a command"
            );
        }
    }

    #[test]
    fn buttons_without_a_ride_meaning_are_ignored() {
        for action in [
            ButtonAction::Menu,
            ButtonAction::SteerLeft,
            ButtonAction::Brake,
            ButtonAction::Camera,
        ] {
            assert!(
                commands(&press(action), None, WatchStatus::Started).is_empty(),
                "{action:?} must not become a command"
            );
        }
    }
}
