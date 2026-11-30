//! Settings screen: FTP/weight dials, unit switches and the BLE device cards.

use crate::State;
use crate::design::{
    BORDER, CARD_HEADER, DEVICE_LABEL, DEVICE_VALUE, GRAY, RED, SETTINGS_ACTION, SETTINGS_LABEL,
    SETTINGS_NUMBER, SETTINGS_SWITCH, WHITE, YELLOW,
};
use crate::icons;
use crate::protocol::{ServiceSync, SyncAuthState, SyncCommand, SyncService, SyncUploadState};
use crate::widgets;
use rune::{Color, El, ScrollSpec, col, el, icon, row, text};

struct Reading {
    column: usize,
    label: &'static str,
    value: &'static str,
    active: bool,
}

struct Device {
    title: &'static str,
    name: &'static str,
    name_active: bool,
    top: bool,
    readings: &'static [Reading],
}

const DEVICES: &[Device] = &[
    Device {
        title: "CONTROLLABLE",
        name: "TACX FLUX 46731",
        name_active: true,
        top: true,
        readings: &[
            Reading {
                column: 2,
                label: "Power",
                value: "94",
                active: true,
            },
            Reading {
                column: 3,
                label: "Cadence",
                value: "64",
                active: true,
            },
            Reading {
                column: 4,
                label: "Speed",
                value: "15.8",
                active: true,
            },
            Reading {
                column: 5,
                label: "Heart Rate",
                value: "115",
                active: false,
            },
        ],
    },
    Device {
        title: "POWER METER",
        name: "ASSIOMA 221",
        name_active: false,
        top: false,
        readings: &[
            Reading {
                column: 2,
                label: "Power",
                value: "96",
                active: false,
            },
            Reading {
                column: 3,
                label: "Cadence",
                value: "65",
                active: false,
            },
            Reading {
                column: 4,
                label: "Speed",
                value: "15.8",
                active: false,
            },
        ],
    },
    Device {
        title: "SPEED AND CADENCE",
        name: "TACX HRB 20483",
        name_active: false,
        top: false,
        readings: &[
            Reading {
                column: 3,
                label: "Cadence",
                value: "82",
                active: false,
            },
            Reading {
                column: 4,
                label: "Speed",
                value: "18.8",
                active: false,
            },
        ],
    },
    Device {
        title: "HRM",
        name: "TACX HRB 20483",
        name_active: false,
        top: false,
        readings: &[
            Reading {
                column: 3,
                label: "Cadence",
                value: "82",
                active: false,
            },
            Reading {
                column: 5,
                label: "Heart Rate",
                value: "115",
                active: true,
            },
        ],
    },
    Device {
        title: "MOXY",
        name: "MOXY 5",
        name_active: true,
        top: false,
        readings: &[
            Reading {
                column: 2,
                label: "SmO2",
                value: "62",
                active: true,
            },
            Reading {
                column: 3,
                label: "THb",
                value: "13.1",
                active: true,
            },
        ],
    },
];

pub fn view(s: &State) -> El {
    col()
        .w_full()
        .h_full()
        .child(
            page(s)
                .key("settings-scroll")
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default()),
        )
        .child(widgets::bottom_bar(s))
}

fn page(s: &State) -> El {
    let mut page = col()
        .w_full()
        .min_h(0.0)
        .child(widgets::top_tabs(&[
            ("SETTINGS", true, "settings-tab-settings"),
            ("PROFILE", false, "settings-tab-profile"),
        ]))
        .child(dials())
        .child(switches())
        .child(sync_card(s));
    for device in DEVICES {
        page = page.child(device_card(device));
    }
    page
}

fn dials() -> El {
    row()
        .w_full()
        .h(140.0)
        .justify_center()
        .items_center()
        .gap(90.0)
        .child(dial("FTP", "200", YELLOW))
        .child(dial("KG", "75", WHITE))
}

fn dial(label: &'static str, value: &'static str, tint: Color) -> El {
    col()
        .size(120.0, 120.0)
        .radius(60.0)
        .border(1.0, BORDER)
        .border_layout()
        .padding(5.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .center()
                .child(text(label).font(SETTINGS_LABEL).color(WHITE)),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .center()
                .child(text(value).font(SETTINGS_NUMBER).color(tint)),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .center()
                .child(text("SET").font(SETTINGS_ACTION).color(WHITE)),
        )
}

fn switches() -> El {
    row()
        .w_full()
        .h(40.0)
        .mb(10.0)
        .justify_center()
        .items_center()
        .gap(90.0)
        .child(
            row()
                .key("dock-mode")
                .w(120.0)
                .h_full()
                .center()
                .child(text("DOCK").font(SETTINGS_SWITCH).color(WHITE)),
        )
        .child(
            row()
                .key("measurement-unit")
                .w(120.0)
                .h_full()
                .center()
                .child(text("METRIC").font(SETTINGS_SWITCH).color(WHITE)),
        )
}

/// Cloud sync for both services. The service owns the state; a row only sends the command
/// its current state calls for.
fn sync_card(s: &State) -> El {
    col()
        .w_full()
        .border_sides([1.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .pt(2.0)
        .pb(8.0)
        .child(
            row()
                .w_full()
                .h(33.0)
                .center()
                .child(text("CLOUD SYNC").font(CARD_HEADER).color(WHITE)),
        )
        .child(sync_row(
            "sync-strava",
            "STRAVA",
            &s.sync().strava,
            SyncService::Strava,
        ))
        .child(sync_row(
            "sync-intervals",
            "INTERVALS.ICU",
            &s.sync().intervals_icu,
            SyncService::IntervalsIcu,
        ))
}

fn sync_row(
    key: &'static str,
    label: &'static str,
    slot: &ServiceSync,
    service: SyncService,
) -> El {
    let command = sync_command(slot, service);
    let action = match slot.auth {
        SyncAuthState::Connected | SyncAuthState::Connecting => "DISCONNECT",
        SyncAuthState::Disconnected | SyncAuthState::Failed => "CONNECT",
    };
    row()
        .key(key)
        .role("button")
        .label(format!("{label} sync"))
        .focusable(true)
        .w_full()
        .h(44.0)
        .pr(10.0)
        .on_press(move |s: &mut State| s.send_sync(command.clone()))
        .child(
            col()
                .grow(2.0)
                .h_full()
                .pl(10.0)
                .justify_center()
                .child(text(label).font(DEVICE_LABEL).color(WHITE))
                .child(text(sync_status(slot)).font(DEVICE_VALUE).color(GRAY)),
        )
        .child(
            row()
                .w(100.0)
                .h_full()
                .center()
                .child(text(action).font(DEVICE_VALUE).color(WHITE)),
        )
}

/// The command a row sends. Connecting is cancellable, so it offers disconnect too.
pub(crate) fn sync_command(slot: &ServiceSync, service: SyncService) -> SyncCommand {
    match slot.auth {
        SyncAuthState::Connected | SyncAuthState::Connecting => SyncCommand::Disconnect { service },
        SyncAuthState::Disconnected | SyncAuthState::Failed => SyncCommand::Connect { service },
    }
}

/// The account label, then the last upload outcome. No token can reach this string: the wire
/// snapshot carries neither.
fn sync_status(slot: &ServiceSync) -> String {
    let base = match slot.auth {
        SyncAuthState::Connected => slot
            .account
            .clone()
            .unwrap_or_else(|| "CONNECTED".to_owned()),
        SyncAuthState::Connecting => "CONNECTING".to_owned(),
        SyncAuthState::Failed => "FAILED".to_owned(),
        SyncAuthState::Disconnected => "--".to_owned(),
    };
    match slot.upload {
        SyncUploadState::Loading => format!("{base}  UPLOADING"),
        SyncUploadState::Success => format!("{base}  UPLOADED"),
        SyncUploadState::Fail => format!("{base}  UPLOAD FAILED"),
        SyncUploadState::None => base,
    }
}

fn device_card(device: &Device) -> El {
    let sides = if device.top {
        [1.0, 0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0, 0.0]
    };
    col()
        .w_full()
        .border_sides(sides, BORDER)
        .border_layout()
        .pt(2.0)
        .pb(8.0)
        .child(
            row()
                .w_full()
                .h(33.0)
                .center()
                .child(text(device.title).font(CARD_HEADER).color(WHITE)),
        )
        .child(device_body(device))
}

fn device_body(device: &Device) -> El {
    row()
        .w_full()
        .h(74.0)
        .pr(10.0)
        .child(
            col()
                .w(50.0)
                .h_full()
                .items_center()
                .child(icon(&icons::BLUETOOTH, 27.0).color(WHITE))
                .child(el().size(10.0, 10.0).radius(5.0).fill(RED).mt(9.0)),
        )
        .child(name_cell(device))
        .child(reading_cell(device, 2, 1.0))
        .child(reading_cell(device, 3, 1.1))
        .child(reading_cell(device, 4, 1.0))
        .child(reading_cell(device, 5, 1.0))
}

fn name_cell(device: &Device) -> El {
    let tint = if device.name_active { WHITE } else { GRAY };
    col()
        .grow(2.0)
        .h_full()
        .child(text("Name").font(DEVICE_LABEL).color(tint))
        .child(text(device.name).font(DEVICE_VALUE).color(tint).pt(4.0))
}

fn reading_cell(device: &Device, column: usize, weight: f32) -> El {
    match device.readings.iter().find(|r| r.column == column) {
        Some(reading) => {
            let tint = if reading.active { WHITE } else { GRAY };
            col()
                .grow(weight)
                .h_full()
                .child(text(reading.label).font(DEVICE_LABEL).color(tint))
                .child(
                    text(reading.value)
                        .font(DEVICE_VALUE)
                        .color(tint)
                        .pt(4.0)
                        .pb(5.0),
                )
                .child(
                    row()
                        .w_full()
                        .pt(8.0)
                        .justify_center()
                        .child(widgets::toggle(reading.active, tint)),
                )
        }
        None => el().grow(weight),
    }
}
