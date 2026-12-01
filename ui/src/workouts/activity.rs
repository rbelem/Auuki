//! ACTIVITIES and the RIDE REPORT: the recorded-ride history on the wire.
//!
//! A row expands in place to its report (summary, laps, power zones, export and delete).
//! The RIDE REPORT tab draws the same report for the expanded ride, so opening a row and
//! switching tabs show one consistent set of numbers.

use rune::{El, Tx, col, el, row, text};

use crate::State;
use crate::design::{
    BORDER, GRAY, PLANNED_MESSAGE, RED, SECTION_HEADING, WHITE, WORKOUT_DESCRIPTION,
    WORKOUT_DURATION, WORKOUT_NAME, WORKOUT_TYPE, YELLOW, ZONE_BLUE, ZONE_GRAY, ZONE_ORANGE,
    ZONE_RED,
};
use crate::protocol::{ActivitySummary, LapSummary, POWER_ZONE_COUNT, SessionCommand};

/// The ACTIVITIES list under its section header.
pub(super) fn list(s: &State) -> El {
    let history = &s.session.history;
    let mut page = col().w_full();
    if let Some(error) = &history.error {
        page = page.child(error_row(error));
    }
    if history.activities.is_empty() {
        if history.error.is_none() {
            page = page.child(super::empty_state(
                "NO ACTIVITIES",
                "Finish a ride to build your history.",
            ));
        }
        return page;
    }
    for activity in &history.activities {
        page = page.child(activity_row(s, activity));
    }
    page
}

/// The RIDE REPORT tab, for the ride the rider opened.
pub(super) fn report(s: &State) -> El {
    let activity = s
        .workouts
        .report
        .as_deref()
        .and_then(|id| s.session.history.activities.iter().find(|row| row.id == id));
    let body = match activity {
        Some(activity) => report_body(activity),
        None => super::empty_state(
            "NO RIDE REPORT YET",
            "Open a ride in ACTIVITIES to build its report.",
        ),
    };
    col()
        .w_full()
        .child(super::section_header("RIDE REPORT"))
        .child(body)
}

/// Keep the expanded/report selection honest when the service publishes a new history.
pub(crate) fn sync_history(s: &mut State) {
    let ids: Vec<String> = s
        .session
        .history
        .activities
        .iter()
        .map(|activity| activity.id.clone())
        .collect();
    if s.workouts
        .expanded_activity
        .as_ref()
        .is_some_and(|id| !ids.contains(id))
    {
        s.workouts.expanded_activity = None;
    }
    if s.workouts
        .report
        .as_ref()
        .is_some_and(|id| !ids.contains(id))
    {
        s.workouts.report = None;
    }
}

/// Open a row: expand it and point the report tab at it. Tapping it again collapses it.
pub(super) fn select(s: &mut State, id: &str) {
    if s.workouts.expanded_activity.as_deref() == Some(id) {
        s.workouts.expanded_activity = None;
    } else {
        s.workouts.expanded_activity = Some(id.to_owned());
    }
    s.workouts.report = Some(id.to_owned());
}

fn activity_row(s: &State, activity: &ActivitySummary) -> El {
    let expanded = s.workouts.expanded_activity.as_deref() == Some(activity.id.as_str());
    let id = activity.id.clone();
    let mut row = col().w_full().child(
        row()
            .key(format!("activity-{}", activity.id))
            .role("button")
            .label(format!("Open activity {}", activity.name))
            .focusable(true)
            .w_full()
            .h(64.0)
            .items_center()
            .pl(10.0)
            .pr(10.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
            .border_layout()
            .on_press(move |s: &mut State| select(s, &id))
            .child(
                // One line for the name, one for the numbers: on a 360-point phone the
                // name and three fixed columns do not fit side by side.
                col()
                    .w_full()
                    .h_full()
                    .justify_center()
                    .gap(3.0)
                    .child(text(activity.name.clone()).font(WORKOUT_NAME).color(WHITE))
                    .child(
                        row()
                            .w_full()
                            .gap(18.0)
                            .child(
                                text(crate::clock(activity.duration_s))
                                    .font(WORKOUT_DURATION)
                                    .color(GRAY),
                            )
                            .child(
                                text(distance_text(activity.distance_m))
                                    .font(WORKOUT_DURATION)
                                    .color(GRAY),
                            )
                            .child(
                                text(watts(activity.average_power_watts))
                                    .font(WORKOUT_DURATION)
                                    .color(GRAY),
                            ),
                    ),
            ),
    );
    if expanded {
        row = row.child(report_body(activity));
    }
    row
}

fn report_body(activity: &ActivitySummary) -> El {
    col()
        .w_full()
        .pb(6.0)
        .child(stat("STARTED", activity.started_at.clone()))
        .child(stat(
            "DURATION",
            format!(
                "{} ({})",
                crate::clock(activity.duration_s),
                seconds(activity.duration_s)
            ),
        ))
        .child(stat("DISTANCE", distance_text(activity.distance_m)))
        .child(stat("AVG POWER", watts(activity.average_power_watts)))
        .child(stat("MAX POWER", watts(activity.max_power_watts)))
        .child(stat("AVG HR", bpm(activity.average_heart_rate_bpm)))
        .child(stat("MAX HR", bpm(activity.max_heart_rate_bpm)))
        .child(super::section_header("LAPS"))
        .child(lap_rows(activity))
        .child(super::section_header("POWER ZONES"))
        .child(zone_chart(activity))
        .child(actions(activity))
}

fn stat(label: &'static str, value: String) -> El {
    row()
        .w_full()
        .h(30.0)
        .items_center()
        .justify_between()
        .pl(10.0)
        .pr(10.0)
        .child(text(label).font(SECTION_HEADING).color(GRAY))
        .child(text(value).font(WORKOUT_NAME).color(WHITE))
}

fn lap_rows(activity: &ActivitySummary) -> El {
    if activity.laps.is_empty() {
        return message("No laps recorded.", GRAY);
    }
    let mut rows = col().w_full();
    for lap in &activity.laps {
        rows = rows.child(lap_row(activity, lap));
    }
    rows
}

fn lap_row(activity: &ActivitySummary, lap: &LapSummary) -> El {
    row()
        .key(format!("activity-lap-{}-{}", activity.id, lap.index))
        .w_full()
        .h(34.0)
        .items_center()
        .pl(10.0)
        .pr(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(
            text(format!("LAP {}", lap.index + 1))
                .font(WORKOUT_TYPE)
                .color(WHITE)
                .grow(2.0),
        )
        .child(
            text(crate::clock(lap.elapsed_s))
                .font(WORKOUT_DURATION)
                .color(GRAY)
                .grow(2.0),
        )
        .child(
            text(watts(lap.power_avg_watts))
                .font(WORKOUT_DURATION)
                .color(GRAY)
                .grow(2.0),
        )
        .child(
            text(watts(lap.power_max_watts))
                .font(WORKOUT_DURATION)
                .color(GRAY)
                .grow(2.0),
        )
        .child(
            text(bpm(lap.heart_rate_avg_bpm))
                .font(WORKOUT_DURATION)
                .color(GRAY)
                .grow(2.0),
        )
}

fn zone_chart(activity: &ActivitySummary) -> El {
    if activity.power_zones_s.iter().all(|seconds| *seconds <= 0.0) {
        return message("No power zones recorded.", GRAY);
    }
    let max = activity
        .power_zones_s
        .iter()
        .cloned()
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let mut chart = row()
        .w_full()
        .h(92.0)
        .items_end()
        .pl(10.0)
        .pr(10.0)
        .gap(4.0);
    for index in 0..POWER_ZONE_COUNT {
        let seconds = activity.power_zones_s.get(index).copied().unwrap_or(0.0);
        let height = ((seconds / max) * 56.0).max(2.0) as f32;
        chart = chart.child(
            col()
                .key(format!("activity-zone-{}-{}", activity.id, index))
                .w(38.0)
                .h(92.0)
                .items_center()
                .justify_end()
                .child(
                    text(seconds_text(seconds))
                        .font(WORKOUT_DURATION)
                        .color(GRAY),
                )
                .child(el().w(22.0).h(height).fill(zone_color(index)))
                .child(
                    text(format!("Z{}", index + 1))
                        .font(WORKOUT_TYPE)
                        .color(GRAY),
                ),
        );
    }
    chart
}

fn actions(activity: &ActivitySummary) -> El {
    let mut actions = row()
        .w_full()
        .h(40.0)
        .items_center()
        .gap(8.0)
        .pl(10.0)
        .pr(10.0);
    if let Some(path) = activity.fit.clone() {
        actions = actions.child(
            row()
                .key(format!("activity-export-{}", activity.id))
                .role("button")
                .label(format!("Export ride {}", activity.name))
                .focusable(true)
                .h(28.0)
                .px(10.0)
                .radius(3.0)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    crate::export::request_save_from(s, tx, path.clone());
                })
                .child(text("EXPORT").font(WORKOUT_TYPE).color(WHITE)),
        );
    }
    let id = activity.id.clone();
    let name = activity.name.clone();
    actions.child(
        row()
            .key(format!("activity-delete-{}", activity.id))
            .role("button")
            .label(format!("Delete ride {name}"))
            .focusable(true)
            .h(28.0)
            .px(10.0)
            .radius(3.0)
            .border(1.0, BORDER)
            .border_layout()
            .center()
            .on_press(move |s: &mut State| {
                s.workouts.expanded_activity = None;
                s.workouts.report = None;
                s.send(SessionCommand::DeleteActivity { id: id.clone() });
            })
            .child(text("DELETE").font(WORKOUT_TYPE).color(RED)),
    )
}

fn error_row(error: &str) -> El {
    row()
        .key("activities-error")
        .w_full()
        .pl(10.0)
        .pr(10.0)
        .pt(8.0)
        .pb(8.0)
        .child(
            text(error.to_owned())
                .font(WORKOUT_DESCRIPTION)
                .color(RED)
                .w_full()
                .wrap(),
        )
}

fn message(copy: &str, color: rune::Color) -> El {
    row()
        .w_full()
        .h(40.0)
        .center()
        .pl(10.0)
        .pr(10.0)
        .child(text(copy.to_owned()).font(PLANNED_MESSAGE).color(color))
}

fn watts(value: Option<i32>) -> String {
    value
        .map(|value| format!("{value} W"))
        .unwrap_or_else(|| "--".to_owned())
}

fn bpm(value: Option<u32>) -> String {
    value
        .map(|value| format!("{value} bpm"))
        .unwrap_or_else(|| "--".to_owned())
}

fn distance_text(metres: f64) -> String {
    format!("{:.2} km", metres / 1000.0)
}

fn seconds(seconds: f64) -> String {
    format!("{seconds:.0} s")
}

fn seconds_text(seconds: f64) -> String {
    if seconds >= 60.0 {
        format!("{:.0}m", seconds / 60.0)
    } else {
        format!("{seconds:.0}s")
    }
}

fn zone_color(index: usize) -> rune::Color {
    match index {
        0 => ZONE_GRAY,
        1 => ZONE_BLUE,
        2 => ZONE_GRAY,
        3 => YELLOW,
        4 => ZONE_ORANGE,
        5 | 6 => ZONE_RED,
        _ => ZONE_GRAY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ActivityHistory;

    fn ride(id: &str) -> ActivitySummary {
        ActivitySummary {
            id: id.to_owned(),
            name: format!("Ride {id}"),
            started_at: "2026-11-30 18:04".to_owned(),
            started_unix: 1,
            duration_s: 60.0,
            distance_m: 1_000.0,
            average_power_watts: Some(200),
            max_power_watts: Some(300),
            average_heart_rate_bpm: Some(140),
            max_heart_rate_bpm: Some(160),
            laps: Vec::new(),
            power_zones_s: vec![1.0; POWER_ZONE_COUNT],
            fit: None,
        }
    }

    #[test]
    fn opening_a_ride_expands_it_and_points_the_report_at_it() {
        let mut s = State::default();
        select(&mut s, "activity-1");
        assert_eq!(s.workouts.expanded_activity.as_deref(), Some("activity-1"));
        assert_eq!(s.workouts.report.as_deref(), Some("activity-1"));
        select(&mut s, "activity-1");
        assert_eq!(s.workouts.expanded_activity, None);
        assert_eq!(s.workouts.report.as_deref(), Some("activity-1"));
    }

    #[test]
    fn a_new_history_clears_a_stale_selection() {
        let mut s = State::default();
        s.session.history = ActivityHistory {
            activities: vec![ride("activity-2")],
            error: None,
        };
        s.workouts.expanded_activity = Some("activity-1".to_owned());
        s.workouts.report = Some("activity-1".to_owned());
        sync_history(&mut s);
        assert_eq!(s.workouts.expanded_activity, None);
        assert_eq!(s.workouts.report, None);
    }

    #[test]
    fn delete_queues_the_command_and_closes_the_report() {
        let mut s = State::default();
        s.workouts.expanded_activity = Some("activity-1".to_owned());
        s.workouts.report = Some("activity-1".to_owned());
        s.send(SessionCommand::DeleteActivity {
            id: "activity-1".to_owned(),
        });
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::DeleteActivity {
                    id: "activity-1".to_owned()
                }
            )]
        );
    }
}
