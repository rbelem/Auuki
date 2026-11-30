//! Home screen: connection header, ten metric tiles, the empty instant graph, the workout
//! chart, the mode selector and the target stepper.
//!
//! Every value the protocol carries (elapsed time, target, device status, live metrics) comes
//! from the service snapshot. A metric the service has not reported shows `--`; nothing here
//! invents a demo number, so a detached and an attached view are both truthful. The mode
//! selector is neutral until the rider sets a target, the stepper changes only the active
//! target's unit, and the lock blocks mode changes without blocking a target change.
//! Buttons queue [`SessionCommand`]s through [`State::send`]; nothing here changes session
//! state directly.

use crate::chart;
use crate::design::{
    BLACK, BORDER, CHROME, GRAPH_HEADING, GRAY, HEADER_LABEL, TILE_LABEL, TILE_VALUE,
    TILE_VALUE_SMALL, WHITE,
};
use crate::protocol::{DeviceRole, DeviceStatus, SessionCommand};
use crate::widgets;
use crate::{State, clock};
use rune::{El, col, el, row, text};

pub(crate) mod controls;
pub(crate) mod metrics;

use metrics::{
    advance_small_stat, cadence_avg_text, cadence_lap_text, cadence_max_text, cadence_text,
    distance_text, heart_rate_avg_text, heart_rate_lap_text, heart_rate_max_text, heart_rate_text,
    interval_text, power_3s_text, power_text, slope_text, small_stat, speed_text, target_ftp_text,
    target_text,
};

/// Big-tile z-stacks, mirroring the PWA. Every page now has a wire value.
pub const POWER_STACK: [&str; 2] = ["POWER", "POWER 3S"];
pub const HEART_RATE_STACK: [&str; 4] = [
    "HEART RATE",
    "HEART RATE LAP",
    "HEART RATE AVG",
    "HEART RATE MAX",
];
pub const CADENCE_STACK: [&str; 4] = ["CADENCE", "CADENCE LAP", "CADENCE AVG", "CADENCE MAX"];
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
        .child(controls::view(s))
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
    col()
        .w_full()
        .h_full()
        .child(metric_row(&[
            stacked_tile(s, 0, &POWER_STACK, &[power_text(s), power_3s_text(s)]),
            plain_tile("INTERVAL TIME", interval_text(s)),
            stacked_tile(
                s,
                1,
                &HEART_RATE_STACK,
                &[
                    heart_rate_text(s),
                    heart_rate_lap_text(s),
                    heart_rate_avg_text(s),
                    heart_rate_max_text(s),
                ],
            ),
        ]))
        .child(metric_row(&[
            stacked_tile(s, 3, &TARGET_STACK, &[target_text(s), target_ftp_text(s)]),
            plain_tile("ELAPSED TIME", clock(s.session.elapsed_s)),
            stacked_tile(
                s,
                2,
                &CADENCE_STACK,
                &[
                    cadence_text(s),
                    cadence_lap_text(s),
                    cadence_avg_text(s),
                    cadence_max_text(s),
                ],
            ),
        ]))
        .child(small_row(&[
            ("SPEED", speed_text(s)),
            ("DISTANCE", distance_text(s)),
            ("SLOPE", slope_text(s)),
            small_stat(s),
        ]))
        .child(switch_row(s))
}

/// A tile that cycles its z-stack when tapped. Every page reads its own wire value.
fn stacked_tile(
    s: &State,
    stack: usize,
    labels: &'static [&'static str],
    values: &[String],
) -> (&'static str, El) {
    debug_assert_eq!(labels.len(), values.len());
    let index = s.tile_stack[stack] % labels.len();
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
            .child(text(values[index].clone()).font(TILE_VALUE).color(WHITE)),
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

fn metric_row(items: &[(&'static str, El)]) -> El {
    let mut r = row().w_full().grow(1.0).min_h(0.0);
    for (_label, tile) in items {
        r = r.child(tile.clone());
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

fn switch_row(s: &State) -> El {
    let active = s.small_stat;
    let mut row_el = row().w_full().h(20.0).justify_center().items_center();
    for index in 0..metrics::SMALL_STATS.len() {
        let filled = index == active;
        let label = format!("Show {}", metrics::SMALL_STATS[index]);
        row_el = row_el.child(
            row()
                .key(format!("small-stat-{index}"))
                .role("button")
                .label(label)
                .focusable(true)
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
