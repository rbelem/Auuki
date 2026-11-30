//! Settings screen: editable FTP/weight dials, unit, theme, volume and auto switches, and the
//! live device cards with their chooser.

use crate::State;
use crate::design::{
    BORDER, GRAY, SETTINGS_ACTION, SETTINGS_LABEL, SETTINGS_NUMBER, SETTINGS_SWITCH, WHITE, YELLOW,
};
use crate::devices;
use crate::protocol::SettingsPatch;
use crate::units;
use crate::widgets;
use rune::{El, ScrollSpec, col, row, text};

/// The two editable dials. A draft holds the value until SET sends it, so the dial can be
/// adjusted without a service round trip per step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialKind {
    Ftp,
    Weight,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SettingsDraft {
    pub ftp_watts: u16,
    pub weight_centi_kg: u32,
    pub dirty: bool,
}

impl Default for SettingsDraft {
    fn default() -> Self {
        let settings = crate::protocol::Settings::default();
        Self {
            ftp_watts: settings.ftp_watts,
            weight_centi_kg: (settings.weight_kg * 100.0).round() as u32,
            dirty: false,
        }
    }
}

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
    col()
        .w_full()
        .min_h(0.0)
        .child(widgets::top_tabs(&[(
            "SETTINGS",
            true,
            "settings-tab-settings",
        )]))
        .child(dials(s))
        .child(switches(s))
        .child(auto_row(s))
        .child(devices::panel(s))
}

fn dials(s: &State) -> El {
    let units = s.session.settings.units;
    row()
        .w_full()
        .h(140.0)
        .justify_center()
        .items_center()
        .gap(90.0)
        .child(dial(
            DialKind::Ftp,
            "FTP",
            s.settings_draft.ftp_watts.to_string(),
            "W",
            YELLOW,
        ))
        .child(dial(
            DialKind::Weight,
            units::weight_label(units),
            units::weight(s.settings_draft.weight_centi_kg as f64 / 100.0, units),
            units::weight_label(units),
            WHITE,
        ))
}

fn dial(
    kind: DialKind,
    label: &'static str,
    value: String,
    unit: &'static str,
    tint: rune::Color,
) -> El {
    let key = match kind {
        DialKind::Ftp => "ftp",
        DialKind::Weight => "weight",
    };
    col()
        .key(format!("settings-{key}-dial"))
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
                .items_center()
                .justify_center()
                .child(
                    row()
                        .key(format!("settings-{key}-dec"))
                        .role("button")
                        .label(format!("Decrease {label}"))
                        .focusable(true)
                        .w(20.0)
                        .h(30.0)
                        .center()
                        .on_press(move |s: &mut State| adjust_draft(s, kind, -1))
                        .child(text("-").font(SETTINGS_ACTION).color(WHITE)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .items_center()
                        .child(text(value).font(SETTINGS_NUMBER).color(tint))
                        .child(text(unit).font(SETTINGS_LABEL).color(GRAY)),
                )
                .child(
                    row()
                        .key(format!("settings-{key}-inc"))
                        .role("button")
                        .label(format!("Increase {label}"))
                        .focusable(true)
                        .w(20.0)
                        .h(30.0)
                        .center()
                        .on_press(move |s: &mut State| adjust_draft(s, kind, 1))
                        .child(text("+").font(SETTINGS_ACTION).color(WHITE)),
                ),
        )
        .child(
            row()
                .key(format!("settings-{key}-set"))
                .role("button")
                .label(format!("Set {label}"))
                .focusable(true)
                .w_full()
                .grow(1.0)
                .center()
                .on_press(move |s: &mut State| commit_draft(s))
                .child(text("SET").font(SETTINGS_ACTION).color(WHITE)),
        )
}

fn switches(s: &State) -> El {
    let settings = &s.session.settings;
    row()
        .w_full()
        .h(44.0)
        .mb(6.0)
        .justify_center()
        .items_center()
        .gap(20.0)
        .child(switch_cell(
            "measurement-unit",
            "UNITS",
            settings.units.label(),
            move |s: &mut State| {
                let units = s.session.settings.units.toggled();
                patch(
                    s,
                    SettingsPatch {
                        units: Some(units),
                        ..SettingsPatch::default()
                    },
                );
            },
        ))
        .child(switch_cell(
            "theme",
            "THEME",
            settings.theme.label(),
            move |s: &mut State| {
                let theme = s.session.settings.theme.toggled();
                patch(
                    s,
                    SettingsPatch {
                        theme: Some(theme),
                        ..SettingsPatch::default()
                    },
                );
            },
        ))
        .child(switch_cell(
            "volume",
            "VOLUME",
            volume_label(settings.volume),
            move |s: &mut State| {
                let volume = next_volume(s.session.settings.volume);
                patch(
                    s,
                    SettingsPatch {
                        volume: Some(volume),
                        ..SettingsPatch::default()
                    },
                );
            },
        ))
}

fn switch_cell(
    key: &'static str,
    label: &'static str,
    value: &'static str,
    f: impl Fn(&mut State) + 'static,
) -> El {
    col()
        .key(key)
        .role("button")
        .label(format!("{label} {value}"))
        .focusable(true)
        .w(90.0)
        .h_full()
        .center()
        .on_press(f)
        .child(text(label).font(SETTINGS_SWITCH).color(GRAY))
        .child(text(value).font(SETTINGS_SWITCH).color(WHITE).pt(3.0))
}

fn volume_label(volume: u8) -> &'static str {
    match volume {
        0 => "MUTED",
        1..=25 => "25",
        26..=50 => "50",
        51..=75 => "75",
        _ => "100",
    }
}

fn next_volume(volume: u8) -> u8 {
    match volume {
        0 => 25,
        1..=25 => 50,
        26..=50 => 75,
        51..=75 => 100,
        _ => 0,
    }
}

fn auto_row(s: &State) -> El {
    let settings = &s.session.settings;
    row()
        .w_full()
        .h(40.0)
        .mb(10.0)
        .justify_center()
        .items_center()
        .gap(40.0)
        .child(auto_cell("auto-start", "AUTO START", settings.auto_start))
        .child(auto_cell("auto-pause", "AUTO PAUSE", settings.auto_pause))
}

fn auto_cell(key: &'static str, label: &'static str, on: bool) -> El {
    let word = if on { "ON" } else { "OFF" };
    row()
        .key(key)
        .role("switch")
        .label(format!("{label} {word}"))
        .focusable(true)
        .w(140.0)
        .h_full()
        .items_center()
        .justify_center()
        .on_press(move |s: &mut State| {
            let next = match key {
                "auto-start" => !s.session.settings.auto_start,
                _ => !s.session.settings.auto_pause,
            };
            let patch = if key == "auto-start" {
                SettingsPatch {
                    auto_start: Some(next),
                    ..SettingsPatch::default()
                }
            } else {
                SettingsPatch {
                    auto_pause: Some(next),
                    ..SettingsPatch::default()
                }
            };
            patch_settings(s, patch);
        })
        .child(
            text(format!("{label} {word}"))
                .font(SETTINGS_SWITCH)
                .color(WHITE),
        )
}

fn patch(s: &mut State, patch: SettingsPatch) {
    patch_settings(s, patch);
}

pub(crate) fn patch_settings(s: &mut State, patch: SettingsPatch) {
    let next = patch.apply(&s.session.settings);
    if next.validate().is_err() || next == s.session.settings {
        return;
    }
    s.session.settings = next;
    sync_draft(s);
    s.send(crate::protocol::SessionCommand::UpdateSettings(patch));
}

pub(crate) fn adjust_draft(s: &mut State, kind: DialKind, direction: i32) {
    s.settings_draft.dirty = true;
    match kind {
        DialKind::Ftp => {
            let step = 5i32 * direction;
            s.settings_draft.ftp_watts = (i32::from(s.settings_draft.ftp_watts) + step)
                .clamp(0, i32::from(crate::protocol::FTP_MAX_WATTS))
                as u16;
        }
        DialKind::Weight => {
            let units = s.session.settings.units;
            let step = (units::weight_step(units) * 100.0).round() as i32 * direction;
            s.settings_draft.weight_centi_kg =
                (s.settings_draft.weight_centi_kg as i32 + step).clamp(2000, 30000) as u32;
        }
    }
}

pub(crate) fn commit_draft(s: &mut State) {
    let patch = SettingsPatch {
        ftp_watts: Some(s.settings_draft.ftp_watts),
        weight_kg: Some(s.settings_draft.weight_centi_kg as f64 / 100.0),
        ..SettingsPatch::default()
    };
    s.settings_draft.dirty = false;
    patch_settings(s, patch);
    sync_draft(s);
}

pub(crate) fn sync_draft(s: &mut State) {
    if s.settings_draft.dirty {
        return;
    }
    s.settings_draft.ftp_watts = s.session.settings.ftp_watts;
    s.settings_draft.weight_centi_kg = (s.session.settings.weight_kg * 100.0).round() as u32;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Units;

    #[test]
    fn the_volume_control_cycles_through_its_five_values() {
        let mut volume = 0;
        for expected in [25u8, 50, 75, 100, 0] {
            volume = next_volume(volume);
            assert_eq!(volume, expected);
        }
        assert_eq!(volume_label(0), "MUTED");
    }

    #[test]
    fn a_ui_patch_updates_the_snapshot_and_queues_the_command() {
        let mut s = State::default();
        patch_settings(
            &mut s,
            SettingsPatch {
                units: Some(Units::Imperial),
                ..SettingsPatch::default()
            },
        );
        assert_eq!(s.session.settings.units, Units::Imperial);
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                crate::protocol::SessionCommand::UpdateSettings(SettingsPatch {
                    units: Some(Units::Imperial),
                    ..SettingsPatch::default()
                })
            )]
        );
    }

    #[test]
    fn a_draft_weight_step_follows_the_selected_units() {
        let mut s = State::default();
        let start = s.settings_draft.weight_centi_kg;
        adjust_draft(&mut s, DialKind::Weight, 1);
        assert_eq!(s.settings_draft.weight_centi_kg, start + 50);
        s.session.settings.units = Units::Imperial;
        adjust_draft(&mut s, DialKind::Weight, 1);
        assert_eq!(
            s.settings_draft.weight_centi_kg,
            start + 95,
            "one pound is 45 hundredths of a kilogram"
        );
    }
}
