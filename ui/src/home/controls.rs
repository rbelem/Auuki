//! The Home mode selector, target stepper and mode lock.
//!
//! A mode cell restores the rider's last target for that mode, the stepper edits
//! only the active target's unit, and the lock blocks mode changes without blocking
//! an amount change. Virtual gear is never a trainer control here.

use crate::design::{
    BLACK, BORDER, CHROME, GRAY, MODE, MODE_ACTIVE, STEPPER_BUTTON, STEPPER_VALUE, WHITE,
};
use crate::icons;
use crate::protocol::{ControlMode, SessionCommand, Target};
use crate::{DEFAULT_WATTS, State, TargetMemory};
use rune::{Align, El, Key, KeyEvent, col, icon, row, text};

use super::metrics::target_text;

/// One stepper press in ERG mode.
const WATTS_STEP: u16 = 5;
/// The PWA's power target ceiling.
const MAX_WATTS: u16 = 4000;
/// One stepper press in resistance mode. The wire level is a whole percent.
const RESISTANCE_STEP: u8 = 1;
const MAX_RESISTANCE: u8 = 100;
/// One stepper press in slope mode: half a percent, the same step the controller
/// mapping uses (service/src/controls.rs) and the PWA's slope target.
const SLOPE_STEP_PCT: f32 = 0.5;
const MIN_SLOPE_PCT: f32 = -40.0;
const MAX_SLOPE_PCT: f32 = 40.0;

pub(super) fn view(s: &State) -> El {
    col()
        .w_full()
        .h(98.0)
        .pt(8.0)
        .gap(8.0)
        .items_center()
        .child(mode_row(s))
        .child(stepper(s))
        .child(lock_button(s))
}

fn mode_row(s: &State) -> El {
    let active = s.session.control.mode();
    row()
        .w(300.0)
        .h(30.0)
        .child(mode_cell(
            "mode-erg",
            "ERG",
            active == Some(ControlMode::Erg),
            ControlMode::Erg,
        ))
        .child(mode_cell(
            "mode-resistance",
            "RESISTANCE",
            active == Some(ControlMode::Resistance),
            ControlMode::Resistance,
        ))
        .child(mode_cell(
            "mode-slope",
            "SLOPE",
            active == Some(ControlMode::Sim),
            ControlMode::Sim,
        ))
}

fn mode_cell(key: &'static str, label: &'static str, active: bool, mode: ControlMode) -> El {
    let (font, tint) = if active {
        (MODE_ACTIVE, WHITE)
    } else {
        (MODE, GRAY)
    };
    row()
        .key(key)
        .role("tab")
        .label(label)
        .focusable(true)
        .grow(1.0)
        .h_full()
        .center()
        .on_press(move |s: &mut State| request_mode(s, mode))
        .child(text(label).font(font).color(tint).align(Align::Center))
}

/// The target a mode cell restores: the rider's last value for that mode.
pub(crate) fn mode_target(memory: TargetMemory, mode: ControlMode) -> Option<Target> {
    match mode {
        ControlMode::Erg => Some(Target::Erg {
            watts: memory.erg_watts,
        }),
        ControlMode::Resistance => Some(Target::Resistance {
            level: memory.resistance_level,
        }),
        ControlMode::Sim => Some(Target::Sim {
            grade_pct: memory.slope_pct,
        }),
        // Virtual gear is not a mode the rider selects here.
        ControlMode::VirtualGear => None,
    }
}

/// Select a mode unless the lock is on. The service enforces the same rule, so a
/// controller cannot bypass the rider's lock.
pub(crate) fn request_mode(s: &mut State, mode: ControlMode) {
    if s.session.control.locked {
        return;
    }
    if let Some(target) = mode_target(s.target_memory, mode) {
        s.request_target(target);
    }
}

/// Step the active target in its own unit. It never changes the mode; with no
/// target, the first press starts ERG at the design default.
pub(crate) fn stepped_target(target: Option<Target>, up: bool) -> Option<Target> {
    match target {
        Some(Target::Erg { watts }) => Some(Target::Erg {
            watts: step_watts(watts, up),
        }),
        Some(Target::Resistance { level }) => Some(Target::Resistance {
            level: step_resistance(level, up),
        }),
        Some(Target::Sim { grade_pct }) => Some(Target::Sim {
            grade_pct: step_slope(grade_pct, up),
        }),
        // Virtual gear is a display value, not a stepper target.
        Some(Target::VirtualGear { .. }) => None,
        None => Some(Target::Erg {
            watts: DEFAULT_WATTS,
        }),
    }
}

/// Apply one stepper press. The lock blocks starting a first mode but still allows
/// the rider to adjust an active target.
pub(crate) fn request_step(s: &mut State, up: bool) {
    if s.session.control.locked && s.session.control.target.is_none() {
        return;
    }
    if let Some(target) = stepped_target(s.session.control.target, up) {
        s.request_target(target);
    }
}

fn step_watts(watts: u16, up: bool) -> u16 {
    if up {
        watts.saturating_add(WATTS_STEP).min(MAX_WATTS)
    } else {
        watts.saturating_sub(WATTS_STEP)
    }
}

fn step_resistance(level: u8, up: bool) -> u8 {
    if up {
        level.saturating_add(RESISTANCE_STEP).min(MAX_RESISTANCE)
    } else {
        level.saturating_sub(RESISTANCE_STEP)
    }
}

fn step_slope(grade_pct: f32, up: bool) -> f32 {
    let next = if up {
        grade_pct + SLOPE_STEP_PCT
    } else {
        grade_pct - SLOPE_STEP_PCT
    };
    next.clamp(MIN_SLOPE_PCT, MAX_SLOPE_PCT)
}

fn stepper(s: &State) -> El {
    row()
        .w(300.0)
        .h(30.0)
        .child(step_button("target-dec", "Decrease target", "-", false))
        .child(
            row()
                .key("target-value")
                .w(120.0)
                .h(30.0)
                .fill(WHITE)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .child(text(target_text(s)).font(STEPPER_VALUE).color(BLACK)),
        )
        .child(step_button("target-inc", "Increase target", "+", true))
}

fn step_button(key: &'static str, label: &'static str, glyph: &'static str, up: bool) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .w(90.0)
        .h(30.0)
        .radius(3.0)
        .fill(CHROME)
        .border(1.0, BORDER)
        .border_layout()
        .center()
        .on_press(move |s: &mut State| request_step(s, up))
        .child(text(glyph).font(STEPPER_BUTTON).color(WHITE))
}

/// The mode lock. It is a switch with a dynamic label; Enter and Space toggle it,
/// and a pointer or an AT activation uses the same handler.
fn lock_button(s: &State) -> El {
    let locked = s.session.control.locked;
    let (glyph, label) = if locked {
        (&icons::LOCK_CLOSED, "Unlock mode controls")
    } else {
        (&icons::LOCK_OPEN, "Lock mode controls")
    };
    row()
        .key("target-lock")
        .role("switch")
        .label(label)
        .checked(locked)
        .focusable(true)
        .size(24.0, 24.0)
        .absolute(360.0, 8.0)
        .center()
        .on_press(toggle_lock)
        .on_key(|s: &mut State, event: &KeyEvent, _tx| match &event.key {
            Key::Enter => {
                toggle_lock(s);
                true
            }
            Key::Text(text) if text.as_str() == " " => {
                toggle_lock(s);
                true
            }
            _ => false,
        })
        .child(icon(glyph, 24.0).color(WHITE))
}

/// Toggle the service-owned lock. The desired state is sent, not a toggle, so a
/// retry cannot flip it twice.
pub(crate) fn toggle_lock(s: &mut State) {
    s.send(SessionCommand::SetControlLock {
        locked: !s.session.control.locked,
    });
}
