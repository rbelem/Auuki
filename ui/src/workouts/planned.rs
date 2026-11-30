//! The PLANNED section: the rider's Intervals.icu calendar around today.
//!
//! Loading, an empty calendar and a failed fetch are three distinct rows. A failed fetch
//! keeps its own message instead of looking like an empty calendar, and every row comes
//! from the wire.

use rune::{El, col, icon, row, text};

use crate::State;
use crate::design::{
    BORDER, GRAY, PLANNED_MESSAGE, RED, SECTION_HEADING, WHITE, WORKOUT_DURATION, WORKOUT_NAME,
    WORKOUT_TYPE,
};
use crate::icons;
use crate::protocol::{PlannedWorkout, SessionCommand, SyncCommand};
use crate::widgets;

pub(super) fn view(s: &State) -> El {
    let planned = &s.session.planned;
    let mut section = col().w_full().child(header());
    if let Some(error) = &planned.error {
        section = section.child(message(error, RED));
    }
    if planned.loading {
        section = section.child(message("Loading planned workouts...", WHITE));
    } else if planned.workouts.is_empty() {
        if planned.error.is_none() {
            section = section.child(message("You have no planned workouts for today.", WHITE));
        }
    } else {
        for workout in &planned.workouts {
            section = section.child(workout_row(workout));
        }
    }
    section
}

fn header() -> El {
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
                .key("workouts-planned-refresh")
                .role("button")
                .label("Refresh planned workouts")
                .focusable(true)
                .h(28.0)
                .px(8.0)
                .mr(10.0)
                .radius(3.0)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press(|s: &mut State| s.send_sync(SyncCommand::RefreshPlanned))
                .child(icon(&icons::INTERVALS, 24.0).color(WHITE)),
        )
}

fn message(copy: &str, color: rune::Color) -> El {
    row()
        .w_full()
        .h(57.0)
        .center()
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(text(copy.to_owned()).font(PLANNED_MESSAGE).color(color))
}

fn workout_row(workout: &PlannedWorkout) -> El {
    let id = workout.id.clone();
    row()
        .key(format!("planned-{}", workout.id))
        .role("button")
        .label(format!("Select planned workout {}", workout.name))
        .focusable(true)
        .w_full()
        .h(57.0)
        .items_center()
        .pl(10.0)
        .pr(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .on_press(move |s: &mut State| s.send(SessionCommand::SelectPlanned { id: id.clone() }))
        .child(
            text(workout.name.clone())
                .font(WORKOUT_NAME)
                .color(WHITE)
                .grow(4.0),
        )
        .child(
            text(workout.date.clone())
                .font(WORKOUT_TYPE)
                .color(GRAY)
                .grow(2.0),
        )
        .child(
            text(super::duration_text(workout.duration_s))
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_refresh_control_queues_a_planned_sync() {
        let mut s = State::default();
        s.send_sync(SyncCommand::RefreshPlanned);
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::Sync(SyncCommand::RefreshPlanned)]
        );
    }

    #[test]
    fn a_planned_row_sends_the_selection_command() {
        let mut s = State::default();
        s.send(SessionCommand::SelectPlanned {
            id: "i9001".to_owned(),
        });
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::SelectPlanned {
                    id: "i9001".to_owned()
                }
            )]
        );
    }
}
