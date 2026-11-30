//! The workout editor: metadata, interval rows, targets, coach text and save.
//!
//! The draft is the wire document the service converts to a typed workout and a ZWO
//! file. Every edit is local; only SAVE queues a command, so a broken document is
//! rejected before it reaches the library.

use rune::TextEdit;

use crate::State;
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

/// What the interval's target is measured in. A free ride has no load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TargetMode {
    #[default]
    Power,
    Slope,
    FreeRide,
}

pub struct EditorInterval {
    pub kind: WorkoutStepKind,
    pub mode: TargetMode,
    pub duration_s: f64,
    pub ftp_percent: f64,
    pub end_ftp_percent: f64,
    pub slope_percent: f32,
    pub end_slope_percent: f32,
    pub cadence_rpm: u32,
    pub message: TextEdit,
    /// Coach messages the single visible field does not show, kept so opening and
    /// saving an existing workout never drops them.
    extra_messages: Vec<PlanMessage>,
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
            mode: TargetMode::Power,
            duration_s: 300.0,
            ftp_percent: 70.0,
            end_ftp_percent: 70.0,
            slope_percent: 0.0,
            end_slope_percent: 0.0,
            cadence_rpm: 0,
            message: TextEdit::new(""),
            extra_messages: Vec::new(),
        }
    }
}

impl EditorInterval {
    fn from_plan(interval: &PlanInterval) -> Self {
        let target = &interval.target;
        let end = interval.end_target.as_ref().unwrap_or(target);
        let mode = if interval.kind == WorkoutStepKind::FreeRide {
            TargetMode::FreeRide
        } else if target.ftp_percent.is_none() && target.watts.is_none() {
            TargetMode::Slope
        } else {
            TargetMode::Power
        };
        Self {
            kind: interval.kind,
            mode,
            duration_s: interval.duration_s,
            ftp_percent: target.ftp_percent.unwrap_or(70.0),
            end_ftp_percent: end.ftp_percent.unwrap_or(70.0),
            slope_percent: target.slope_percent.unwrap_or(0.0),
            end_slope_percent: end.slope_percent.unwrap_or(0.0),
            cadence_rpm: target.cadence_rpm.unwrap_or(0),
            message: TextEdit::new(
                interval
                    .messages
                    .first()
                    .map(|message| message.message.clone())
                    .unwrap_or_default(),
            ),
            extra_messages: interval.messages.iter().skip(1).cloned().collect(),
        }
    }

    fn draft(&self) -> DraftInterval {
        let ramp = is_ramp(self.kind);
        let cadence = (self.cadence_rpm > 0).then_some(self.cadence_rpm);
        let target = match self.mode {
            TargetMode::FreeRide => PlanTarget::default(),
            TargetMode::Power => PlanTarget {
                ftp_percent: Some(self.ftp_percent),
                // A power-and-slope interval keeps the slope it opened with, even
                // though the editor's stepper only changes the power.
                slope_percent: (self.slope_percent != 0.0).then_some(self.slope_percent),
                cadence_rpm: cadence,
                ..PlanTarget::default()
            },
            TargetMode::Slope => PlanTarget {
                slope_percent: Some(self.slope_percent),
                cadence_rpm: cadence,
                ..PlanTarget::default()
            },
        };
        let end_target = ramp.then_some(match self.mode {
            TargetMode::FreeRide => PlanTarget::default(),
            TargetMode::Power => PlanTarget {
                ftp_percent: Some(self.end_ftp_percent),
                slope_percent: (self.end_slope_percent != 0.0).then_some(self.end_slope_percent),
                cadence_rpm: cadence,
                ..PlanTarget::default()
            },
            TargetMode::Slope => PlanTarget {
                slope_percent: Some(self.end_slope_percent),
                cadence_rpm: cadence,
                ..PlanTarget::default()
            },
        });
        let message = self.message.text.trim();
        let mut messages = Vec::new();
        if !message.is_empty() {
            messages.push(PlanMessage {
                offset_s: 0.0,
                duration_s: Some(10),
                message: message.to_owned(),
            });
        }
        messages.extend(self.extra_messages.iter().cloned());
        DraftInterval {
            kind: self.kind,
            duration_s: self.duration_s,
            target,
            end_target,
            messages,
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
        if interval.end_target.is_some() && interval.target.slope_percent.is_some() {
            return Err("A RAMP MUST TARGET POWER");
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
        match interval.mode {
            TargetMode::Power => {
                let step = if up { 1.0 } else { -1.0 };
                interval.ftp_percent = (interval.ftp_percent + step).clamp(0.0, 200.0);
            }
            TargetMode::Slope => {
                let step = if up { 0.5 } else { -0.5 };
                interval.slope_percent = (interval.slope_percent + step).clamp(-40.0, 40.0);
            }
            TargetMode::FreeRide => {}
        }
    }
}

/// The far end of a ramp. A steady interval has one target; a ramp has two.
pub fn adjust_end_target(editor: &mut Editor, index: usize, up: bool) {
    if let Some(interval) = editor.intervals.get_mut(index) {
        match interval.mode {
            TargetMode::Power => {
                let step = if up { 1.0 } else { -1.0 };
                interval.end_ftp_percent = (interval.end_ftp_percent + step).clamp(0.0, 200.0);
            }
            TargetMode::Slope => {
                let step = if up { 0.5 } else { -0.5 };
                interval.end_slope_percent = (interval.end_slope_percent + step).clamp(-40.0, 40.0);
            }
            TargetMode::FreeRide => {}
        }
    }
}

pub fn cycle_mode(editor: &mut Editor, index: usize) {
    if let Some(interval) = editor.intervals.get_mut(index) {
        interval.mode = match interval.mode {
            TargetMode::Power => TargetMode::Slope,
            TargetMode::Slope => TargetMode::FreeRide,
            TargetMode::FreeRide => TargetMode::Power,
        };
    }
}

pub fn mode_label(mode: TargetMode) -> &'static str {
    match mode {
        TargetMode::Power => "POWER",
        TargetMode::Slope => "SLOPE",
        TargetMode::FreeRide => "FREE",
    }
}

fn target_value(interval: &EditorInterval) -> Option<String> {
    match interval.mode {
        TargetMode::Power => Some(format!("{:.0}%", interval.ftp_percent)),
        TargetMode::Slope => Some(format!("{:.1}%", interval.slope_percent)),
        TargetMode::FreeRide => None,
    }
}

fn end_value(interval: &EditorInterval) -> Option<String> {
    match interval.mode {
        TargetMode::Power => Some(format!("END {:.0}%", interval.end_ftp_percent)),
        TargetMode::Slope => Some(format!("END {:.1}%", interval.end_slope_percent)),
        TargetMode::FreeRide => None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slope_target_survives_a_draft() {
        let mut editor = Editor::new();
        editor.intervals[0].mode = TargetMode::Slope;
        editor.intervals[0].slope_percent = 3.0;

        let draft = editor.draft();
        assert_eq!(draft.intervals[0].target.slope_percent, Some(3.0));
        assert_eq!(draft.intervals[0].target.ftp_percent, None);

        cycle_mode(&mut editor, 0);
        assert_eq!(editor.intervals[0].mode, TargetMode::FreeRide);
        let free = editor.draft();
        assert_eq!(free.intervals[0].target, PlanTarget::default());
    }

    #[test]
    fn coach_messages_the_single_field_hides_are_kept() {
        let mut editor = Editor::new();
        editor.intervals[0].extra_messages = vec![PlanMessage {
            offset_s: 5.0,
            duration_s: None,
            message: "later".to_owned(),
        }];
        let draft = editor.draft();
        assert_eq!(draft.intervals[0].messages.len(), 1);
        assert_eq!(draft.intervals[0].messages[0].message, "later");

        editor.intervals[0].message = TextEdit::new("first");
        let draft = editor.draft();
        assert_eq!(draft.intervals[0].messages.len(), 2);
        assert_eq!(draft.intervals[0].messages[0].message, "first");
        assert_eq!(draft.intervals[0].messages[1].message, "later");
    }

    #[test]
    fn a_slope_ramp_is_rejected_before_it_reaches_the_writer() {
        let mut editor = Editor::new();
        editor.intervals[0].kind = WorkoutStepKind::Ramp;
        editor.intervals[0].mode = TargetMode::Slope;
        editor.intervals[0].slope_percent = 2.0;
        editor.intervals[0].end_slope_percent = 5.0;

        assert_eq!(validate(&editor.draft()), Err("A RAMP MUST TARGET POWER"));
    }
}

mod view;
pub use view::view;
