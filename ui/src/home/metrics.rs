//! Text for the Home metric tiles.
//!
//! One rule: a value the service has not reported is `--`. There is no design
//! sample to fall back on, so a detached and an attached view both tell the truth.
//! The service owns the numbers; this module only formats them.

use crate::protocol::{Metrics, Target};
use crate::{State, clock};

/// The four small stats the PWA's kcalZStack cycles through, in order.
pub(super) const SMALL_STATS: [&str; 4] = ["POWER LAP", "POWER AVG", "KCAL", "GEAR"];

/// One live metric's tile text, or `--` when the service has no value.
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

pub(crate) fn power_3s_text(s: &State) -> String {
    metric(s, |m| m.power_3s_watts.map(|watts| watts.to_string()))
}

pub(crate) fn heart_rate_text(s: &State) -> String {
    metric(s, |m| m.heart_rate_bpm.map(|bpm| bpm.to_string()))
}

pub(crate) fn heart_rate_lap_text(s: &State) -> String {
    metric(s, |m| m.heart_rate_lap_avg_bpm.map(|bpm| bpm.to_string()))
}

pub(crate) fn heart_rate_avg_text(s: &State) -> String {
    metric(s, |m| m.heart_rate_avg_bpm.map(|bpm| bpm.to_string()))
}

pub(crate) fn heart_rate_max_text(s: &State) -> String {
    metric(s, |m| m.heart_rate_max_bpm.map(|bpm| bpm.to_string()))
}

pub(crate) fn cadence_text(s: &State) -> String {
    metric(s, |m| m.cadence_rpm.map(|rpm| rpm.to_string()))
}

pub(crate) fn cadence_lap_text(s: &State) -> String {
    metric(s, |m| m.cadence_lap_avg_rpm.map(|rpm| rpm.to_string()))
}

pub(crate) fn cadence_avg_text(s: &State) -> String {
    metric(s, |m| m.cadence_avg_rpm.map(|rpm| rpm.to_string()))
}

pub(crate) fn cadence_max_text(s: &State) -> String {
    metric(s, |m| m.cadence_max_rpm.map(|rpm| rpm.to_string()))
}

pub(crate) fn speed_text(s: &State) -> String {
    metric(s, |m| m.speed_kph.map(|kph| format!("{kph:.1}")))
}

pub(crate) fn distance_text(s: &State) -> String {
    metric(s, |m| m.distance_km.map(|km| format!("{km:.2}")))
}

pub(crate) fn slope_text(s: &State) -> String {
    metric(s, |m| m.slope_pct.map(|pct| format!("{pct:.1}")))
}

pub(crate) fn interval_text(s: &State) -> String {
    s.session
        .metrics
        .as_ref()
        .map(|m| clock(m.interval_s))
        .unwrap_or_else(|| "--".to_owned())
}

pub(crate) fn energy_text(s: &State) -> String {
    metric(s, |m| m.energy_kcal.map(|kcal| format!("{kcal:.0}")))
}

pub(crate) fn gear_text(s: &State) -> String {
    metric(s, |m| m.gear.map(|gear| gear.to_string()))
}

/// The active target in its own unit, or `--` before the rider sets one. Virtual
/// gear is a reported display value, not a trainer target, so it is not shown here.
pub(crate) fn target_text(s: &State) -> String {
    match s.session.control.target {
        Some(Target::Erg { watts }) => watts.to_string(),
        Some(Target::Resistance { level }) => level.to_string(),
        Some(Target::Sim { grade_pct }) => format!("{grade_pct:.1}"),
        Some(Target::VirtualGear { .. }) | None => "--".to_owned(),
    }
}

pub(crate) fn target_ftp_text(s: &State) -> String {
    metric(s, |m| {
        m.target_ftp_percent.map(|percent| format!("{percent:.0}%"))
    })
}

/// Advance the small-stats pager, wrapping after the last stat.
pub(crate) fn advance_small_stat(s: &mut State) {
    s.small_stat = (s.small_stat + 1) % SMALL_STATS.len();
}

/// The label and live value of the currently selected small stat.
pub(crate) fn small_stat(s: &State) -> (&'static str, String) {
    let index = s.small_stat % SMALL_STATS.len();
    (
        SMALL_STATS[index],
        match index {
            0 => metric(s, |m| m.power_lap_avg_watts.map(|watts| watts.to_string())),
            1 => metric(s, |m| m.power_avg_watts.map(|watts| watts.to_string())),
            2 => energy_text(s),
            _ => gear_text(s),
        },
    )
}
