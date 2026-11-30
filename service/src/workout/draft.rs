//! Editor draft to the typed domain model.

use auuki_domain::{
    CadenceTarget, Duration, Interval, Meta, PowerTarget, SlopeTarget, Step, StepBody, StepKind,
    Target as DomainTarget, TextEvent, Workout,
};

use crate::rpc::{DraftInterval, PlanMessage, PlanTarget, WorkoutDraft, WorkoutStepKind};

/// Convert the editor draft into the typed domain model. Every check here runs
/// before the writer sees the document.
pub fn workout_from_draft(draft: &WorkoutDraft, ftp: u16) -> Result<Workout, String> {
    if draft.name.trim().is_empty() {
        return Err("a workout needs a name".to_owned());
    }
    if draft.intervals.is_empty() {
        return Err("a workout needs at least one interval".to_owned());
    }
    let mut intervals = Vec::with_capacity(draft.intervals.len());
    for (index, row) in draft.intervals.iter().enumerate() {
        intervals.push(draft_interval(row, index, ftp)?);
    }
    let duration_secs = intervals
        .iter()
        .filter_map(|interval| interval.duration.time())
        .sum();
    Ok(Workout {
        intervals,
        meta: Meta {
            author: draft.author.clone(),
            name: draft.name.clone(),
            description: draft.description.clone(),
            category: draft.category.clone(),
            subcategory: draft.subcategory.clone(),
            sport_type: draft.sport_type.clone(),
            tags: draft.tags.clone(),
            duration_secs,
        },
    })
}

fn draft_interval(row: &DraftInterval, index: usize, ftp: u16) -> Result<Interval, String> {
    let label = format!("interval {}", index + 1);
    if !row.duration_s.is_finite() || row.duration_s <= 0.0 {
        return Err(format!("{label} needs a positive duration"));
    }
    let seconds = row.duration_s.trunc();
    let messages = draft_messages(&row.messages, seconds, &label)?;
    let target = domain_target(&row.target, ftp).map_err(|error| format!("{label}: {error}"))?;
    let steps = match row.kind {
        WorkoutStepKind::Warmup | WorkoutStepKind::Cooldown | WorkoutStepKind::Ramp => {
            let Some(end) = row.end_target.as_ref() else {
                return Err(format!("{label} is a ramp and needs an end target"));
            };
            let end = domain_target(end, ftp).map_err(|error| format!("{label} end: {error}"))?;
            let kind = match row.kind {
                WorkoutStepKind::Warmup => StepKind::Warmup,
                WorkoutStepKind::Cooldown => StepKind::Cooldown,
                _ => StepKind::Ramp,
            };
            vec![
                make_step(
                    kind,
                    StepBody {
                        duration: Duration::Time(seconds / 2.0),
                        target,
                        messages,
                    },
                ),
                make_step(
                    kind,
                    StepBody {
                        duration: Duration::Time(seconds / 2.0),
                        target: end,
                        messages: Vec::new(),
                    },
                ),
            ]
        }
        WorkoutStepKind::Interval => vec![make_step(
            StepKind::Interval,
            StepBody {
                duration: Duration::Time(seconds),
                target,
                messages,
            },
        )],
        WorkoutStepKind::Recovery => vec![make_step(
            StepKind::Recovery,
            StepBody {
                duration: Duration::Time(seconds),
                target,
                messages,
            },
        )],
        WorkoutStepKind::FreeRide => vec![make_step(
            StepKind::Steady,
            StepBody {
                duration: Duration::Time(seconds),
                target: DomainTarget::FreeRide,
                messages,
            },
        )],
        WorkoutStepKind::Steady => vec![make_step(
            StepKind::Steady,
            StepBody {
                duration: Duration::Time(seconds),
                target,
                messages,
            },
        )],
    };
    Ok(Interval {
        duration: Duration::Time(seconds),
        steps,
    })
}

fn make_step(kind: StepKind, body: StepBody) -> Step {
    match kind {
        StepKind::Warmup => Step::Warmup(body),
        StepKind::Cooldown => Step::Cooldown(body),
        StepKind::Interval => Step::Interval(body),
        StepKind::Recovery => Step::Recovery(body),
        StepKind::Ramp => Step::Ramp(body),
        StepKind::Steady => Step::Steady(body),
    }
}

fn draft_messages(
    messages: &[PlanMessage],
    interval_seconds: f64,
    label: &str,
) -> Result<Vec<TextEvent>, String> {
    let mut converted = Vec::with_capacity(messages.len());
    for message in messages {
        if message.message.trim().is_empty() {
            return Err(format!("{label} has an empty coach message"));
        }
        if !message.offset_s.is_finite()
            || message.offset_s < 0.0
            || message.offset_s >= interval_seconds
        {
            return Err(format!("{label} has a message outside the interval"));
        }
        converted.push(TextEvent {
            offset: message.offset_s,
            duration: message.duration_s,
            message: message.message.clone(),
        });
    }
    Ok(converted)
}

fn domain_target(target: &PlanTarget, ftp: u16) -> Result<DomainTarget, String> {
    let cadence = target.cadence_rpm.map(CadenceTarget::new);
    if !target.slope_percent.is_none_or(f32::is_finite)
        || !target.ftp_percent.is_none_or(f64::is_finite)
    {
        return Err("target is not a finite number".to_owned());
    }
    let power = match (target.ftp_percent, target.watts) {
        (Some(percent), _) => Some(PowerTarget::new(percent / 100.0)),
        (None, Some(watts)) if ftp > 0 => Some(PowerTarget::new(f64::from(watts) / f64::from(ftp))),
        (None, Some(_)) => {
            return Err("an absolute target needs an FTP in settings".to_owned());
        }
        (None, None) => None,
    };
    let slope = target
        .slope_percent
        .map(|percent| SlopeTarget::new(f64::from(percent)));
    Ok(match (power, slope) {
        (Some(power), Some(slope)) => DomainTarget::PowerAndSlope {
            power,
            slope,
            cadence,
        },
        (Some(power), None) => DomainTarget::Power { power, cadence },
        (None, Some(slope)) => DomainTarget::Slope { slope, cadence },
        (None, None) => match cadence {
            Some(cadence) => DomainTarget::Cadence(cadence),
            None => DomainTarget::FreeRide,
        },
    })
}
