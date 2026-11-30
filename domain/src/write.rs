//! Typed workout to ZWO document.
//!
//! The writer is the inverse of [crate::parse_zwo] for every element the parser
//! supports: a steady state, a free ride, the three ramp elements and an
//! IntervalsT pair. Text events keep their offsets relative to the element, which
//! is what the parser reads back.
//!
//! parse(write(workout)) == workout is the contract the tests pin.

use crate::error::WriteError;
use crate::model::{
    CadenceTarget, Duration, Interval, PowerTarget, SlopeTarget, Step, StepKind, Target, TextEvent,
    Workout,
};

/// Serialise a workout as a ZWO document.
pub fn write_zwo(workout: &Workout) -> Result<String, WriteError> {
    let mut document = String::new();
    document.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    document.push_str("<workout_file>\n");
    write_meta(&mut document, workout);
    document.push_str("  <workout>\n");
    let mut index = 0;
    while index < workout.intervals.len() {
        index = write_interval(&mut document, &workout.intervals, index)?;
    }
    document.push_str("  </workout>\n");
    document.push_str("</workout_file>\n");
    Ok(document)
}

fn write_meta(out: &mut String, workout: &Workout) {
    let meta = &workout.meta;
    for (tag, value) in [
        ("author", &meta.author),
        ("name", &meta.name),
        ("description", &meta.description),
        ("category", &meta.category),
        ("subcategory", &meta.subcategory),
        ("sporttype", &meta.sport_type),
        ("tags", &meta.tags),
    ] {
        if value.is_empty() {
            continue;
        }
        out.push_str(&format!("  <{tag}>{}</{tag}>\n", escape(value)));
    }
}

fn write_interval(
    out: &mut String,
    intervals: &[Interval],
    index: usize,
) -> Result<usize, WriteError> {
    let interval = &intervals[index];
    let kind = interval.steps.first().map(Step::kind);
    match kind {
        Some(kind @ (StepKind::Warmup | StepKind::Cooldown | StepKind::Ramp)) => {
            write_ramp(out, interval, kind)?;
            Ok(index + 1)
        }
        Some(StepKind::Interval) if is_pair(intervals, index) => {
            write_intervals_t(out, interval, &intervals[index + 1])?;
            Ok(index + 2)
        }
        _ => {
            write_single(out, interval)?;
            Ok(index + 1)
        }
    }
}

/// A parsed IntervalsT is one Interval followed by one Recovery, each with a
/// single step and a load target. Any other shape is written as a steady state.
fn is_pair(intervals: &[Interval], index: usize) -> bool {
    let Some(next) = intervals.get(index + 1) else {
        return false;
    };
    let (on, off) = (&intervals[index], next);
    if on.steps.len() != 1 || off.steps.len() != 1 {
        return false;
    }
    if off.steps[0].kind() != StepKind::Recovery {
        return false;
    }
    if on.duration.time().is_none() || off.duration.time().is_none() {
        return false;
    }
    load(&on.steps[0].body().target).is_ok() && load(&off.steps[0].body().target).is_ok()
}

fn write_single(out: &mut String, interval: &Interval) -> Result<(), WriteError> {
    let Some(step) = interval.steps.first() else {
        return Err(WriteError::InvalidValue {
            element: "interval".to_owned(),
            reason: "has no step".to_owned(),
        });
    };
    let Duration::Time(seconds) = interval.duration else {
        return write_distance(out, interval);
    };
    if matches!(step.body().target, Target::FreeRide) {
        out.push_str(&format!(
            "    <FreeRide Duration=\"{}\">\n",
            number(seconds)
        ));
        write_text_events(out, interval_events(interval));
        out.push_str("    </FreeRide>\n");
        return Ok(());
    }
    let attributes = target_attributes(&step.body().target, "SteadyState")?;
    out.push_str(&format!(
        "    <SteadyState Duration=\"{}\"{attributes}>\n",
        number(seconds)
    ));
    write_text_events(out, interval_events(interval));
    out.push_str("    </SteadyState>\n");
    Ok(())
}

fn write_distance(out: &mut String, interval: &Interval) -> Result<(), WriteError> {
    let Duration::Distance(total) = interval.duration else {
        return Err(WriteError::UnsupportedDuration {
            element: "interval".to_owned(),
        });
    };
    if interval
        .steps
        .iter()
        .any(|step| step.body().duration.distance().is_none())
    {
        return Err(WriteError::UnsupportedDuration {
            element: "free ride".to_owned(),
        });
    }
    let mut track = Vec::new();
    for step in &interval.steps {
        let metres = step.body().duration.distance().unwrap_or(0.0);
        let slope = match &step.body().target {
            Target::Slope { slope, .. } | Target::PowerAndSlope { slope, .. } => slope.percent(),
            _ => 0.0,
        };
        track.push(format!("{},{}", number(slope), number(metres)));
    }
    out.push_str(&format!(
        "    <FreeRide Duration=\"{}\" Track=\"{}\">\n",
        number(total),
        track.join(",")
    ));
    out.push_str("    </FreeRide>\n");
    Ok(())
}

fn write_ramp(out: &mut String, interval: &Interval, kind: StepKind) -> Result<(), WriteError> {
    let Duration::Time(seconds) = interval.duration else {
        return Err(WriteError::UnsupportedDuration {
            element: "ramp".to_owned(),
        });
    };
    let element = match kind {
        StepKind::Warmup => "Warmup",
        StepKind::Cooldown => "Cooldown",
        _ => "Ramp",
    };
    let (first, last) = (
        interval.steps.first().expect("ramp has a first step"),
        interval.steps.last().expect("ramp has a last step"),
    );
    let (low, low_slope, low_cadence) = load(&first.body().target)?;
    let (high, high_slope, high_cadence) = load(&last.body().target)?;
    let (Some(low), Some(high)) = (low, high) else {
        return Err(WriteError::InvalidValue {
            element: element.to_owned(),
            reason: "a ramp needs a power at both ends".to_owned(),
        });
    };
    if low_slope.is_some() || high_slope.is_some() {
        return Err(WriteError::InvalidValue {
            element: element.to_owned(),
            reason: "ZWO ramps carry power only".to_owned(),
        });
    }
    let mut attributes = format!(
        " Duration=\"{}\" PowerLow=\"{}\" PowerHigh=\"{}\"",
        number(seconds),
        number(low.fraction()),
        number(high.fraction())
    );
    match (low_cadence, high_cadence) {
        (Some(low), Some(high)) if low.rpm() == high.rpm() => {
            attributes.push_str(&format!(" Cadence=\"{}\"", low.rpm()));
        }
        (Some(low), Some(high)) => {
            attributes.push_str(&format!(
                " CadenceLow=\"{}\" CadenceHigh=\"{}\"",
                low.rpm(),
                high.rpm()
            ));
        }
        _ => {}
    }
    out.push_str(&format!("    <{element}{attributes}>\n"));
    write_text_events(out, interval_events(interval));
    out.push_str(&format!("    </{element}>\n"));
    Ok(())
}

fn write_intervals_t(out: &mut String, on: &Interval, off: &Interval) -> Result<(), WriteError> {
    let on_seconds = on.duration.time().unwrap_or(0.0);
    let off_seconds = off.duration.time().unwrap_or(0.0);
    let (on_power, on_slope, on_cadence) = load(&on.steps[0].body().target)?;
    let (off_power, off_slope, off_cadence) = load(&off.steps[0].body().target)?;
    let mut attributes = format!(
        " Repeat=\"1\" OnDuration=\"{}\" OffDuration=\"{}\"",
        number(on_seconds),
        number(off_seconds)
    );
    push_load(&mut attributes, "On", on_power, on_slope, on_cadence);
    push_load(&mut attributes, "Off", off_power, off_slope, off_cadence);
    out.push_str(&format!("    <IntervalsT{attributes}>\n"));
    let mut events = interval_events(on);
    for (offset, message) in interval_events(off) {
        events.push((on_seconds + offset, message));
    }
    write_text_events(out, events);
    out.push_str("    </IntervalsT>\n");
    Ok(())
}

fn push_load(
    attributes: &mut String,
    prefix: &str,
    power: Option<PowerTarget>,
    slope: Option<SlopeTarget>,
    cadence: Option<CadenceTarget>,
) {
    if let Some(power) = power {
        attributes.push_str(&format!(" {prefix}Power=\"{}\"", number(power.fraction())));
    }
    if let Some(slope) = slope {
        attributes.push_str(&format!(" {prefix}Slope=\"{}\"", number(slope.percent())));
    }
    if let Some(cadence) = cadence {
        attributes.push_str(&format!(" {prefix}Cadence=\"{}\"", cadence.rpm()));
    }
}

fn target_attributes(target: &Target, element: &str) -> Result<String, WriteError> {
    let (power, slope, cadence) = load(target)?;
    let mut attributes = String::new();
    if let Some(power) = power {
        attributes.push_str(&format!(" Power=\"{}\"", number(power.fraction())));
    }
    if let Some(slope) = slope {
        attributes.push_str(&format!(" Slope=\"{}\"", number(slope.percent())));
    }
    if let Some(cadence) = cadence {
        attributes.push_str(&format!(" Cadence=\"{}\"", cadence.rpm()));
    }
    if attributes.is_empty() && !matches!(target, Target::FreeRide) {
        return Err(WriteError::UnsupportedTarget {
            element: element.to_owned(),
        });
    }
    Ok(attributes)
}

/// The three ZWO load attributes a target can carry.
type Load = (
    Option<PowerTarget>,
    Option<SlopeTarget>,
    Option<CadenceTarget>,
);

/// Split a target into the three ZWO load attributes. FreeRide has none and is
/// handled by its own element; a heart-rate target has no ZWO encoding.
fn load(target: &Target) -> Result<Load, WriteError> {
    Ok(match target {
        Target::Power { power, cadence } => (Some(*power), None, *cadence),
        Target::Slope { slope, cadence } => (None, Some(*slope), *cadence),
        Target::PowerAndSlope {
            power,
            slope,
            cadence,
        } => (Some(*power), Some(*slope), *cadence),
        Target::Cadence(cadence) => (None, None, Some(*cadence)),
        Target::FreeRide => (None, None, None),
        Target::Hr(_) => {
            return Err(WriteError::UnsupportedTarget {
                element: "SteadyState".to_owned(),
            });
        }
    })
}

/// Every message under an interval, with its offset measured from the interval.
fn interval_events(interval: &Interval) -> Vec<(f64, &TextEvent)> {
    let mut events = Vec::new();
    let mut start = 0.0;
    for step in &interval.steps {
        for message in &step.body().messages {
            events.push((start + message.offset, message));
        }
        start += step.body().duration.time().unwrap_or(0.0);
    }
    events
}

fn write_text_events(out: &mut String, events: Vec<(f64, &TextEvent)>) {
    for (offset, message) in events {
        let mut attributes = format!("timeoffset=\"{}\"", number(offset));
        if let Some(duration) = message.duration {
            attributes.push_str(&format!(" duration=\"{duration}\""));
        }
        out.push_str(&format!(
            "      <textevent {attributes} message=\"{}\"/>\n",
            escape(&message.message)
        ));
    }
}

/// Shortest round-trippable decimal, so parse(write(w)) keeps every f64.
fn number(value: f64) -> String {
    format!("{value}")
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}
