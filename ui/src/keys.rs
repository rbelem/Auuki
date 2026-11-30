//! Keyboard shortcuts, matching the PWA's ride controls.
//!
//! Rune routes a key to the focused control first, then to the window's handler. This module
//! is that window handler: a focused text field consumes the letters, arrows and Space it
//! types, so a rider editing a value never triggers a ride command.
//!
//! Every shortcut calls the same function the matching button calls, so the mapping cannot
//! drift from the UI. The table is in ui/README.md.

use crate::State;
use crate::home::controls::{request_mode, request_step};
use crate::protocol::{ControlMode, SessionCommand};
use crate::widgets;
use rune::{Key, KeyEvent, Mods, Tx};

/// Apply one key. Returns true when the key was a shortcut, so Rune stops routing it.
pub(crate) fn shortcut(s: &mut State, event: &KeyEvent) -> bool {
    // Ride shortcuts are bare keys. A modifier belongs to the platform or an editor.
    if event.mods != Mods::default() {
        return false;
    }
    match &event.key {
        Key::Up => {
            request_step(s, true);
            true
        }
        Key::Down => {
            request_step(s, false);
            true
        }
        Key::Text(text) if text == " " => {
            s.send(widgets::play_command(s.session.recording));
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("e") => {
            request_mode(s, ControlMode::Erg);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("r") => {
            request_mode(s, ControlMode::Resistance);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("s") => {
            request_mode(s, ControlMode::Sim);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("l") => {
            s.send(SessionCommand::Lap);
            true
        }
        _ => false,
    }
}

/// Rune's window key handler.
pub(crate) fn on_key(s: &mut State, event: &KeyEvent, _tx: &mut Tx) -> bool {
    shortcut(s, event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{RecordingState, Target};
    use rune::{Key, KeyEvent, Mods};

    fn key(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    #[test]
    fn arrows_step_the_target_and_start_erg_at_the_default() {
        let mut s = State::default();
        assert!(shortcut(&mut s, &key(Key::Up)));
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::SetTarget(Target::Erg { watts: 180 })
            )],
            "the first up starts ERG at the design default"
        );

        s.outbox.clear();
        // The service owns the target; a real Control event would set it before the next key.
        s.session.control.target = Some(Target::Erg { watts: 180 });
        assert!(shortcut(&mut s, &key(Key::Down)));
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::SetTarget(Target::Erg { watts: 175 })
            )]
        );
    }

    #[test]
    fn e_r_and_s_select_the_three_modes() {
        for (letter, target) in [
            ("e", Target::Erg { watts: 180 }),
            ("r", Target::Resistance { level: 0 }),
            ("s", Target::Sim { grade_pct: 0.0 }),
        ] {
            let mut s = State::default();
            assert!(shortcut(&mut s, &key(Key::Text(letter.to_owned()))));
            assert_eq!(
                s.outbox,
                vec![crate::protocol::Command::SendCommand(
                    SessionCommand::SetTarget(target)
                )],
                "{letter} selects the mode's remembered target"
            );
        }
    }

    #[test]
    fn space_sends_the_same_command_as_the_play_button() {
        for recording in [
            RecordingState::Stopped,
            RecordingState::Started,
            RecordingState::Paused,
        ] {
            let mut s = State::default();
            s.session.recording = recording;
            assert!(shortcut(&mut s, &key(Key::Text(" ".to_owned()))));
            assert_eq!(
                s.outbox,
                vec![crate::protocol::Command::SendCommand(
                    widgets::play_command(recording)
                )],
                "Space mirrors the {recording:?} button"
            );
        }
    }

    #[test]
    fn l_marks_a_lap() {
        let mut s = State::default();
        assert!(shortcut(&mut s, &key(Key::Text("l".to_owned()))));
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(SessionCommand::Lap)]
        );
    }

    #[test]
    fn an_unknown_key_is_left_for_rune() {
        let mut s = State::default();
        assert!(!shortcut(&mut s, &key(Key::Text("x".to_owned()))));
        assert!(!shortcut(&mut s, &key(Key::Left)));
        assert!(s.outbox.is_empty());
    }

    #[test]
    fn a_modifier_keeps_the_shortcut_out_of_platform_chords() {
        let mut s = State::default();
        let mut event = key(Key::Text("e".to_owned()));
        event.mods.ctrl = true;
        assert!(!shortcut(&mut s, &event));
        assert!(s.outbox.is_empty());
    }

    #[test]
    fn a_locked_mode_keeps_the_shortcut_from_switching_modes() {
        let mut s = State::default();
        s.session.control.locked = true;
        assert!(shortcut(&mut s, &key(Key::Text("r".to_owned()))));
        assert!(s.outbox.is_empty(), "the lock blocks the mode shortcut");
    }
}
