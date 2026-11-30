//! Workouts screen: the library on the wire, its preview, the editor and the picker.
//!
//! Every row comes from the service snapshot. Tapping a row sends `SelectWorkout`;
//! the selected row expands a preview drawn from its real intervals. An empty
//! directory is an honest empty state, and a malformed file stays a row with its
//! error instead of hiding the valid ones.

use rune::{El, FileDialogOptions, FileHandleResult, ScrollSpec, Tx, col, el, icon, row, text};

use crate::State;
use crate::design::{
    BORDER, GRAY, PAGE_TAB, PLANNED_MESSAGE, RED, SECTION_HEADING, WHITE, WORKOUT_DESCRIPTION,
    WORKOUT_DURATION, WORKOUT_NAME, WORKOUT_TYPE, YELLOW, ZONE_BLUE, ZONE_GRAY, ZONE_ORANGE,
    ZONE_RED,
};
use crate::icons;
use crate::protocol::{PlanTarget, SessionCommand, WorkoutPlan, WorkoutSummary};
use crate::widgets;

pub(crate) mod editor;
pub use editor::Editor;

/// The three page tabs. Only the library and editor have content; the report is an
/// honest placeholder until the report ticket lands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkoutsTab {
    #[default]
    Library,
    Editor,
    Report,
}

/// View-local state for the Workouts screen. The list and selection are the
/// service's; the tab, the editor draft and the last import error are local.
pub struct WorkoutsState {
    pub tab: WorkoutsTab,
    pub editor: editor::Editor,
    pub error: Option<String>,
}

impl Default for WorkoutsState {
    fn default() -> Self {
        Self {
            tab: WorkoutsTab::Library,
            editor: editor::Editor::new(),
            error: None,
        }
    }
}

pub fn view(s: &State) -> El {
    col()
        .w_full()
        .h_full()
        .child(
            col()
                .key("workouts-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(tabs(s))
                .child(el().h(30.0))
                .child(match s.workouts.tab {
                    WorkoutsTab::Library => library(s),
                    WorkoutsTab::Editor => editor::view(s),
                    WorkoutsTab::Report => report(),
                }),
        )
        .child(widgets::bottom_bar(s))
}

fn tabs(s: &State) -> El {
    let mut header = row().w_full().h(55.0);
    for (label, tab, key) in [
        ("WORKOUTS", WorkoutsTab::Library, "workouts-tab-workouts"),
        ("EDITOR", WorkoutsTab::Editor, "workouts-tab-editor"),
        ("RIDE REPORT", WorkoutsTab::Report, "workouts-tab-report"),
    ] {
        let active = s.workouts.tab == tab;
        header = header.child(
            row()
                .key(key)
                .role("tab")
                .label(label)
                .focusable(true)
                .grow(1.0)
                .h_full()
                .center()
                .on_press(move |s: &mut State| s.workouts.tab = tab)
                .child(
                    text(label)
                        .font(PAGE_TAB)
                        .color(if active { WHITE } else { GRAY }),
                ),
        );
    }
    header
}

fn library(s: &State) -> El {
    let library = &s.session.workouts;
    let mut page = col()
        .w_full()
        .child(planned())
        .child(el().h(20.0))
        .child(section_header("ACTIVITIES"))
        .child(el().h(20.0))
        .child(library_header());
    if let Some(error) = &s.workouts.error {
        page = page.child(
            row()
                .key("workouts-error")
                .w_full()
                .h(34.0)
                .pl(10.0)
                .pr(10.0)
                .center()
                .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
                .border_layout()
                .child(text(error.clone()).font(WORKOUT_DESCRIPTION).color(RED)),
        );
    }
    if library.workouts.is_empty() {
        return page.child(empty_state(
            "NO WORKOUTS",
            "Import a ZWO file to build your library.",
        ));
    }
    for summary in &library.workouts {
        page = page.child(workout_row(s, summary));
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

fn library_header() -> El {
    row()
        .w_full()
        .h(58.0)
        .items_center()
        .justify_between()
        .pl(10.0)
        .pr(10.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(text("LIBRARY").font(SECTION_HEADING).color(GRAY))
        .child(
            row()
                .key("workouts-import")
                .role("button")
                .label("Import a ZWO workout")
                .focusable(true)
                .h(28.0)
                .px(8.0)
                .radius(3.0)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press_tx(request_import)
                .child(text("IMPORT").font(WORKOUT_TYPE).color(WHITE)),
        )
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

fn workout_row(s: &State, summary: &WorkoutSummary) -> El {
    let selected = summary.selected;
    let mut details = col()
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(summary_row(summary, selected, summary.error.is_none()));
    if let Some(error) = &summary.error {
        details = details.child(error_row(error));
    } else if selected {
        details = details
            .child(preview(&summary.plan))
            .child(actions(s, &summary.id));
        if !summary.meta.description.is_empty() {
            details = details.child(description(&summary.meta.description));
        }
    }
    details
}

fn summary_row(summary: &WorkoutSummary, selected: bool, selectable: bool) -> El {
    let id = summary.id.clone();
    let mut line = row().w_full().h(58.0).items_center().pl(10.0).pr(10.0);
    if selectable {
        line = line.on_press(move |s: &mut State| select_workout(s, &id));
    }
    line.child(
        text(summary.name.clone())
            .font(WORKOUT_NAME)
            .color(WHITE)
            .grow(5.0),
    )
    .child(
        text(summary.category.clone())
            .font(WORKOUT_TYPE)
            .color(WHITE)
            .grow(3.0),
    )
    .child(
        text(duration_text(summary.duration_s))
            .font(WORKOUT_DURATION)
            .color(GRAY)
            .grow(2.0),
    )
    .child(
        row()
            .grow(1.0)
            .h_full()
            .center()
            .child(widgets::radio(selected)),
    )
}

fn duration_text(seconds: f64) -> String {
    format!("{:.0} min", (seconds / 60.0).ceil())
}

fn error_row(error: &str) -> El {
    row()
        .key("workout-row-error")
        .w_full()
        .pl(10.0)
        .pr(10.0)
        .pb(8.0)
        .child(
            text(error.to_owned())
                .font(WORKOUT_DESCRIPTION)
                .color(RED)
                .w_full()
                .wrap(),
        )
}

/// A bar per interval, width by duration and height by target intensity. This is
/// the real plan, not a sample silhouette.
fn preview(plan: &WorkoutPlan) -> El {
    let total: f64 = plan
        .intervals
        .iter()
        .map(|interval| interval.duration_s.max(1.0))
        .sum();
    let mut bars = row().w_full().h(54.0).items_end().pl(10.0).pr(10.0);
    for (index, interval) in plan.intervals.iter().enumerate() {
        let width = ((interval.duration_s.max(1.0) / total.max(1.0)) * 400.0).max(2.0) as f32;
        let height = intensity(&interval.target).clamp(4.0, 54.0) as f32;
        bars = bars.child(
            el().key(format!("workout-preview-{index}"))
                .w(width)
                .h(height)
                .fill(zone(&interval.target)),
        );
    }
    bars
}

fn intensity(target: &PlanTarget) -> f64 {
    if let Some(percent) = target.ftp_percent {
        percent * 0.45
    } else if let Some(slope) = target.slope_percent {
        12.0 + f64::from(slope) * 4.0
    } else if target.cadence_rpm.is_some() {
        16.0
    } else {
        8.0
    }
}

fn zone(target: &PlanTarget) -> rune::Color {
    match target.ftp_percent {
        Some(percent) if percent > 120.0 => ZONE_RED,
        Some(percent) if percent > 105.0 => ZONE_ORANGE,
        Some(percent) if percent > 90.0 => YELLOW,
        Some(percent) if percent > 75.0 => ZONE_GRAY,
        Some(percent) if percent > 60.0 => ZONE_BLUE,
        Some(_) => ZONE_GRAY,
        None if target.slope_percent.is_some() => ZONE_ORANGE,
        None => ZONE_GRAY,
    }
}

fn actions(s: &State, id: &str) -> El {
    let active = s
        .session
        .timeline
        .as_ref()
        .filter(|timeline| timeline.workout_id == id && !timeline.finished);
    let (label, caption, command) = match active {
        Some(_) => ("Finish workout", "FINISH", SessionCommand::FinishWorkout),
        None => ("Start workout", "START", SessionCommand::StartWorkout),
    };
    let edit_id = id.to_owned();
    row()
        .w_full()
        .h(36.0)
        .items_center()
        .gap(8.0)
        .pl(10.0)
        .pr(10.0)
        .child(
            row()
                .key("workout-start")
                .role("button")
                .label(label)
                .focusable(true)
                .h(28.0)
                .px(10.0)
                .radius(3.0)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press(move |s: &mut State| s.send(command.clone()))
                .child(text(caption).font(WORKOUT_TYPE).color(WHITE)),
        )
        .child(
            row()
                .key("workout-edit")
                .role("button")
                .label("Edit workout")
                .focusable(true)
                .h(28.0)
                .px(10.0)
                .radius(3.0)
                .border(1.0, BORDER)
                .border_layout()
                .center()
                .on_press(move |s: &mut State| editor::open(s, &edit_id))
                .child(text("EDIT").font(WORKOUT_TYPE).color(WHITE)),
        )
}

fn description(copy: &str) -> El {
    row().w_full().pl(10.0).pr(10.0).pt(14.0).pb(7.0).child(
        text(copy.to_owned())
            .font(WORKOUT_DESCRIPTION)
            .color(WHITE)
            .w_full()
            .wrap(),
    )
}

fn empty_state(title: &'static str, message: &'static str) -> El {
    col()
        .w_full()
        .h(140.0)
        .center()
        .gap(8.0)
        .child(text(title).font(SECTION_HEADING).color(WHITE))
        .child(text(message).font(PLANNED_MESSAGE).color(GRAY))
}

fn report() -> El {
    col()
        .w_full()
        .child(section_header("RIDE REPORT"))
        .child(empty_state(
            "NO RIDE REPORT YET",
            "Finish a recorded ride to build its report.",
        ))
}

pub fn select_workout(s: &mut State, id: &str) {
    if s.session.workouts.selected.as_deref() != Some(id) {
        s.send(SessionCommand::SelectWorkout { id: id.to_owned() });
    }
}

/// The picker's filter and title. Android maps it to `ACTION_OPEN_DOCUMENT` through
/// Rune's file handle, so the app requests no broad storage permission.
pub fn import_options() -> FileDialogOptions {
    FileDialogOptions {
        title: "Import ZWO workout".to_owned(),
        ..FileDialogOptions::default()
    }
    .filter("ZWO workout", &["zwo"])
}

/// Read the chosen file and hand its text to the service. Cancelling changes nothing;
/// a malformed document is rejected by the service before it writes a file.
pub fn request_import(_s: &mut State, tx: &mut Tx) {
    tx.pick_file(import_options(), |s: &mut State, answer, _tx| {
        import_answer(s, answer);
    });
}

/// Apply the picker's answer. Cancelling changes nothing and queues no command; a
/// readable ZWO document is handed to the service as text.
pub fn import_answer(s: &mut State, answer: FileHandleResult) {
    let Ok(Some(handle)) = answer else {
        return;
    };
    match handle.read_bytes() {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(contents) => s.send(SessionCommand::LoadWorkout {
                name: handle.name().to_owned(),
                contents,
            }),
            Err(_) => {
                s.workouts.error = Some("The chosen file is not UTF-8 text.".to_owned());
            }
        },
        Err(error) => s.workouts.error = Some(format!("Could not read the file: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{PlanInterval, WorkoutStepKind};

    fn summary(selected: bool) -> WorkoutSummary {
        WorkoutSummary {
            id: "dijon".to_owned(),
            name: "Dijon".to_owned(),
            category: "VO2 Max".to_owned(),
            duration_s: 600.0,
            selected,
            error: None,
            meta: Default::default(),
            plan: WorkoutPlan {
                intervals: vec![PlanInterval {
                    duration_s: 60.0,
                    distance_m: None,
                    kind: WorkoutStepKind::Steady,
                    target: PlanTarget {
                        ftp_percent: Some(100.0),
                        ..PlanTarget::default()
                    },
                    end_target: None,
                    messages: Vec::new(),
                }],
            },
        }
    }

    #[test]
    fn a_row_tap_selects_the_workout_over_the_wire() {
        let mut s = State::default();
        select_workout(&mut s, "dijon");
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::SelectWorkout {
                    id: "dijon".to_owned()
                }
            )]
        );
        s.outbox.clear();
        s.session.workouts.selected = Some("dijon".to_owned());
        select_workout(&mut s, "dijon");
        assert!(
            s.outbox.is_empty(),
            "re-selecting the current row sends nothing"
        );
    }

    #[test]
    fn the_preview_height_follows_the_target() {
        let easy = intensity(&PlanTarget {
            ftp_percent: Some(50.0),
            ..PlanTarget::default()
        });
        let hard = intensity(&PlanTarget {
            ftp_percent: Some(120.0),
            ..PlanTarget::default()
        });
        assert!(hard > easy);
        assert_eq!(
            intensity(&PlanTarget::default()),
            8.0,
            "a free ride still draws a bar"
        );
    }

    #[test]
    fn the_editor_opens_a_selected_row_and_keeps_its_metadata() {
        let mut s = State::default();
        s.session.workouts.workouts = vec![summary(true)];
        editor::open(&mut s, "dijon");
        assert_eq!(s.workouts.tab, WorkoutsTab::Editor);
        assert_eq!(s.workouts.editor.name.text, "Dijon");
        assert_eq!(s.workouts.editor.intervals.len(), 1);
        assert_eq!(s.workouts.editor.intervals[0].duration_s, 60.0);
    }

    #[test]
    fn cancelling_the_import_picker_changes_nothing() {
        let mut s = State::default();
        import_answer(&mut s, Ok(None));
        assert!(s.outbox.is_empty());
        assert!(s.workouts.error.is_none());
    }

    #[test]
    fn a_picked_zwo_is_handed_to_the_service_as_text() {
        let mut s = State::default();
        let handle = rune::FileHandle::from_bytes("dijon.zwo", b"<workout_file/>".to_vec());
        import_answer(&mut s, Ok(Some(handle)));
        assert_eq!(
            s.outbox,
            vec![crate::protocol::Command::SendCommand(
                SessionCommand::LoadWorkout {
                    name: "dijon.zwo".to_owned(),
                    contents: "<workout_file/>".to_owned(),
                }
            )]
        );
    }

    #[test]
    fn a_non_utf8_pick_is_reported_and_queues_nothing() {
        let mut s = State::default();
        let handle = rune::FileHandle::from_bytes("bad.zwo", vec![0xff, 0xfe]);
        import_answer(&mut s, Ok(Some(handle)));
        assert!(s.outbox.is_empty());
        assert!(s.workouts.error.is_some());
    }

    #[test]
    fn a_ramp_has_two_independent_ends() {
        let mut editor = editor::Editor::new();
        editor::cycle_kind(&mut editor, 0);
        assert_eq!(editor.intervals[0].kind, WorkoutStepKind::Warmup);
        let start = editor.intervals[0].ftp_percent;
        let end = editor.intervals[0].end_ftp_percent;

        editor::adjust_target(&mut editor, 0, true);
        assert_eq!(editor.intervals[0].ftp_percent, start + 1.0);
        assert_eq!(editor.intervals[0].end_ftp_percent, end);

        editor::adjust_end_target(&mut editor, 0, false);
        assert_eq!(editor.intervals[0].ftp_percent, start + 1.0);
        assert_eq!(editor.intervals[0].end_ftp_percent, end - 1.0);
    }

    #[test]
    fn the_editor_adds_removes_and_rejects_an_empty_draft() {
        let mut editor = editor::Editor::new();
        editor::add_interval(&mut editor);
        assert_eq!(editor.intervals.len(), 2);
        editor::remove_interval(&mut editor, 1);
        assert_eq!(editor.intervals.len(), 1);
        editor::remove_interval(&mut editor, 0);
        assert_eq!(editor.intervals.len(), 1, "the last interval stays");

        editor.name = rune::TextEdit::new("");
        let draft = editor.draft();
        assert_eq!(editor::validate(&draft), Err("A WORKOUT NEEDS A NAME"));
    }
}
