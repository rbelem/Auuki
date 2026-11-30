//! Shared chrome: the fixed bottom strip, page tab headers, connection switches and the
//! small controls the screens repeat.

use crate::design::{
    BORDER, BOTTOM_NAME, CHROME, GRAY, HEADER_LABEL, NAV_LABEL, PAGE_TAB, RED, WHITE,
};
use crate::export::{self, SaveStatus};
use crate::icons;
use crate::protocol::{DeviceStatus, RecordingState, SessionCommand};
use crate::{Screen, State, select_tab};
use rune::{Color, El, Icon, col, el, icon, row, text};

/// The two-step stop control's view-local prompt. `Idle` offers Stop; `Confirm` asks
/// before the ride is finalised.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StopPrompt {
    #[default]
    Idle,
    Confirm,
}

/// What the rider did to the stop control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopAction {
    Ask,
    Cancel,
    Confirm,
}

/// The stop confirmation reducer. It is view-local: the service keeps owning the
/// recording, so confirming only queues the command. A `Stopped` snapshot or recording
/// event closes the prompt; the UI never writes `session.recording` itself.
pub(crate) fn stop_prompt_transition(
    prompt: StopPrompt,
    action: StopAction,
    recording: RecordingState,
) -> (StopPrompt, Option<SessionCommand>) {
    if recording == RecordingState::Stopped {
        return (StopPrompt::Idle, None);
    }
    match (prompt, action) {
        (StopPrompt::Confirm, StopAction::Cancel) => (StopPrompt::Idle, None),
        (StopPrompt::Confirm, StopAction::Confirm) => {
            (StopPrompt::Idle, Some(SessionCommand::StopRecording))
        }
        (StopPrompt::Confirm, StopAction::Ask) => (StopPrompt::Confirm, None),
        (StopPrompt::Idle, StopAction::Ask) => (StopPrompt::Confirm, None),
        (StopPrompt::Idle, StopAction::Cancel | StopAction::Confirm) => (StopPrompt::Idle, None),
    }
}

/// The 100 pt bar pinned to the bottom of every screen: ride name or save status, the
/// play control, the Stop or Save control and the three navigation tabs.
pub fn bottom_bar(s: &State) -> El {
    let screen = s.screen;
    let actions = if s.stop_prompt == StopPrompt::Confirm {
        stop_confirmation()
    } else {
        ride_actions(s)
    };
    col()
        .w_full()
        .h(100.0)
        .fill(crate::design::BG)
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER)
        .border_layout()
        .child(actions)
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

/// The ride name, or the last save result, followed by the controls that apply to the
/// service's current recording state.
fn ride_actions(s: &State) -> El {
    let mut controls = row().items_center().gap(8.0).child(play_button(s));
    if s.session.recording != RecordingState::Stopped {
        controls = controls.child(stop_button());
    } else if s.session.activity.is_some() {
        controls = controls.child(save_button());
    }
    row()
        .w_full()
        .grow(1.0)
        .items_center()
        .justify_between()
        .pl(10.0)
        .pr(12.0)
        .child(
            text(save_status_text(s))
                .key("save-status")
                .font(BOTTOM_NAME)
                .color(save_status_color(s)),
        )
        .child(controls)
}

/// The word on the left of the action row. A finished activity's save result replaces the
/// selected workout's name, and an empty library shows the app name rather than a sample.
/// The private activity path is never part of it.
pub(crate) fn save_status_text(s: &State) -> String {
    match s.save_status {
        SaveStatus::Idle => s
            .session
            .workouts
            .workouts
            .iter()
            .find(|workout| workout.selected)
            .map(|workout| workout.name.clone())
            .unwrap_or_else(|| "AUUKI".to_owned()),
        SaveStatus::Saved => "SAVED".to_owned(),
        SaveStatus::Failed => "SAVE FAILED".to_owned(),
    }
}

fn save_status_color(s: &State) -> Color {
    match s.save_status {
        SaveStatus::Failed => RED,
        SaveStatus::Idle | SaveStatus::Saved => WHITE,
    }
}

/// Stop is visible only while a recording is running or paused.
fn stop_button() -> El {
    icon(&icons::STOP, 24.0)
        .key("ride-stop")
        .role("button")
        .label("Stop ride")
        .focusable(true)
        .color(WHITE)
        .on_press(|s: &mut State| s.ride_stop(StopAction::Ask))
}

/// The confirmation row replaces the action row until the rider answers.
fn stop_confirmation() -> El {
    row()
        .w_full()
        .grow(1.0)
        .items_center()
        .justify_between()
        .pl(10.0)
        .pr(12.0)
        .child(text("STOP RIDE?").font(BOTTOM_NAME).color(WHITE))
        .child(
            row()
                .items_center()
                .gap(10.0)
                .child(text_button(
                    "ride-stop-cancel",
                    "Cancel stop",
                    "CANCEL",
                    |s: &mut State| s.ride_stop(StopAction::Cancel),
                ))
                .child(text_button(
                    "ride-stop-confirm",
                    "Confirm stop",
                    "STOP",
                    |s: &mut State| s.ride_stop(StopAction::Confirm),
                )),
        )
}

/// A stopped ride with a written FIT exposes the host's save dialog.
fn save_button() -> El {
    row()
        .key("save-fit")
        .role("button")
        .label("Save FIT")
        .focusable(true)
        .h(32.0)
        .px(10.0)
        .radius(3.0)
        .fill(CHROME)
        .border(1.0, BORDER)
        .border_layout()
        .center()
        .on_press_tx(export::request_save)
        .child(text("SAVE").font(NAV_LABEL).color(WHITE))
}

fn text_button(
    key: &'static str,
    label: &'static str,
    caption: &'static str,
    on_press: fn(&mut State),
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(30.0)
        .px(10.0)
        .radius(3.0)
        .fill(CHROME)
        .border(1.0, BORDER)
        .border_layout()
        .center()
        .on_press(on_press)
        .child(text(caption).font(NAV_LABEL).color(WHITE))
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

/// The command the play control sends for a recording state. The button and the keyboard's
/// Space both go through this, so they cannot disagree.
pub(crate) fn play_command(recording: RecordingState) -> SessionCommand {
    match recording {
        RecordingState::Started => SessionCommand::PauseRecording,
        RecordingState::Paused => SessionCommand::ResumeRecording,
        RecordingState::Stopped => SessionCommand::StartRecording,
    }
}

/// Start, pause and resume are one control whose command follows the service's recording
/// state. The UI holds no playback state of its own.
fn play_button(s: &State) -> El {
    let (glyph, label) = match s.session.recording {
        RecordingState::Started => (&icons::PAUSE, "Pause"),
        RecordingState::Paused => (&icons::PLAY, "Resume"),
        RecordingState::Stopped => (&icons::PLAY, "Start"),
    };
    let command = play_command(s.session.recording);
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

/// The two header indicators on the Home screen: a status dot and an uppercase label. The dot
/// is red only while a link is up, yellow while it is moving, and gray otherwise.
pub fn connection_switch_with_status(label: &'static str, status: DeviceStatus) -> El {
    let tint = crate::devices::status_color(status);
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
