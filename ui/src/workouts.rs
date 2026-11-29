//! Workouts screen: the page tabs, planned/activities/library sections and the workout
//! library rows, including the expanded Dijon chart and description.

use crate::chart;
use crate::design::{
    BORDER, GRAY, PLANNED_MESSAGE, SECTION_HEADING, WHITE, WORKOUT_DESCRIPTION, WORKOUT_DURATION,
    WORKOUT_NAME, WORKOUT_TYPE,
};
use crate::icons;
use crate::widgets;
use crate::{Screen, State};
use rune::{El, col, el, icon, row, text};

struct Workout {
    name: &'static str,
    kind: &'static str,
    duration: &'static str,
    selected: bool,
    description: Option<&'static str>,
}

const WORKOUTS: &[Workout] = &[
    Workout {
        name: "Dijon",
        kind: "VO2 Max",
        duration: "57 min",
        selected: true,
        description: Some(
            "60/60s or 60 sec ON at 121% of FTP followed by 60 sec OFF. In 2 groups by 8 reps each.",
        ),
    },
    Workout { name: "Chili Pepper", kind: "VO2 Max", duration: "30 min", selected: false, description: None },
    Workout { name: "Chili Pepper +1", kind: "VO2 Max", duration: "45 min", selected: false, description: None },
    Workout { name: "Quiche", kind: "HIIT", duration: "34 min", selected: false, description: None },
    Workout { name: "Quiche +1", kind: "HIIT", duration: "45 min", selected: false, description: None },
    Workout { name: "Salad", kind: "HIIT", duration: "40 min", selected: false, description: None },
];

pub fn view(_s: &State) -> El {
    col()
        .w_full()
        .h_full()
        .child(page().grow(1.0).min_h(0.0))
        .child(widgets::bottom_bar(Screen::Workouts))
}

fn page() -> El {
    let mut page = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .child(widgets::top_tabs(&[
            ("WORKOUTS", true, "workouts-tab-workouts"),
            ("EDITOR", false, "workouts-tab-editor"),
            ("RIDE REPORT", false, "workouts-tab-report"),
        ]))
        .child(el().h(30.0))
        .child(planned())
        .child(el().h(30.0))
        .child(activities())
        .child(el().h(30.0))
        .child(library());
    for workout in WORKOUTS {
        page = page.child(workout_row(workout));
    }
    page
}

fn planned() -> El {
    col()
        .w_full()
        .child(
            row()
                .w_full()
                .h(58.0)
                .items_center()
                .justify_between()
                .pl(10.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
                .border_layout()
                .child(text("PLANNED").font(SECTION_HEADING).color(GRAY))
                .child(
                    row()
                        .items_center()
                        .gap(15.0)
                        .pr(34.0)
                        .child(icon(&icons::INTERVALS, 24.0).color(WHITE))
                        .child(el().size(10.0, 10.0).radius(5.0).fill(GRAY)),
                ),
        )
        .child(
            row()
                .w_full()
                .h(57.0)
                .center()
                .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
                .border_layout()
                .child(
                    text("You have no planned workouts for today.")
                        .font(PLANNED_MESSAGE)
                        .color(WHITE),
                ),
        )
}

fn activities() -> El {
    section_header("ACTIVITIES")
}

fn library() -> El {
    section_header("LIBRARY")
}

fn section_header(label: &'static str) -> El {
    row()
        .w_full()
        .h(58.0)
        .items_center()
        .pl(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(text(label).font(SECTION_HEADING).color(GRAY))
}

fn workout_row(workout: &Workout) -> El {
    let mut details = col()
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(summary(workout));
    if workout.selected {
        details = details
            .child(
                chart::chart(400.0, 0.552, false)
                    .w(400.0)
                    .h(54.4)
                    .ml(10.0),
            )
            .child(description(workout.description.unwrap_or_default()));
    }
    details
}

fn summary(workout: &Workout) -> El {
    row()
        .w_full()
        .h(58.0)
        .items_center()
        .pl(10.0)
        .pr(10.0)
        .child(
            text(workout.name)
                .font(WORKOUT_NAME)
                .color(WHITE)
                .grow(5.0),
        )
        .child(
            text(workout.kind)
                .font(WORKOUT_TYPE)
                .color(WHITE)
                .grow(3.0),
        )
        .child(
            text(workout.duration)
                .font(WORKOUT_DURATION)
                .color(GRAY)
                .grow(2.0),
        )
        .child(
            row()
                .grow(1.0)
                .h_full()
                .center()
                .child(widgets::radio(workout.selected)),
        )
        .child(
            row()
                .w(30.0)
                .h_full()
                .center()
                .child(
                    icon(&icons::OPTIONS, 24.0)
                        .key("workout-options")
                        .role("button")
                        .label("Workout options")
                        .focusable(true)
                        .color(WHITE),
                ),
        )
}

fn description(copy: &'static str) -> El {
    row()
        .w_full()
        .pl(10.0)
        .pr(10.0)
        .pt(21.0)
        .pb(7.0)
        .child(
            text(copy)
                .font(WORKOUT_DESCRIPTION)
                .color(WHITE)
                .w_full()
                .wrap(),
        )
}
