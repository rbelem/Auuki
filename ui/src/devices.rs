//! Device cards, the scan result list and the chooser. One card per live role link; no
//! invented device or reading. A disconnected role has no card, only a scan result to choose.

use crate::State;
use crate::design::{
    BORDER, CARD_HEADER, DEVICE_LABEL, DEVICE_VALUE, GRAY, RED, SETTINGS_ACTION, WHITE, YELLOW,
};
use crate::icons;
use crate::protocol::{DeviceInfo, DeviceRole, DeviceSlot, DeviceStatus, Metrics, SessionCommand};
use crate::units;
use crate::widgets;
use rune::{Color, El, col, el, icon, row, text};

/// What the rider asked the chooser to show. Closed is the ordinary settings page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Chooser {
    #[default]
    Closed,
    All,
    Role(DeviceRole),
}

impl Chooser {
    fn role(self) -> Option<DeviceRole> {
        match self {
            Self::Closed | Self::All => None,
            Self::Role(role) => Some(role),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Closed => "DEVICES",
            Self::All => "CHOOSE A DEVICE",
            Self::Role(role) => role.label(),
        }
    }
}

/// The whole device section: heading, scan control, the open chooser, then live cards.
pub(crate) fn panel(s: &State) -> El {
    let mut page = col().w_full().child(heading(s)).child(cards(s));
    if s.chooser != Chooser::Closed {
        page = page.child(chooser(s));
    }
    if s.session.device.devices.is_empty() && s.chooser == Chooser::Closed {
        page = page.child(empty());
    }
    page
}

fn heading(_s: &State) -> El {
    row()
        .w_full()
        .h(36.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], BORDER)
        .border_layout()
        .items_center()
        .pl(12.0)
        .pr(12.0)
        .child(text("DEVICES").font(CARD_HEADER).color(WHITE))
        .child(el().grow(1.0))
        .child(
            row()
                .key("device-scan")
                .role("button")
                .label("Scan for devices")
                .focusable(true)
                .h_full()
                .center()
                .on_press(|s: &mut State| s.scan_devices())
                .child(text("SCAN").font(SETTINGS_ACTION).color(WHITE)),
        )
}

fn empty() -> El {
    row()
        .w_full()
        .h(48.0)
        .center()
        .child(text("NO DEVICES CONNECTED").font(DEVICE_LABEL).color(GRAY))
}

fn chooser(s: &State) -> El {
    let role = s.chooser.role();
    let mut body = col()
        .w_full()
        .pt(6.0)
        .pb(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(
            row()
                .w_full()
                .h(28.0)
                .items_center()
                .pl(12.0)
                .pr(12.0)
                .child(text(s.chooser.title()).font(CARD_HEADER).color(WHITE))
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("device-chooser-close")
                        .role("button")
                        .label("Close device chooser")
                        .focusable(true)
                        .h_full()
                        .center()
                        .on_press(|s: &mut State| s.close_chooser())
                        .child(text("CLOSE").font(SETTINGS_ACTION).color(GRAY)),
                ),
        );

    let candidates: Vec<&DeviceInfo> = s
        .devices
        .iter()
        .filter(|info| role.is_none_or(|wanted| info.role == wanted))
        .collect();
    if s.scanning {
        body = body.child(message("SCANNING...", YELLOW));
    } else if candidates.is_empty() {
        body = body.child(message("NO DEVICES FOUND", GRAY));
    } else {
        for info in candidates {
            body = body.child(choice(s, info));
        }
    }
    body
}

fn message(value: &'static str, tint: Color) -> El {
    row()
        .w_full()
        .h(32.0)
        .items_center()
        .pl(12.0)
        .child(text(value).font(DEVICE_LABEL).color(tint))
}

fn choice(s: &State, info: &DeviceInfo) -> El {
    let live = s
        .session
        .device
        .devices
        .iter()
        .find(|slot| slot.role == info.role);
    let connected = live
        .map(|slot| slot.status == DeviceStatus::Connected)
        .unwrap_or(false);
    let id = info.id.clone();
    let role = info.role;
    row()
        .key(format!("device-choice-{}", info.id))
        .role("button")
        .label(format!("Connect {}", info.name))
        .focusable(true)
        .w_full()
        .h(40.0)
        .pl(12.0)
        .pr(12.0)
        .items_center()
        .on_press(move |s: &mut State| choose(s, &id, role))
        .child(
            col()
                .grow(1.0)
                .h_full()
                .child(
                    text(info.name.clone())
                        .font(DEVICE_VALUE)
                        .color(if connected { WHITE } else { GRAY })
                        .pt(3.0),
                )
                .child(text(info.role.label()).font(DEVICE_LABEL).color(GRAY)),
        )
        .child(widgets::toggle(
            connected,
            if connected { WHITE } else { GRAY },
        ))
}

/// Connect the chosen id for its role, or drop the live link for that role when it is up.
fn choose(s: &mut State, id: &str, role: DeviceRole) {
    match s
        .session
        .device
        .devices
        .iter()
        .find(|slot| slot.role == role && slot.status != DeviceStatus::Disconnected)
    {
        Some(slot) => {
            let live = slot.id.clone();
            s.send(SessionCommand::DisconnectDeviceById(live));
        }
        None => s.send(SessionCommand::ConnectDeviceWithRole {
            id: id.to_owned(),
            role,
        }),
    }
}

fn cards(s: &State) -> El {
    let mut page = col().w_full();
    for slot in &s.session.device.devices {
        page = page.child(card(s, slot));
    }
    page
}

fn card(s: &State, slot: &DeviceSlot) -> El {
    col()
        .key(format!("device-card-{}", role_key(slot.role)))
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .pt(2.0)
        .pb(8.0)
        .child(
            row()
                .w_full()
                .h(33.0)
                .center()
                .child(text(slot.role.label()).font(CARD_HEADER).color(WHITE)),
        )
        .child(body(s, slot))
}

fn body(s: &State, slot: &DeviceSlot) -> El {
    let key = role_key(slot.role);
    let tint = status_color(slot.status);
    let mut row_el = row()
        .w_full()
        .h(74.0)
        .pr(10.0)
        .child(
            col()
                .w(50.0)
                .h_full()
                .items_center()
                .child(icon(&icons::BLUETOOTH, 27.0).color(WHITE))
                .child(
                    el().key(format!("device-{key}-status"))
                        .role("status")
                        .label(status_label(slot.status))
                        .size(10.0, 10.0)
                        .radius(5.0)
                        .fill(tint)
                        .mt(9.0),
                ),
        )
        .child(name_cell(slot));
    for (label, value) in slot_readings(slot.role, s.session.metrics.as_ref(), s) {
        row_el = row_el.child(reading_cell(label, value));
    }
    row_el.child(link_toggle(slot))
}

fn name_cell(slot: &DeviceSlot) -> El {
    col()
        .grow(2.0)
        .h_full()
        .child(text("Name").font(DEVICE_LABEL).color(GRAY))
        .child(
            text(
                slot.name
                    .clone()
                    .unwrap_or_else(|| status_word(slot.status)),
            )
            .font(DEVICE_VALUE)
            .color(WHITE)
            .pt(4.0),
        )
}

fn reading_cell(label: &'static str, value: String) -> El {
    col()
        .grow(1.0)
        .h_full()
        .child(text(label).font(DEVICE_LABEL).color(GRAY))
        .child(text(value).font(DEVICE_VALUE).color(WHITE).pt(4.0).pb(5.0))
}

fn link_toggle(slot: &DeviceSlot) -> El {
    let connected = slot.status == DeviceStatus::Connected;
    let key = role_key(slot.role);
    let id = slot.id.clone();
    let role = slot.role;
    col()
        .w(40.0)
        .h_full()
        .items_center()
        .justify_center()
        .child(
            row()
                .key(format!("device-{key}-toggle"))
                .role("switch")
                .label(format!("{} link", slot.role.label()))
                .focusable(true)
                .on_press(move |s: &mut State| {
                    match s.session.device.devices.iter().find(|live| live.id == id) {
                        Some(live) => s.send(SessionCommand::DisconnectDeviceById(live.id.clone())),
                        None => s.open_chooser(Some(role)),
                    }
                })
                .child(widgets::toggle(
                    connected,
                    if connected { WHITE } else { GRAY },
                )),
        )
}

/// The readings the role actually owns. A role with no value supplied omits the cell instead of
/// drawing a zero; a role with no metric at all draws none.
fn slot_readings(
    role: DeviceRole,
    metrics: Option<&Metrics>,
    s: &State,
) -> Vec<(&'static str, String)> {
    let Some(metrics) = metrics else {
        return Vec::new();
    };
    let units = s.session.settings.units;
    let mut readings = Vec::new();
    match role {
        DeviceRole::Controllable => {
            push(
                &mut readings,
                "Power",
                metrics.power_watts.map(|v| v.to_string()),
            );
            push(
                &mut readings,
                "Cadence",
                metrics.cadence_rpm.map(|v| v.to_string()),
            );
            push(
                &mut readings,
                "Speed",
                metrics.speed_kph.map(|v| units::speed(v, units)),
            );
            push(
                &mut readings,
                "Heart Rate",
                metrics.heart_rate_bpm.map(|v| v.to_string()),
            );
        }
        DeviceRole::PowerMeter => {
            push(
                &mut readings,
                "Power",
                metrics.power_watts.map(|v| v.to_string()),
            );
            push(
                &mut readings,
                "Cadence",
                metrics.cadence_rpm.map(|v| v.to_string()),
            );
        }
        DeviceRole::SpeedCadence => {
            push(
                &mut readings,
                "Cadence",
                metrics.cadence_rpm.map(|v| v.to_string()),
            );
            push(
                &mut readings,
                "Speed",
                metrics.speed_kph.map(|v| units::speed(v, units)),
            );
        }
        DeviceRole::HeartRate => push(
            &mut readings,
            "Heart Rate",
            metrics.heart_rate_bpm.map(|v| v.to_string()),
        ),
        DeviceRole::SmO2 => {
            push(
                &mut readings,
                "SmO2",
                metrics.smo2_percent.map(|v| format!("{v:.1}")),
            );
            push(
                &mut readings,
                "THb",
                metrics.total_hemoglobin_gdl.map(|v| format!("{v:.2}")),
            );
        }
        DeviceRole::CoreTemp => {
            push(
                &mut readings,
                "Core",
                metrics.core_temp_c.map(|v| format!("{v:.2}")),
            );
            push(
                &mut readings,
                "Skin",
                metrics.skin_temp_c.map(|v| format!("{v:.2}")),
            );
        }
        DeviceRole::OpenBikeControl | DeviceRole::RaceController | DeviceRole::Generic => {}
    }
    readings
}

fn push(readings: &mut Vec<(&'static str, String)>, label: &'static str, value: Option<String>) {
    if let Some(value) = value {
        readings.push((label, value));
    }
}

pub(crate) fn status_color(status: DeviceStatus) -> Color {
    match status {
        DeviceStatus::Connected => RED,
        DeviceStatus::Connecting | DeviceStatus::Disconnecting => YELLOW,
        DeviceStatus::Disconnected => GRAY,
    }
}

pub(crate) fn status_label(status: DeviceStatus) -> &'static str {
    match status {
        DeviceStatus::Connected => "CONNECTED",
        DeviceStatus::Connecting => "CONNECTING",
        DeviceStatus::Disconnecting => "DISCONNECTING",
        DeviceStatus::Disconnected => "DISCONNECTED",
    }
}

fn status_word(status: DeviceStatus) -> String {
    status_label(status).to_owned()
}

impl State {
    /// Show the chooser and ask the adapter again. A role from Home narrows the list; no role
    /// lists every candidate.
    pub(crate) fn open_chooser(&mut self, role: Option<DeviceRole>) {
        self.chooser = role.map(Chooser::Role).unwrap_or(Chooser::All);
        self.screen = crate::Screen::Settings;
        self.scanning = true;
        self.send(SessionCommand::ScanDevices);
    }

    pub(crate) fn scan_devices(&mut self) {
        self.chooser = Chooser::All;
        self.scanning = true;
        self.send(SessionCommand::ScanDevices);
    }

    pub(crate) fn close_chooser(&mut self) {
        self.chooser = Chooser::Closed;
        self.scanning = false;
    }
}

fn role_key(role: DeviceRole) -> &'static str {
    match role {
        DeviceRole::Controllable => "controllable",
        DeviceRole::SpeedCadence => "speed-cadence",
        DeviceRole::PowerMeter => "power-meter",
        DeviceRole::HeartRate => "heart-rate",
        DeviceRole::SmO2 => "moxy",
        DeviceRole::CoreTemp => "core-temp",
        DeviceRole::OpenBikeControl => "open-bike",
        DeviceRole::RaceController => "race-controller",
        DeviceRole::Generic => "sensor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{DeviceState, ServiceEvent, ServiceEventBody, SessionSnapshot};

    fn state_with(role: DeviceRole, metrics: Metrics) -> State {
        let mut s = State::default();
        s.apply(ServiceEvent {
            seq: auuki_protocol::Seq(1),
            body: ServiceEventBody::Snapshot(SessionSnapshot {
                device: DeviceState {
                    status: DeviceStatus::Disconnected,
                    name: None,
                    devices: vec![DeviceSlot {
                        id: "AA:01".to_owned(),
                        role,
                        status: DeviceStatus::Connected,
                        name: Some("REAL DEVICE".to_owned()),
                    }],
                },
                metrics: Some(metrics),
                ..SessionSnapshot::default()
            }),
        });
        s
    }

    #[test]
    fn a_role_only_lists_the_readings_it_owns() {
        let metrics = Metrics {
            power_watts: Some(201),
            heart_rate_bpm: Some(151),
            smo2_percent: Some(53.3),
            total_hemoglobin_gdl: Some(12.16),
            core_temp_c: Some(38.12),
            skin_temp_c: None,
            ..Metrics::default()
        };
        let smo2 = state_with(DeviceRole::SmO2, metrics);
        let labels: Vec<_> = slot_readings(DeviceRole::SmO2, smo2.session.metrics.as_ref(), &smo2)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        assert_eq!(labels, vec!["SmO2", "THb"]);

        let core = state_with(DeviceRole::CoreTemp, metrics);
        let labels: Vec<_> =
            slot_readings(DeviceRole::CoreTemp, core.session.metrics.as_ref(), &core)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
        assert_eq!(labels, vec!["Core"], "absent skin is omitted, not zero");
    }

    #[test]
    fn choosing_a_listed_device_connects_by_role_and_id() {
        let mut s = State::default();
        choose(&mut s, "AA:02", DeviceRole::HeartRate);
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::ConnectDeviceWithRole {
                    id: "AA:02".to_owned(),
                    role: DeviceRole::HeartRate,
                }
            )]
        );
    }

    #[test]
    fn choosing_a_role_that_is_live_disconnects_that_link() {
        let mut s = State::default();
        s.session.device.devices = vec![DeviceSlot {
            id: "AA:02".to_owned(),
            role: DeviceRole::HeartRate,
            status: DeviceStatus::Connected,
            name: Some("POLAR H10".to_owned()),
        }];
        choose(&mut s, "AA:02", DeviceRole::HeartRate);
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::DisconnectDeviceById("AA:02".to_owned())
            )]
        );
    }

    #[test]
    fn a_connecting_status_has_its_own_word_and_colour() {
        assert_eq!(status_label(DeviceStatus::Connecting), "CONNECTING");
        assert_eq!(status_label(DeviceStatus::Disconnected), "DISCONNECTED");
        assert_ne!(
            status_color(DeviceStatus::Connected),
            status_color(DeviceStatus::Connecting)
        );
    }
}
