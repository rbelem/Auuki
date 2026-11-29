//! Tab navigation is the only view-local state machine. These tests drive the
//! public pure reducer, so they need no GPU, window, or service.

use auuki_ui::{Screen, TabEffect, TabEvent, tab_transition};

const SCREENS: [Screen; 3] = [Screen::Home, Screen::Settings, Screen::Workouts];

#[test]
fn the_app_opens_on_home() {
    assert_eq!(Screen::default(), Screen::Home);
}

#[test]
fn selecting_every_tab_reaches_that_screen_and_emits_one_show_effect() {
    for current in SCREENS {
        for next in SCREENS {
            let (landed, effects) = tab_transition(current, TabEvent::Select(next));
            assert_eq!(landed, next, "selecting {next:?} from {current:?}");
            if next == current {
                assert!(
                    effects.is_empty(),
                    "re-selecting {next:?} must not schedule a redraw"
                );
            } else {
                assert_eq!(
                    effects,
                    vec![TabEffect::Show(next)],
                    "selecting {next:?} from {current:?} must show exactly that screen"
                );
            }
        }
    }
}

#[test]
fn a_full_tab_cycle_returns_to_home() {
    let mut screen = Screen::Home;
    for next in [Screen::Settings, Screen::Workouts, Screen::Home] {
        let (landed, effects) = tab_transition(screen, TabEvent::Select(next));
        assert_eq!(landed, next);
        assert_eq!(effects, vec![TabEffect::Show(next)]);
        screen = landed;
    }
    assert_eq!(screen, Screen::Home);
}

#[test]
fn re_selecting_the_current_tab_is_a_no_op_from_every_screen() {
    for screen in SCREENS {
        assert_eq!(
            tab_transition(screen, TabEvent::Select(screen)),
            (screen, Vec::new()),
            "re-selecting {screen:?}"
        );
    }
}
