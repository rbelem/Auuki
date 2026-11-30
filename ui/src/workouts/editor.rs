//! The workout editor: metadata, interval rows, targets, coach text and save.
//!
//! The draft is the wire document the service converts to a typed workout and a ZWO
//! file. Every edit is local; only SAVE queues a command, so a broken document is
//! rejected before it reaches the library.

use rune::{El, TextEdit, TextStyle, col, el, row, text, text_input};

use crate::State;
use crate::design::{
    BORDER, GRAY, SETTINGS_ACTION, SETTINGS_NUMBER, WHITE, WORKOUT_NAME, WORKOUT_TYPE,
};
use crate::protocol::{
    DraftInterval, PlanInterval, PlanMessage, PlanTarget, SessionCommand, WorkoutDraft,
    WorkoutStepKind, WorkoutSummary,
};

/// The seven rows the editor cycles through. A ramp keeps its end target.
pub const KINDS: [WorkoutStepKind; 7] = [
    WorkoutStepKind::Steady,
    WorkoutStepKind::Warmup,
    WorkoutStepKind::Cooldown,
    WorkoutStepKind::Ramp,
    WorkoutStepKind::Interval,
    WorkoutStepKind::Recovery,
    WorkoutStepKind::FreeRide,
];

/// The editor's whole state. Text fields live here, so typing never touches the
/// service until SAVE.
pub struct Editor {
    pub id: Option<String>,
    pub name: TextEdit,
    pub description: TextEdit,
    pub category: TextEdit,
    pub author: TextEdit,
    subcategory: String,
    sport_type: String,
    tags: String,
    pub intervals: Vec<EditorInterval>,
    pub status: Option<String>,
}

pub struct EditorInterval {
    pub kind: WorkoutStepKind,
    pub duration_s: f64,
    pub ftp_percent: f64,
    pub end_ftp_percent: f64,
    pub cadence_rpm: u32,
    pub message: TextEdit,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    pub fn new() -> Self {
        Self {
            id: None,
            name: TextEdit::new("New Workout"),
            description: TextEdit::new(""),
            category: TextEdit::new("Custom"),
            author: TextEdit::new("Auuki"),
            subcategory: String::new(),
            sport_type: "bike".to_owned(),
            tags: String::new(),
            intervals: vec![EditorInterval::default()],
            status: None,
        }
    }

    /// Fill the editor from a library row, keeping its metadata and plan.
    pub fn from_summary(summary: &WorkoutSummary) -> Self {
        let name = if summary.meta.name.is_empty() {
            summary.name.clone()
        } else {
            summary.meta.name.clone()
        };
        let category = if summary.meta.category.is_empty() {
            summary.category.clone()
        } else {
            summary.meta.category.clone()
        };
        Self {
            id: Some(summary.id.clone()),
            name: TextEdit::new(&name),
            description: TextEdit::new(&summary.meta.description),
            category: TextEdit::new(&category),
            author: TextEdit::new(&summary.meta.author),
            subcategory: summary.meta.subcategory.clone(),
            sport_type: summary.meta.sport_type.clone(),
            tags: summary.meta.tags.clone(),
            intervals: summary
                .plan
                .intervals
                .iter()
                .map(EditorInterval::from_plan)
                .collect(),
            status: None,
        }
    }

    /// The wire draft. Ramp rows carry their end target; a free ride carries no
    /// target, which the service maps to the FreeRide element.
    pub fn draft(&self) -> WorkoutDraft {
        WorkoutDraft {
            id: self.id.clone(),
            name: self.name.text.trim().to_owned(),
            author: self.author.text.trim().to_owned(),
            description: self.description.text.trim().to_owned(),
            category: self.category.text.trim().to_owned(),
            subcategory: self.subcategory.clone(),
            sport_type: self.sport_type.clone(),
            tags: self.tags.clone(),
            intervals: self.intervals.iter().map(EditorInterval::draft).collect(),
        }
    }
}

impl Default for EditorInterval {
    fn default() -> Self {
        Self {
            kind: WorkoutStepKind::Steady,
            duration_s: 300.0,
            ftp_percent: 70.0,
            end_ftp_percent: 70.0,
            cadence_rpm: 0,
            message: TextEdit::new(""),
        }
    }
}

impl EditorInterval {
    fn from_plan(interval: &PlanInterval) -> Self {
        let target = &interval.target;
        let end = interval.end_target.as_ref().unwrap_or(target);
        Self {
            kind: interval.kind,
            duration_s: interval.duration_s,
            ftp_percent: target.ftp_percent.unwrap_or(70.0),
            end_ftp_percent: end.ftp_percent.unwrap_or(70.0),
            cadence_rpm: target.cadence_rpm.unwrap_or(0),
            message: TextEdit::new(
                interval
                    .messages
                    .first()
                    .map(|message| message.message.clone())
                    .unwrap_or_default(),
            ),
        }
    }

    fn draft(&self) -> DraftInterval {
        let ramp = matches!(
            self.kind,
            WorkoutStepKind::Warmup | WorkoutStepKind::Cooldown | WorkoutStepKind::Ramp
        );
        let target = if self.kind == WorkoutStepKind::FreeRide {
            PlanTarget::default()
        } else {
            PlanTarget {
                ftp_percent: Some(self.ftp_percent),
                cadence_rpm: (self.cadence_rpm > 0).then_some(self.cadence_rpm),
                ..PlanTarget::default()
            }
        };
        let message = self.message.text.trim();
        DraftInterval {
            kind: self.kind,
            duration_s: self.duration_s,
            target,
            end_target: ramp.then_some(PlanTarget {
                ftp_percent: Some(self.end_ftp_percent),
                ..target
            }),
            messages: if message.is_empty() {
                Vec::new()
            } else {
                vec![PlanMessage {
                    offset_s: 0.0,
                    duration_s: Some(10),
                    message: message.to_owned(),
                }]
            },
        }
    }
}

/// A draft the service would accept. The service validates again; this keeps an
/// obviously broken document off the wire and the reason visible.
pub fn validate(draft: &WorkoutDraft) -> Result<(), &'static str> {
    if draft.name.is_empty() {
        return Err("A WORKOUT NEEDS A NAME");
    }
    if draft.intervals.is_empty() {
        return Err("ADD AT LEAST ONE INTERVAL");
    }
    for interval in &draft.intervals {
        if !interval.duration_s.is_finite() || interval.duration_s < 10.0 {
            return Err("EACH INTERVAL NEEDS 10 SECONDS OR MORE");
        }
        if let Some(percent) = interval.target.ftp_percent
            && (!percent.is_finite() || percent <= 0.0)
        {
            return Err("A TARGET MUST BE ABOVE ZERO PERCENT");
        }
    }
    Ok(())
}

pub fn save(s: &mut State) {
    let draft = s.workouts.editor.draft();
    match validate(&draft) {
        Ok(()) => {
            s.workouts.editor.status = Some("SAVING".to_owned());
            s.send(SessionCommand::SaveWorkout(draft));
        }
        Err(message) => s.workouts.editor.status = Some(message.to_owned()),
    }
}

pub fn open(s: &mut State, id: &str) {
    if let Some(summary) = s
        .session
        .workouts
        .workouts
        .iter()
        .find(|summary| summary.id == id && summary.error.is_none())
    {
        s.workouts.editor = Editor::from_summary(summary);
        s.workouts.tab = super::WorkoutsTab::Editor;
    }
}

pub fn new_workout(s: &mut State) {
    s.workouts.editor = Editor::new();
    s.workouts.tab = super::WorkoutsTab::Editor;
}

pub fn add_interval(editor: &mut Editor) {
    editor.intervals.push(EditorInterval::default());
}

pub fn remove_interval(editor: &mut Editor, index: usize) {
    if editor.intervals.len() > 1 {
        editor.intervals.remove(index);
    }
}

pub fn adjust_duration(editor: &mut Editor, index: usize, up: bool) {
    if let Some(interval) = editor.intervals.get_mut(index) {
        interval.duration_s = if up {
            (interval.duration_s + 30.0).min(3600.0)
        } else {
            (interval.duration_s - 30.0).max(10.0)
        };
    }
}

pub fn adjust_target(editor: &mut Editor, index: usize, up: bool) {
    if let Some(interval) = editor.intervals.get_mut(index) {
        let step = if up { 1.0 } else { -1.0 };
        interval.ftp_percent = (interval.ftp_percent + step).clamp(0.0, 200.0);
    }
}

/// The far end of a ramp. A steady interval has one target; a ramp has two.
pub fn adjust_end_target(editor: &mut Editor, index: usize, up: bool) {
    if let Some(interval) = editor.intervals.get_mut(index) {
        let step = if up { 1.0 } else { -1.0 };
        interval.end_ftp_percent = (interval.end_ftp_percent + step).clamp(0.0, 200.0);
    }
}

pub fn is_ramp(kind: WorkoutStepKind) -> bool {
    matches!(
        kind,
        WorkoutStepKind::Warmup | WorkoutStepKind::Cooldown | WorkoutStepKind::Ramp
    )
}

pub fn cycle_kind(editor: &mut Editor, index: usize) {
    if let Some(interval) = editor.intervals.get_mut(index) {
        let current = KINDS
            .iter()
            .position(|kind| *kind == interval.kind)
            .unwrap_or(0);
        interval.kind = KINDS[(current + 1) % KINDS.len()];
    }
}

pub fn kind_label(kind: WorkoutStepKind) -> &'static str {
    match kind {
        WorkoutStepKind::Steady => "STEADY",
        WorkoutStepKind::Warmup => "WARMUP",
        WorkoutStepKind::Cooldown => "COOLDOWN",
        WorkoutStepKind::Interval => "INTERVAL",
        WorkoutStepKind::Recovery => "RECOVERY",
        WorkoutStepKind::Ramp => "RAMP",
        WorkoutStepKind::FreeRide => "FREE RIDE",
    }
}

/// The editor screen, below the page tabs.
pub fn view(s: &State) -> El {
    let editor = &s.workouts.editor;
    let mut page = col()
        .w_full()
        .min_h(0.0)
        .gap(8.0)
        .pt(8.0)
        .child(metadata(editor))
        .child(
            row()
                .w_full()
                .h(30.0)
                .items_center()
                .gap(8.0)
                .pl(10.0)
                .child(action_button(
                    "editor-new",
                    "New workout",
                    "NEW",
                    new_workout,
                ))
                .child(action_button("editor-save", "Save workout", "SAVE", save)),
        );
    for (index, interval) in editor.intervals.iter().enumerate() {
        page = page.child(interval_row(interval, index));
    }
    page.child(row().w_full().h(36.0).center().child(action_button(
        "editor-add",
        "Add interval",
        "+ INTERVAL",
        |s: &mut State| {
            add_interval(&mut s.workouts.editor);
        },
    )))
    .child(
        row().w_full().h(24.0).center().child(
            text(editor.status.clone().unwrap_or_default())
                .key("editor-status")
                .font(WORKOUT_TYPE)
                .color(if editor.status.as_deref() == Some("SAVING") {
                    GRAY
                } else {
                    WHITE
                }),
        ),
    )
}

fn metadata(editor: &Editor) -> El {
    col()
        .w_full()
        .gap(4.0)
        .px(10.0)
        .child(
            text_input(&editor.name, WORKOUT_NAME)
                .key("editor-name")
                .single_line()
                .w_full()
                .on_edit(|s: &mut State| &mut s.workouts.editor.name),
        )
        .child(
            text_input(&editor.description, TextStyle::new(11.0, 400.0))
                .key("editor-description")
                .w_full()
                .on_edit(|s: &mut State| &mut s.workouts.editor.description),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text_input(&editor.category, WORKOUT_TYPE)
                        .key("editor-category")
                        .single_line()
                        .w(160.0)
                        .on_edit(|s: &mut State| &mut s.workouts.editor.category),
                )
                .child(
                    text_input(&editor.author, WORKOUT_TYPE)
                        .key("editor-author")
                        .single_line()
                        .grow(1.0)
                        .on_edit(|s: &mut State| &mut s.workouts.editor.author),
                ),
        )
}

fn interval_row(interval: &EditorInterval, index: usize) -> El {
    col()
        .key(format!("editor-interval-{index}"))
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], BORDER)
        .border_layout()
        .child(
            row()
                .w_full()
                .h(34.0)
                .items_center()
                .gap(6.0)
                .px(10.0)
                .child(
                    row()
                        .key(format!("editor-kind-{index}"))
                        .role("button")
                        .label(format!("Interval {} kind", index + 1))
                        .focusable(true)
                        .w(88.0)
                        .h(24.0)
                        .radius(3.0)
                        .border(1.0, BORDER)
                        .border_layout()
                        .center()
                        .on_press(move |s: &mut State| cycle_kind(&mut s.workouts.editor, index))
                        .child(
                            text(kind_label(interval.kind))
                                .font(WORKOUT_TYPE)
                                .color(WHITE),
                        ),
                )
                .child(step_control(
                    format!("editor-duration-{index}"),
                    format!("{}S", interval.duration_s as u32),
                    index,
                    adjust_duration,
                ))
                .child(step_control(
                    format!("editor-target-{index}"),
                    format!("{:.0}%", interval.ftp_percent),
                    index,
                    adjust_target,
                ))
                .child(if is_ramp(interval.kind) {
                    step_control(
                        format!("editor-end-{index}"),
                        format!("END {:.0}%", interval.end_ftp_percent),
                        index,
                        adjust_end_target,
                    )
                } else {
                    el().h(0.0)
                })
                .child(
                    row()
                        .key(format!("editor-remove-{index}"))
                        .role("button")
                        .label(format!("Remove interval {}", index + 1))
                        .focusable(true)
                        .w(24.0)
                        .h(24.0)
                        .center()
                        .on_press(move |s: &mut State| {
                            remove_interval(&mut s.workouts.editor, index)
                        })
                        .child(text("X").font(SETTINGS_ACTION).color(WHITE)),
                ),
        )
        .child(
            row().w_full().px(10.0).pb(6.0).child(
                text_input(&interval.message, TextStyle::new(11.0, 400.0))
                    .key(format!("editor-message-{index}"))
                    .single_line()
                    .w_full()
                    .on_edit(move |s: &mut State| &mut s.workouts.editor.intervals[index].message),
            ),
        )
}

fn step_control(
    key: String,
    value: String,
    index: usize,
    adjust: fn(&mut Editor, usize, bool),
) -> El {
    row()
        .items_center()
        .h(24.0)
        .child(
            row()
                .key(format!("{key}-dec"))
                .role("button")
                .label(format!("Decrease {key}"))
                .focusable(true)
                .w(20.0)
                .center()
                .on_press(move |s: &mut State| adjust(&mut s.workouts.editor, index, false))
                .child(text("-").font(SETTINGS_ACTION).color(WHITE)),
        )
        .child(text(value).font(SETTINGS_NUMBER).color(WHITE).px(4.0))
        .child(
            row()
                .key(format!("{key}-inc"))
                .role("button")
                .label(format!("Increase {key}"))
                .focusable(true)
                .w(20.0)
                .center()
                .on_press(move |s: &mut State| adjust(&mut s.workouts.editor, index, true))
                .child(text("+").font(SETTINGS_ACTION).color(WHITE)),
        )
}

fn action_button(
    key: &'static str,
    label: &'static str,
    caption: &'static str,
    action: fn(&mut State),
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(30.0)
        .px(10.0)
        .radius(3.0)
        .border(1.0, BORDER)
        .border_layout()
        .center()
        .on_press(action)
        .child(text(caption).font(SETTINGS_ACTION).color(WHITE))
}
