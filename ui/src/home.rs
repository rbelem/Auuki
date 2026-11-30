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
    BLACK, BORDER, CHROME, GRAPH_HEADING, GRAY, HEADER_LABEL, RED, TILE_LABEL, TILE_VALUE,
    TILE_VALUE_SMALL, WHITE, YELLOW,
};
use crate::protocol::{
    DeviceRole, DeviceStatus, RpcError, SessionCommand, SettingsPatch, TileSelection,
};
use crate::units;
use crate::widgets;
use crate::{State, clock};
use rune::{Color, El, col, el, row, text};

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
        .child(status_strip(s))
        .child(course_bar(s))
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
    let trainer = s.session.device.status;
    row()
        .w_full()
        .h(50.0)
        .fill(CHROME)
        .justify_evenly()
        .items_center()
        .child(
            widgets::connection_switch_with_status("CONTROLLABLE", trainer)
                .key("connect-controllable")
                .role("button")
                .label("Trainer connection")
                .focusable(true)
                .on_press(|s: &mut State| s.open_chooser(Some(DeviceRole::Controllable)))
                .child(text(trainer_word(s)).font(HEADER_LABEL).color(GRAY).ml(6.0)),
        )
        .child(
            widgets::connection_switch_with_status(
                "HRM",
                hrm_status(s).unwrap_or(DeviceStatus::Disconnected),
            )
            .key("connect-hrm")
            .role("button")
            .label("Heart rate monitor connection")
            .focusable(true)
            .on_press(|s: &mut State| s.open_chooser(Some(DeviceRole::HeartRate)))
            // A space between the label and its status word; the row has no gap of its own.
            .child(
                text(hrm_status_text(s))
                    .font(HEADER_LABEL)
                    .color(GRAY)
                    .ml(6.0),
            ),
        )
}

/// The trainer's own word: the advertised name once it is up, otherwise the link status.
pub(crate) fn trainer_word(s: &State) -> String {
    match s.session.device.status {
        DeviceStatus::Connected => s
            .session
            .device
            .name
            .clone()
            .unwrap_or_else(|| "CONNECTED".to_owned()),
        status => crate::devices::status_label(status).to_owned(),
    }
}

/// A one-line state strip. Attached, detached, resyncing and error each read differently, and
/// every non-live state offers a retry.
fn status_strip(s: &State) -> El {
    let (label, tint, retry) = status_state(s);
    let mut strip = row()
        .key("status-strip")
        .role("status")
        .label(label.clone())
        .w_full()
        .h(22.0)
        .fill(CHROME)
        .items_center()
        .justify_center()
        .child(text(label).font(HEADER_LABEL).color(tint));
    if retry {
        strip = strip.child(
            row()
                .key("status-retry")
                .role("button")
                .label("Retry connection")
                .focusable(true)
                .px(8.0)
                .h_full()
                .center()
                .on_press(|s: &mut State| s.retry())
                .child(text("RETRY").font(HEADER_LABEL).color(WHITE)),
        );
    }
    strip
}

fn status_state(s: &State) -> (String, Color, bool) {
    if let Some(error) = &s.service_error {
        (format!("SERVICE: {error}"), RED, false)
    } else if let Some(error) = s.last_error() {
        (format!("SERVICE ERROR: {}", error_label(error)), RED, true)
    } else if s.needs_resync() {
        ("OUT OF SYNC - RESYNCING".to_owned(), YELLOW, true)
    } else if !s.attached() {
        ("NO SERVICE - NOT ATTACHED".to_owned(), GRAY, true)
    } else {
        ("LIVE - SERVICE ATTACHED".to_owned(), GRAY, false)
    }
}

fn error_label(error: &RpcError) -> &'static str {
    match error {
        RpcError::Disconnected => "DISCONNECTED",
        RpcError::Io { .. } => "CONNECTION FAILED",
        RpcError::FrameTooLarge { .. } | RpcError::MalformedJson { .. } => "PROTOCOL ERROR",
        RpcError::NotAttached => "NOT ATTACHED",
        RpcError::Unauthorized => "UNAUTHORIZED",
    }
}

/// The heart-rate link's status, when the service reports one for that role.
/// The course row: the loaded route's name and progress, with a host picker to
/// load one and a clear action once one is loaded. It is always present so the
/// rider can find the picker before any course exists.
fn course_bar(s: &State) -> El {
    let loaded = s.session.course.name.is_some();
    let mut bar = row()
        .key("course-bar")
        .w_full()
        .h(22.0)
        .fill(CHROME)
        .items_center()
        .justify_center()
        .gap(8.0)
        .child(text("COURSE").font(HEADER_LABEL).color(GRAY))
        .child(
            text(crate::course::label(&s.session.course))
                .font(HEADER_LABEL)
                .color(WHITE),
        )
        .child(
            row()
                .key("course-load")
                .role("button")
                .label("Load FIT course")
                .focusable(true)
                .px(8.0)
                .h_full()
                .center()
                .on_press_tx(crate::course::request_load)
                .child(text("LOAD").font(HEADER_LABEL).color(WHITE)),
        );
    if loaded {
        bar = bar.child(
            row()
                .key("course-clear")
                .role("button")
                .label("Clear course")
                .focusable(true)
                .px(8.0)
                .h_full()
                .center()
                .on_press(|s: &mut State| s.send(SessionCommand::ClearCourse))
                .child(text("CLEAR").font(HEADER_LABEL).color(WHITE)),
        );
    }
    bar
}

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
    let units = s.session.settings.units;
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
            (
                format!("SPEED {}", units::speed_label(units)),
                speed_text(s),
            ),
            (
                format!("DISTANCE {}", units::distance_label(units)),
                distance_text(s),
            ),
            ("SLOPE".to_owned(), slope_text(s)),
            (small_stat(s).0.to_owned(), small_stat(s).1),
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
    let index = tile_index(s, stack) % labels.len();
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

fn small_row(items: &[(String, String)]) -> El {
    let mut r = row().w_full().grow(1.0).min_h(0.0);
    for (label, value) in items {
        r = r.child(
            col()
                .grow(1.0)
                .h_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(text(label.clone()).font(TILE_LABEL).color(WHITE))
                .child(text(value.clone()).font(TILE_VALUE_SMALL).color(WHITE)),
        );
    }
    r
}

/// The selected page of one big-tile z-stack, from the persisted settings document.
fn tile_index(s: &State, stack: usize) -> usize {
    let tiles = s.session.settings.tiles;
    match stack {
        0 => usize::from(tiles.power),
        1 => usize::from(tiles.heart_rate),
        2 => usize::from(tiles.cadence),
        _ => usize::from(tiles.target),
    }
}

/// Advance one big-tile z-stack and persist the new selection.
pub(crate) fn advance_tile_stack(s: &mut State, stack: usize, len: usize) {
    let mut tiles: TileSelection = s.session.settings.tiles;
    let index = match stack {
        0 => &mut tiles.power,
        1 => &mut tiles.heart_rate,
        2 => &mut tiles.cadence,
        _ => &mut tiles.target,
    };
    *index = ((*index as usize + 1) % len) as u8;
    crate::settings::patch_settings(
        s,
        SettingsPatch {
            tiles: Some(tiles),
            ..SettingsPatch::default()
        },
    );
}

fn switch_row(s: &State) -> El {
    let active = s.session.settings.tiles.small_stat as usize % metrics::SMALL_STATS.len();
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
                .on_press(move |s: &mut State| advance_small_stat(s, index))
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
