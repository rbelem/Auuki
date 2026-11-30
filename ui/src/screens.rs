//! The top-level screen and its pure tab reducer.

use crate::State;

/// The three top-level screens. `Default` is the screen the app opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Home,
    Settings,
    Workouts,
}

/// What the user did to the bottom tab bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabEvent {
    Select(Screen),
}

/// What the shell must run after a tab change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabEffect {
    /// Draw `screen` on the next frame.
    Show(Screen),
}

/// The tab state machine: a pure function of the current screen and one event. It returns the
/// next screen plus the effects the caller applies, so the transition is testable without Rune.
pub fn tab_transition(screen: Screen, event: TabEvent) -> (Screen, Vec<TabEffect>) {
    match event {
        TabEvent::Select(next) if next != screen => (next, vec![TabEffect::Show(next)]),
        TabEvent::Select(_) => (screen, Vec::new()),
    }
}

/// Applies a tab selection through [`tab_transition`] and its effects. The bottom bar's press
/// handlers call this; the reducer stays pure.
pub(crate) fn select_tab(s: &mut State, next: Screen) {
    let (mut screen, effects) = tab_transition(s.screen, TabEvent::Select(next));
    for effect in effects {
        match effect {
            TabEffect::Show(shown) => screen = shown,
        }
    }
    s.screen = screen;
}
