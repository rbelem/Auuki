//! The mode selector, target stepper and the two graph cards at the bottom of Home.

use crate::State;
use crate::design::{
    BLACK, BORDER, CHROME, GRAPH_HEADING, GRAY, MODE, MODE_ACTIVE, STEPPER_BUTTON, STEPPER_VALUE,
    WHITE,
};
use crate::icons;
use crate::protocol::{ControlMode, SessionCommand, Target};
use rune::{Align, El, col, icon, row, text};

use super::{DEFAULT_WATTS, WATTS_STEP, target_watts};

pub(super) fn view(s: &State) -> El {
    targets(s)
}

pub(super) fn graph_card(heading: &'static str, body: El) -> El {
    col()
        .w_full()
        .h_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER)
        .border_layout()
        .child(
            row()
                .w_full()
                .h(14.0)
                .center()
                .child(text(heading).font(GRAPH_HEADING).color(WHITE)),
        )
        .child(col().w_full().grow(1.0).min_h(0.0).child(body))
}

fn targets(s: &State) -> El {
    col()
        .w_full()
        .h(98.0)
        .pt(8.0)
        .gap(8.0)
        .items_center()
        .child(mode_row(s))
        .child(stepper(s))
        .child(
            icon(&icons::LOCK_OPEN, 24.0)
                .absolute(360.0, 8.0)
                .color(WHITE),
        )
}

fn mode_row(s: &State) -> El {
    let active = s.session.control.mode().unwrap_or(ControlMode::Erg);
    let watts = target_watts(s).unwrap_or(DEFAULT_WATTS);
    row()
        .w(300.0)
        .h(30.0)
        .child(mode_cell(
            "mode-erg",
            "ERG",
            active == ControlMode::Erg,
            SessionCommand::SetTarget(Target::Erg { watts }),
        ))
        .child(mode_cell(
            "mode-resistance",
            "RESISTANCE",
            active == ControlMode::Resistance,
            SessionCommand::SetTarget(Target::Resistance { level: 0 }),
        ))
        .child(mode_cell(
            "mode-slope",
            "SLOPE",
            active == ControlMode::Sim,
            SessionCommand::SetTarget(Target::Sim { grade_pct: 0.0 }),
        ))
}

fn mode_cell(key: &'static str, label: &'static str, active: bool, command: SessionCommand) -> El {
    let (font, tint) = if active {
        (MODE_ACTIVE, WHITE)
    } else {
        (MODE, GRAY)
    };
    row()
        .key(key)
        .role("tab")
        .label(label)
        .grow(1.0)
        .h_full()
        .center()
        .on_press(move |s: &mut State| s.send(command.clone()))
        .child(text(label).font(font).color(tint).align(Align::Center))
}

fn stepper(s: &State) -> El {
    let watts = target_watts(s).unwrap_or(DEFAULT_WATTS);
    row()
        .w(300.0)
        .h(30.0)
        .child(
            row()
                .key("target-dec")
                .role("button")
                .label("Decrease target")
                .focusable(true)
                .w(90.0)
                .h(30.0)
                .radius(3.0)
                .fill(CHROME)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press(move |s: &mut State| {
                    let next = target_watts(s)
                        .unwrap_or(DEFAULT_WATTS)
                        .saturating_sub(WATTS_STEP);
                    s.send(SessionCommand::SetTarget(Target::Erg { watts: next }));
                })
                .child(text("-").font(STEPPER_BUTTON).color(WHITE)),
        )
        .child(
            row()
                .key("target-value")
                .w(120.0)
                .h(30.0)
                .fill(WHITE)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .child(text(watts.to_string()).font(STEPPER_VALUE).color(BLACK)),
        )
        .child(
            row()
                .key("target-inc")
                .role("button")
                .label("Increase target")
                .focusable(true)
                .w(90.0)
                .h(30.0)
                .radius(3.0)
                .fill(CHROME)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press(move |s: &mut State| {
                    let next = target_watts(s)
                        .unwrap_or(DEFAULT_WATTS)
                        .saturating_add(WATTS_STEP);
                    s.send(SessionCommand::SetTarget(Target::Erg { watts: next }));
                })
                .child(text("+").font(STEPPER_BUTTON).color(WHITE)),
        )
}
