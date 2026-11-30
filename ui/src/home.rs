//! Home screen: connection header, ten metric tiles, the empty instant graph, the workout
//! chart, the mode selector and the target stepper.
//!
//! Every value the protocol carries (elapsed time, target, device status, live metrics) comes
//! from the service snapshot. A metric the service has not reported shows `--` while attached;
//! detached renders keep the design's sample values so a headless scene is deterministic.
//! Interval time and lap power have no protocol field yet. Buttons queue [`SessionCommand`]s
//! through [`State::send`]; nothing here changes session state directly.

use crate::chart;
use crate::design::{
    BLACK, BORDER, CHROME, GRAPH_HEADING, GRAY, HEADER_LABEL, MODE, MODE_ACTIVE, STEPPER_BUTTON,
    STEPPER_VALUE, TILE_LABEL, TILE_VALUE, TILE_VALUE_SMALL, WHITE,
};
use crate::icons;
use crate::protocol::{ControlMode, DeviceRole, DeviceStatus, Metrics, SessionCommand, Target};
use crate::widgets;
use crate::{State, clock};
use rune::{Align, El, col, el, icon, row, text};

/// The ERG target used when the service has none (detached, or a sim/resistance target set).
const DEFAULT_WATTS: u16 = 180;
/// One stepper press.
const WATTS_STEP: u16 = 5;
/// The four small stats the PWA's kcalZStack cycles through, in order.
const SMALL_STATS: [(&str, &str); 4] = [
    ("POWER LAP", "190"),
    ("POWER AVG", "181"),
    ("KCAL", "425"),
    ("GEAR", "4"),
];

/// Big-tile z-stacks, mirroring the PWA. The first entry of each stack is the
/// live wire value; alternates have no wire field yet and render as --.
pub const POWER_STACK: [&str; 2] = ["POWER", "POWER 3S"];
pub const HEART_RATE_STACK: [&str; 4] = [
    "HEART RATE",
    "HEART RATE LAP",
    "HEART RATE AVG",
    "HEART RATE MAX",
];
pub const CADENCE_STACK: [&str; 4] = ["CADENCE", "CADENCE LAP", "CADENCE AVG", "CADENCE TARGET"];
pub const TARGET_STACK: [&str; 2] = ["TARGET", "TARGET FTP"];

pub fn view(s: &State) -> El {
    col()
        .w_full()
        .h_full()
        .child(header(s))
        .child(tiles(s).grow(2.5).min_h(0.0))
        .child(
            graph_card("Graph", el().w_full().grow(1.0))
                .grow(1.0)
                .min_h(0.0),
        )
        .child(
            graph_card("Dijon", chart::chart(420.0, 1.0, true))
                .grow(1.0)
                .min_h(0.0),
        )
        .child(targets(s))
        .child(widgets::bottom_bar(s))
}

fn header(s: &State) -> El {
    let command = match s.session.device.status {
        DeviceStatus::Connected | DeviceStatus::Connecting => SessionCommand::DisconnectDevice,
        DeviceStatus::Disconnected | DeviceStatus::Disconnecting => SessionCommand::ConnectDevice,
    };
    row()
        .w_full()
        .h(50.0)
        .fill(CHROME)
        .justify_evenly()
        .items_center()
        .child(
            widgets::connection_switch("CONTROLLABLE")
                .key("connect-controllable")
                .role("button")
                .label("Trainer connection")
                .focusable(true)
                .on_press(move |s: &mut State| s.send(command.clone())),
        )
        .child(
            widgets::connection_switch_with_state(
                "HRM",
                hrm_status(s) == Some(DeviceStatus::Connected),
            )
            .key("connect-hrm")
            .role("button")
            .label("Heart rate monitor connection")
            .focusable(true)
            .on_press(|s: &mut State| s.send(hrm_command(s)))
            // A space between the label and its status word; the row has no gap of its own.
            .child(
                text(hrm_status_text(s))
                    .font(HEADER_LABEL)
                    .color(GRAY)
                    .ml(6.0),
            ),
        )
}

/// The command the HRM switch sends. A live link for the role drops first, then the first
/// listed candidate connects, and an empty scan list asks the adapter again.
pub(crate) fn hrm_command(s: &State) -> SessionCommand {
    let live = s
        .session
        .device
        .devices
        .iter()
        .find(|slot| slot.role == DeviceRole::HeartRate)
        .filter(|slot| slot.status != DeviceStatus::Disconnected);
    if let Some(slot) = live {
        return SessionCommand::DisconnectDeviceById(slot.id.clone());
    }
    match s
        .devices
        .iter()
        .find(|info| info.role == DeviceRole::HeartRate)
    {
        Some(info) => SessionCommand::ConnectDeviceWithRole {
            id: info.id.clone(),
            role: DeviceRole::HeartRate,
        },
        None => SessionCommand::ScanDevices,
    }
}

/// The heart-rate link's status, when the service reports one for that role.
fn hrm_status(s: &State) -> Option<DeviceStatus> {
    s.session
        .device
        .devices
        .iter()
        .find(|slot| slot.role == DeviceRole::HeartRate)
        .map(|slot| slot.status)
}

/// The word beside the HRM switch. Only the service knows a link's status, so this reads the
/// snapshot rather than assuming what a press did.
pub(crate) fn hrm_status_text(s: &State) -> String {
    match hrm_status(s) {
        Some(DeviceStatus::Connected) => "CONNECTED".to_owned(),
        Some(DeviceStatus::Connecting) => "CONNECTING".to_owned(),
        _ => "--".to_owned(),
    }
}

fn tiles(s: &State) -> El {
    let attached = s.attached();
    let target = match target_watts(s) {
        Some(watts) => watts.to_string(),
        None => placeholder(attached, "181"),
    };
    col()
        .w_full()
        .h_full()
        .child(metric_row(&[
            stacked_tile(s, 0, &POWER_STACK, &power_text(s)),
            plain_tile("INTERVAL TIME", placeholder(attached, "05:48")),
            stacked_tile(s, 1, &HEART_RATE_STACK, &heart_rate_text(s)),
        ]))
        .child(metric_row(&[
            stacked_tile(s, 3, &TARGET_STACK, &target),
            plain_tile("ELAPSED TIME", clock(s.session.elapsed_s)),
            stacked_tile(s, 2, &CADENCE_STACK, &cadence_text(s)),
        ]))
        .child(small_row(&[
            ("SPEED", speed_text(s)),
            ("DISTANCE", distance_text(s)),
            ("SLOPE", slope_text(s)),
            (small_stat(s).0, placeholder(attached, small_stat(s).1)),
        ]))
        .child(switch_row(s))
}

/// A tile that cycles its z-stack when tapped. The first page keeps the live
/// value; later pages have no wire field and show --.
fn stacked_tile(
    s: &State,
    stack: usize,
    labels: &'static [&'static str],
    live: &str,
) -> (&'static str, El) {
    let index = s.tile_stack[stack] % labels.len();
    let value = if index == 0 {
        live.to_owned()
    } else {
        "--".to_owned()
    };
    (
        labels[index],
        col()
            .grow(1.0)
            .h_full()
            .items_center()
            .justify_center()
            .gap(4.0)
            .on_press(move |s: &mut State| advance_tile_stack(s, stack, labels.len()))
            .child(text(labels[index]).font(TILE_LABEL).color(WHITE))
            .child(text(value).font(TILE_VALUE).color(WHITE)),
    )
}

/// A tile with no z-stack: just a label and a value.
fn plain_tile(label: &'static str, value: String) -> (&'static str, El) {
    (
        label,
        col()
            .grow(1.0)
            .h_full()
            .items_center()
            .justify_center()
            .gap(4.0)
            .child(text(label).font(TILE_LABEL).color(WHITE))
            .child(text(value).font(TILE_VALUE).color(WHITE)),
    )
}
/// A metric the service reports, or a placeholder: the design's sample value while detached,
/// `--` while attached to a service that has no value yet.
fn placeholder(attached: bool, demo: &'static str) -> String {
    if attached {
        "--".to_owned()
    } else {
        demo.to_owned()
    }
}

/// A live metric's tile text. Detached keeps the design's sample value so a headless render is
/// deterministic; attached shows the service's value, or `--` when the service has none.
fn metric(s: &State, demo: &'static str, read: impl Fn(&Metrics) -> Option<String>) -> String {
    if !s.attached() {
        return demo.to_owned();
    }
    s.session
        .metrics
        .as_ref()
        .and_then(read)
        .unwrap_or_else(|| "--".to_owned())
}

pub(crate) fn power_text(s: &State) -> String {
    metric(s, "179", |m| m.power_watts.map(|watts| watts.to_string()))
}

pub(crate) fn heart_rate_text(s: &State) -> String {
    metric(s, "115", |m| m.heart_rate_bpm.map(|bpm| bpm.to_string()))
}

pub(crate) fn cadence_text(s: &State) -> String {
    metric(s, "82", |m| m.cadence_rpm.map(|rpm| rpm.to_string()))
}

pub(crate) fn speed_text(s: &State) -> String {
    metric(s, "18.8", |m| m.speed_kph.map(|kph| format!("{kph:.1}")))
}

pub(crate) fn distance_text(s: &State) -> String {
    metric(s, "13.78", |m| m.distance_km.map(|km| format!("{km:.2}")))
}

pub(crate) fn slope_text(s: &State) -> String {
    metric(s, "2.1", |m| m.slope_pct.map(|pct| format!("{pct:.1}")))
}

/// The ERG watts the rider asked for, when the active target is a power target.
fn target_watts(s: &State) -> Option<u16> {
    match s.session.control.target {
        Some(Target::Erg { watts }) => Some(watts),
        _ => None,
    }
}

fn metric_row(items: &[(&'static str, El)]) -> El {
    let mut r = row().w_full().grow(1.0).min_h(0.0);
    for (label, value) in items {
        r = r.child(
            col()
                .grow(1.0)
                .h_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(text(*label).font(TILE_LABEL).color(WHITE))
                .child(value.clone()),
        );
    }
    r
}

fn small_row(items: &[(&'static str, String)]) -> El {
    let mut r = row().w_full().grow(1.0).min_h(0.0);
    for (label, value) in items {
        r = r.child(
            col()
                .grow(1.0)
                .h_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(text(*label).font(TILE_LABEL).color(WHITE))
                .child(text(value.clone()).font(TILE_VALUE_SMALL).color(WHITE)),
        );
    }
    r
}

/// Advance one big-tile z-stack, wrapping after its last stat.
pub(crate) fn advance_tile_stack(s: &mut State, stack: usize, len: usize) {
    s.tile_stack[stack] = (s.tile_stack[stack] + 1) % len;
}

/// Advance the small-stats pager, wrapping after the last stat.
pub(crate) fn advance_small_stat(s: &mut State) {
    s.small_stat = (s.small_stat + 1) % SMALL_STATS.len();
}

/// The label and demo value of the currently selected small stat.
pub(crate) fn small_stat(s: &State) -> (&'static str, &'static str) {
    SMALL_STATS[s.small_stat % SMALL_STATS.len()]
}
fn switch_row(s: &State) -> El {
    let active = s.small_stat;
    let mut row_el = row().w_full().h(20.0).justify_center().items_center();
    for index in 0..SMALL_STATS.len() {
        let filled = index == active;
        row_el = row_el.child(
            row()
                .w(28.0)
                .h_full()
                .center()
                .on_press(|s: &mut State| advance_small_stat(s))
                .child(
                    el().size(10.0, 10.0)
                        .radius(5.0)
                        .fill(if filled { WHITE } else { BLACK })
                        .border(1.0, WHITE),
                ),
        );
    }
    row_el
}
fn graph_card(heading: &'static str, body: El) -> El {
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
