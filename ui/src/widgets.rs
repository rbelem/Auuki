//! Shared chrome: the fixed bottom strip, page tab headers, connection switches and the
//! small controls the screens repeat.

use crate::design::{BORDER, BOTTOM_NAME, GRAY, HEADER_LABEL, NAV_LABEL, PAGE_TAB, RED, WHITE};
use crate::icons;
use crate::protocol::{RecordingState, SessionCommand};
use crate::{Screen, State, select_tab};
use rune::{Color, El, Icon, col, el, icon, row, text};

/// The 100 pt bar pinned to the bottom of every screen: workout name, play control and the
/// three navigation tabs.
pub fn bottom_bar(s: &State) -> El {
    let screen = s.screen;
    col()
        .w_full()
        .h(100.0)
        .fill(crate::design::BG)
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER)
        .border_layout()
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_center()
                .justify_between()
                .pl(10.0)
                .pr(12.0)
                .child(text("DIJON").font(BOTTOM_NAME).color(WHITE))
                .child(play_button(s)),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .child(nav_button(
                    "tab-settings",
                    &icons::GEAR,
                    "Settings",
                    screen == Screen::Settings,
                    Screen::Settings,
                ))
                .child(nav_button(
                    "tab-home",
                    &icons::HOME,
                    "Home",
                    screen == Screen::Home,
                    Screen::Home,
                ))
                .child(nav_button(
                    "tab-workouts",
                    &icons::LIST,
                    "Workouts",
                    screen == Screen::Workouts,
                    Screen::Workouts,
                )),
        )
}

fn nav_button(
    key: &'static str,
    glyph: &'static Icon,
    label: &'static str,
    active: bool,
    screen: Screen,
) -> El {
    let tint = if active { WHITE } else { GRAY };
    col()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .grow(1.0)
        .h_full()
        .center()
        .on_press(move |s: &mut State| select_tab(s, screen))
        .child(icon(glyph, 20.0).color(tint))
        .child(text(label).font(NAV_LABEL).color(tint))
}

/// Start, pause and resume are one control whose command follows the service's recording
/// state. The UI holds no playback state of its own.
fn play_button(s: &State) -> El {
    let (glyph, label, command) = match s.session.recording {
        RecordingState::Started => (&icons::PAUSE, "Pause", SessionCommand::PauseRecording),
        RecordingState::Paused => (&icons::PLAY, "Resume", SessionCommand::ResumeRecording),
        RecordingState::Stopped => (&icons::PLAY, "Start", SessionCommand::StartRecording),
    };
    icon(glyph, 24.0)
        .key("watch-start")
        .role("button")
        .label(label)
        .focusable(true)
        .color(WHITE)
        .on_press(move |s: &mut State| s.send(command.clone()))
}

/// Renders `(label, active, key)` as the 55 pt page tabs used by Settings and Workouts.
pub fn top_tabs(tabs: &[(&'static str, bool, &'static str)]) -> El {
    let mut header = row().w_full().h(55.0);
    for (label, active, key) in tabs {
        let tint = if *active { WHITE } else { GRAY };
        header = header.child(
            row()
                .key(*key)
                .grow(1.0)
                .h_full()
                .center()
                .child(text(*label).font(PAGE_TAB).color(tint)),
        );
    }
    header
}

/// The two header indicators on the Home screen: a red dot and an uppercase label.
pub fn connection_switch(label: &'static str) -> El {
    connection_switch_with_state(label, true)
}

/// The same switch with the dot lit only while a link is up, so a glance says connected
/// without reading the label. Callers that own a status add its text as a child.
pub fn connection_switch_with_state(label: &'static str, connected: bool) -> El {
    let tint = if connected { RED } else { GRAY };
    row()
        .h(33.0)
        .px(15.0)
        .items_center()
        .child(el().size(14.0, 14.0).radius(7.0).fill(tint).mr(10.0))
        .child(text(label).font(HEADER_LABEL).color(WHITE))
}

/// The 24 pt radio used by the workout list.
pub fn radio(on: bool) -> El {
    let glyph = if on {
        &icons::RADIO_ON
    } else {
        &icons::RADIO_OFF
    };
    icon(glyph, 24.0).color(WHITE)
}

/// The 33 x 20 source toggle from the device cards.
pub fn toggle(on: bool, tint: Color) -> El {
    let glyph = if on {
        &icons::TOGGLE_ON
    } else {
        &icons::TOGGLE_OFF
    };
    icon(glyph, 33.0).size(33.0, 20.0).color(tint)
}
