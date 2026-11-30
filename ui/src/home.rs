//! Home screen: truthful connection header, ten metric tiles, the instant graph, the workout
//! chart, the mode selector and the target stepper.
//!
//! Every value the protocol carries comes from the service snapshot. A metric the service has
//! not reported shows -- whether or not a service is attached; a detached Home never paints a
//! sample ride. Buttons queue SessionCommands through State::send; nothing here changes session
//! state directly.

use crate::chart;
use crate::design::{
    BLACK, CHROME, GRAY, HEADER_LABEL, RED, TILE_LABEL, TILE_VALUE, TILE_VALUE_SMALL, WHITE,
    YELLOW, ZONE_BLUE, ZONE_GRAY, ZONE_ORANGE, ZONE_RED,
};
use crate::protocol::{
    DeviceRole, DeviceStatus, Metrics, RpcError, SettingsPatch, Target, TileSelection,
};
use crate::widgets;
use crate::{State, clock, units};
use rune::{Color, El, col, el, row, text};

/// The ERG target used when the service has none (detached, or a sim/resistance target set).
const DEFAULT_WATTS: u16 = 180;
/// One stepper press.
const WATTS_STEP: u16 = 5;
/// The four small stats the PWA's kcalZStack cycles through, in order.
const SMALL_STATS: [&str; 4] = ["POWER LAP", "POWER AVG", "KCAL", "GEAR"];

/// Big-tile z-stacks, mirroring the PWA. The first entry of each stack is the live wire value;
/// alternates keep their own labels and show -- when no field exists.
pub const POWER_STACK: [&str; 2] = ["POWER", "POWER 3S"];
pub const HEART_RATE_STACK: [&str; 4] = [
    "HEART RATE",
    "HEART RATE LAP",
    "HEART RATE AVG",
    "HEART RATE MAX",
];
pub const CADENCE_STACK: [&str; 4] = ["CADENCE", "CADENCE LAP", "CADENCE AVG", "CADENCE TARGET"];
pub const TARGET_STACK: [&str; 2] = ["TARGET", "TARGET FTP"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stack {
    Power = 0,
    HeartRate = 1,
    Cadence = 2,
    Target = 3,
}

mod targets;

pub fn view(s: &State) -> El {
    col()
        .w_full()
        .h_full()
        .child(header(s))
        .child(status_strip(s))
        .child(tiles(s).grow(2.5).min_h(0.0))
        .child(
            targets::graph_card("Graph", el().w_full().grow(1.0))
                .grow(1.0)
                .min_h(0.0),
        )
        .child(
            targets::graph_card("Dijon", chart::chart(420.0, 1.0, true))
                .grow(1.0)
                .min_h(0.0),
        )
        .child(targets::view(s))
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
        Some(DeviceStatus::Disconnecting) => "DISCONNECTING".to_owned(),
        _ => "--".to_owned(),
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
    if let Some(error) = s.last_error() {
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

fn tiles(s: &State) -> El {
    let units = s.session.settings.units;
    let power_values = vec![power_text(s), "--".to_owned()];
    let heart_values = vec![
        heart_rate_text(s),
        "--".to_owned(),
        "--".to_owned(),
        "--".to_owned(),
    ];
    let cadence_values = vec![
        cadence_text(s),
        "--".to_owned(),
        "--".to_owned(),
        "--".to_owned(),
    ];
    let target_values = vec![target_text(s), target_ftp_text(s)];
    col()
        .w_full()
        .h_full()
        .child(metric_row(&[
            stacked_tile(s, Stack::Power, &POWER_STACK, power_values, power_tint(s)),
            plain_tile("INTERVAL TIME", "--".to_owned()),
            stacked_tile(s, Stack::HeartRate, &HEART_RATE_STACK, heart_values, WHITE),
        ]))
        .child(metric_row(&[
            stacked_tile(s, Stack::Target, &TARGET_STACK, target_values, WHITE),
            plain_tile("ELAPSED TIME", clock(s.session.elapsed_s)),
            stacked_tile(s, Stack::Cadence, &CADENCE_STACK, cadence_values, WHITE),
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
            (small_stat_label(s).to_owned(), small_value(s)),
        ]))
        .child(switch_row(s))
}

/// A tile that cycles its z-stack when tapped. The selected index is persisted in the settings
/// document, so the next process opens on the same stat.
fn stacked_tile(
    s: &State,
    stack: Stack,
    labels: &'static [&'static str],
    values: Vec<String>,
    tint: Color,
) -> (&'static str, El) {
    let index = tile_index(s, stack) % labels.len();
    let value = values
        .get(index)
        .cloned()
        .unwrap_or_else(|| "--".to_owned());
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
            .child(text(value).font(TILE_VALUE).color(tint)),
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

/// A live metric's tile text. No service value and no sensor both read --.
fn metric(s: &State, read: impl Fn(&Metrics) -> Option<String>) -> String {
    s.session
        .metrics
        .as_ref()
        .and_then(read)
        .unwrap_or_else(|| "--".to_owned())
}

pub(crate) fn power_text(s: &State) -> String {
    metric(s, |m| m.power_watts.map(|watts| watts.to_string()))
}

pub(crate) fn heart_rate_text(s: &State) -> String {
    metric(s, |m| m.heart_rate_bpm.map(|bpm| bpm.to_string()))
}

pub(crate) fn cadence_text(s: &State) -> String {
    metric(s, |m| m.cadence_rpm.map(|rpm| rpm.to_string()))
}

pub(crate) fn speed_text(s: &State) -> String {
    let units = s.session.settings.units;
    metric(s, |m| m.speed_kph.map(|kph| units::speed(kph, units)))
}

pub(crate) fn distance_text(s: &State) -> String {
    let units = s.session.settings.units;
    metric(s, |m| m.distance_km.map(|km| units::distance(km, units)))
}

pub(crate) fn slope_text(s: &State) -> String {
    metric(s, |m| m.slope_pct.map(|pct| format!("{pct:.1}")))
}

fn target_text(s: &State) -> String {
    target_watts(s)
        .map(|watts| watts.to_string())
        .unwrap_or_else(|| "--".to_owned())
}

/// The rider's target as a percentage of the document's FTP, for the TARGET FTP tile.
pub(crate) fn target_ftp_text(s: &State) -> String {
    let ftp = s.session.settings.ftp_watts;
    match target_watts(s) {
        Some(watts) if ftp > 0 => format!("{:.0}%", f64::from(watts) / f64::from(ftp) * 100.0),
        _ => "--".to_owned(),
    }
}

/// The ERG watts the rider asked for, when the active target is a power target.
fn target_watts(s: &State) -> Option<u16> {
    match s.session.control.target {
        Some(Target::Erg { watts }) => Some(watts),
        _ => None,
    }
}

/// The power zone thresholds from the rider's FTP, used only for the tile's tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PowerZone {
    None,
    Recovery,
    Endurance,
    Tempo,
    Threshold,
    Vo2Max,
    Anaerobic,
}

pub(crate) fn power_zone(power: Option<i32>, ftp: u16) -> PowerZone {
    let (Some(power), true) = (power, ftp > 0) else {
        return PowerZone::None;
    };
    let percent = f64::from(power) / f64::from(ftp) * 100.0;
    match percent {
        p if p < 55.0 => PowerZone::Recovery,
        p if p < 76.0 => PowerZone::Endurance,
        p if p < 91.0 => PowerZone::Tempo,
        p if p < 106.0 => PowerZone::Threshold,
        p if p < 121.0 => PowerZone::Vo2Max,
        _ => PowerZone::Anaerobic,
    }
}

fn power_tint(s: &State) -> Color {
    zone_color(power_zone(
        s.session
            .metrics
            .as_ref()
            .and_then(|metrics| metrics.power_watts),
        s.session.settings.ftp_watts,
    ))
}

fn zone_color(zone: PowerZone) -> Color {
    match zone {
        PowerZone::None | PowerZone::Recovery => ZONE_GRAY,
        PowerZone::Endurance => ZONE_BLUE,
        PowerZone::Tempo => ZONE_ORANGE,
        PowerZone::Threshold => YELLOW,
        PowerZone::Vo2Max => RED,
        PowerZone::Anaerobic => ZONE_RED,
    }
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

fn tile_index(s: &State, stack: Stack) -> usize {
    let tiles = s.session.settings.tiles;
    match stack {
        Stack::Power => usize::from(tiles.power),
        Stack::HeartRate => usize::from(tiles.heart_rate),
        Stack::Cadence => usize::from(tiles.cadence),
        Stack::Target => usize::from(tiles.target),
    }
}

/// Advance one big-tile z-stack and persist the new selection.
pub(crate) fn advance_tile_stack(s: &mut State, stack: Stack, len: usize) {
    let mut tiles = s.session.settings.tiles;
    let index = match stack {
        Stack::Power => &mut tiles.power,
        Stack::HeartRate => &mut tiles.heart_rate,
        Stack::Cadence => &mut tiles.cadence,
        Stack::Target => &mut tiles.target,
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

/// Advance the small-stats pager and persist the selection.
pub(crate) fn advance_small_stat(s: &mut State) {
    let mut tiles: TileSelection = s.session.settings.tiles;
    tiles.small_stat = ((tiles.small_stat as usize + 1) % SMALL_STATS.len()) as u8;
    crate::settings::patch_settings(
        s,
        SettingsPatch {
            tiles: Some(tiles),
            ..SettingsPatch::default()
        },
    );
}

/// The label of the currently selected small stat.
pub(crate) fn small_stat_label(s: &State) -> &'static str {
    SMALL_STATS[s.session.settings.tiles.small_stat as usize % SMALL_STATS.len()]
}

/// The selected small stat's value. Only virtual gear has a wire field today.
fn small_value(s: &State) -> String {
    match (
        s.session.settings.tiles.small_stat as usize % SMALL_STATS.len(),
        s.session.control.target,
    ) {
        (3, Some(Target::VirtualGear { gear })) => gear.to_string(),
        _ => "--".to_owned(),
    }
}

fn switch_row(s: &State) -> El {
    let active = s.session.settings.tiles.small_stat as usize % SMALL_STATS.len();
    let mut row_el = row().w_full().h(20.0).justify_center().items_center();
    for (index, stat) in SMALL_STATS.iter().enumerate() {
        let filled = index == active;
        row_el = row_el.child(
            row()
                .key(format!("small-stat-{index}"))
                .role("button")
                .label(format!("Show {stat}"))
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

#[cfg(test)]
mod tests;
