//! One builder per ZWO workout element.
//!
//! Each builder returns the intervals that element expands to. A steady state
//! or a ramp is one interval. An IntervalsT is two intervals per repeat. The
//! text-event assignment runs after expansion because an event offset is
//! measured from the start of the element, not from the interval.

use crate::error::ParseError;
use crate::model::{
    CadenceTarget, Duration, Interval, PowerTarget, SlopeTarget, Step, StepBody, StepKind, Target,
    TextEvent,
};
use crate::xml::Element;

/// The browser parser slices every ramp into steps of this many seconds.
const RAMP_SLICE_SECS: f64 = 10.0;

pub(crate) fn ramp(element: &Element, kind: StepKind) -> Result<Vec<Interval>, ParseError> {
    let duration = required_seconds(element, "Duration")?;
    let power = number(element, "Power")?;
    let low = number(element, "PowerLow")?.or(power);
    let high = number(element, "PowerHigh")?.or(power);
    let (Some(low), Some(high)) = (low, high) else {
        return Err(ParseError::UnsupportedTarget {
            element: element.name.clone(),
        });
    };

    let slice_count = ramp_slice_count(element, duration)?;
    let power_step = if slice_count > 1 {
        (high - low) / f64::from(slice_count - 1)
    } else {
        0.0
    };

    let cadence = ramp_cadence(element)?;
    let cadence_step = match cadence {
        Some(CadenceMode::Rise { low, high }) if slice_count > 1 => {
            (high - low) / f64::from(slice_count - 1)
        }
        _ => 0.0,
    };
    let mut step_power = low;
    let mut step_cadence = match cadence {
        Some(CadenceMode::Fixed(rpm)) => Some(f64::from(rpm)),
        Some(CadenceMode::Rise { low, .. }) => Some(low),
        None => None,
    };

    let mut steps = Vec::with_capacity(slice_count as usize);
    for _ in 0..slice_count {
        let target = Target::Power {
            power: PowerTarget::new(round_cents(step_power)),
            cadence: match cadence {
                Some(CadenceMode::Fixed(rpm)) => Some(CadenceTarget::new(rpm)),
                Some(CadenceMode::Rise { .. }) => Some(CadenceTarget::new(
                    step_cadence.unwrap_or(0.0).round() as u32,
                )),
                None => None,
            },
        };
        steps.push(make_step(kind, Duration::Time(RAMP_SLICE_SECS), target));
        step_power += power_step;
        if let Some(cadence) = step_cadence.as_mut() {
            *cadence += cadence_step;
        }
    }

    finish(
        element,
        vec![Interval {
            duration: Duration::Time(duration),
            steps,
        }],
    )
}

pub(crate) fn cooldown(element: &Element) -> Result<Vec<Interval>, ParseError> {
    let duration = required_seconds(element, "Duration")?;
    let first = number(element, "PowerLow")?;
    let last = number(element, "PowerHigh")?;
    let (Some(first), Some(last)) = (first, last) else {
        return Err(ParseError::UnsupportedTarget {
            element: element.name.clone(),
        });
    };

    let slice_count = ramp_slice_count(element, duration)?;
    let step = if slice_count > 1 {
        (first - last) / f64::from(slice_count - 1)
    } else {
        0.0
    };
    let mut power = first;
    let mut steps = Vec::with_capacity(slice_count as usize);
    for _ in 0..slice_count {
        let target = Target::Power {
            power: PowerTarget::new(round_cents(power)),
            cadence: None,
        };
        steps.push(make_step(
            StepKind::Cooldown,
            Duration::Time(RAMP_SLICE_SECS),
            target,
        ));
        power -= step;
    }

    finish(
        element,
        vec![Interval {
            duration: Duration::Time(duration),
            steps,
        }],
    )
}

pub(crate) fn steady(element: &Element) -> Result<Vec<Interval>, ParseError> {
    let duration = required_seconds(element, "Duration")?;
    let power = number(element, "Power")?;
    let power_low = number(element, "PowerLow")?;
    let power_high = number(element, "PowerHigh")?;
    let slope = number(element, "Slope")?;
    let cadence = steady_cadence(element)?;
    let power = power.or_else(|| average(power_low, power_high));

    let target = load_target(power, slope, cadence).unwrap_or(Target::Power {
        power: PowerTarget::new(0.0),
        cadence: None,
    });

    finish(
        element,
        vec![Interval {
            duration: Duration::Time(duration),
            steps: vec![make_step(
                StepKind::Steady,
                Duration::Time(duration),
                target,
            )],
        }],
    )
}

pub(crate) fn intervals_t(element: &Element) -> Result<Vec<Interval>, ParseError> {
    let repeat = integer(element, "Repeat")?.unwrap_or(1);
    let on_seconds = required_seconds(element, "OnDuration")?;
    let off_seconds = required_seconds(element, "OffDuration")?;

    let on_cadence = integer(element, "Cadence")?.or(integer(element, "OnCadence")?);
    let off_cadence = integer(element, "CadenceResting")?.or(integer(element, "OffCadence")?);
    let on_target = load_target(
        number(element, "OnPower")?,
        number(element, "OnSlope")?,
        on_cadence,
    )
    .ok_or_else(|| ParseError::UnsupportedTarget {
        element: element.name.clone(),
    })?;
    let off_target = load_target(
        number(element, "OffPower")?,
        number(element, "OffSlope")?,
        off_cadence,
    )
    .ok_or_else(|| ParseError::UnsupportedTarget {
        element: element.name.clone(),
    })?;

    let mut intervals = Vec::with_capacity(repeat as usize * 2);
    for _ in 0..repeat {
        intervals.push(Interval {
            duration: Duration::Time(on_seconds),
            steps: vec![make_step(
                StepKind::Interval,
                Duration::Time(on_seconds),
                on_target.clone(),
            )],
        });
        intervals.push(Interval {
            duration: Duration::Time(off_seconds),
            steps: vec![make_step(
                StepKind::Recovery,
                Duration::Time(off_seconds),
                off_target.clone(),
            )],
        });
    }

    finish(element, intervals)
}

pub(crate) fn free_ride(element: &Element) -> Result<Vec<Interval>, ParseError> {
    let duration = seconds(element, "Duration")?.unwrap_or(1.0);
    let sim = list(element, "Sim")?;
    let track = list(element, "Track")?;

    let intervals = if let Some(sim) = sim {
        let pairs = pairs(element, "Sim", &sim)?;
        let mut steps = Vec::with_capacity(pairs.len() + 1);
        let mut total = 0.0;
        for (slope, seconds) in pairs {
            total += seconds;
            steps.push(make_step(
                StepKind::Steady,
                Duration::Time(seconds),
                free_ride_slope(slope),
            ));
        }
        if total < duration {
            steps.push(make_step(
                StepKind::Steady,
                Duration::Time(duration - total),
                free_ride_slope(0.0),
            ));
        }
        vec![Interval {
            duration: Duration::Time(total.max(duration)),
            steps,
        }]
    } else if let Some(track) = track {
        let pairs = pairs(element, "Track", &track)?;
        let mut steps = Vec::with_capacity(pairs.len());
        let mut total = 0.0;
        for (slope, meters) in pairs {
            total += meters;
            steps.push(make_step(
                StepKind::Steady,
                Duration::Distance(meters),
                free_ride_slope(slope),
            ));
        }
        vec![Interval {
            duration: Duration::Distance(total),
            steps,
        }]
    } else {
        vec![Interval {
            duration: Duration::Time(duration),
            steps: vec![make_step(
                StepKind::Steady,
                Duration::Time(duration),
                Target::FreeRide,
            )],
        }]
    };

    finish(element, intervals)
}

fn free_ride_slope(slope: f64) -> Target {
    Target::PowerAndSlope {
        power: PowerTarget::new(0.0),
        slope: SlopeTarget::new(slope),
        cadence: None,
    }
}

fn finish(element: &Element, mut intervals: Vec<Interval>) -> Result<Vec<Interval>, ParseError> {
    assign_messages(&mut intervals, &read_text_events(element)?);
    Ok(intervals)
}

fn make_step(kind: StepKind, duration: Duration, target: Target) -> Step {
    let body = StepBody {
        duration,
        target,
        messages: Vec::new(),
    };
    match kind {
        StepKind::Warmup => Step::Warmup(body),
        StepKind::Cooldown => Step::Cooldown(body),
        StepKind::Interval => Step::Interval(body),
        StepKind::Recovery => Step::Recovery(body),
        StepKind::Ramp => Step::Ramp(body),
        StepKind::Steady => Step::Steady(body),
    }
}

fn ramp_slice_count(element: &Element, duration: f64) -> Result<u32, ParseError> {
    let slices = (duration / RAMP_SLICE_SECS).trunc();
    if slices < 1.0 {
        return Err(ParseError::InvalidDuration {
            element: element.name.clone(),
            value: format!("{duration}"),
            reason: "a ramp or cooldown needs at least one 10 second slice",
        });
    }
    Ok(slices as u32)
}

#[derive(Clone, Copy)]
enum CadenceMode {
    Fixed(u32),
    Rise { low: f64, high: f64 },
}

fn ramp_cadence(element: &Element) -> Result<Option<CadenceMode>, ParseError> {
    let low = integer(element, "CadenceLow")?;
    let high = integer(element, "CadenceHigh")?;
    if let (Some(low), Some(high)) = (low, high) {
        return Ok(Some(CadenceMode::Rise {
            low: f64::from(low),
            high: f64::from(high),
        }));
    }
    Ok(integer(element, "Cadence")?.map(CadenceMode::Fixed))
}

fn steady_cadence(element: &Element) -> Result<Option<u32>, ParseError> {
    let cadence = integer(element, "Cadence")?;
    let low = integer(element, "CadenceLow")?;
    let high = integer(element, "CadenceHigh")?;
    if cadence.is_none() && (low.is_some() || high.is_some()) {
        let values: Vec<u32> = [low, high].into_iter().flatten().collect();
        let average = values.iter().sum::<u32>() as f64 / values.len() as f64;
        return Ok(Some(average.round() as u32));
    }
    Ok(cadence)
}

fn load_target(power: Option<f64>, slope: Option<f64>, cadence: Option<u32>) -> Option<Target> {
    let cadence = cadence.map(CadenceTarget::new);
    match (power, slope) {
        (Some(power), Some(slope)) => Some(Target::PowerAndSlope {
            power: PowerTarget::new(power),
            slope: SlopeTarget::new(slope),
            cadence,
        }),
        (Some(power), None) => Some(Target::Power {
            power: PowerTarget::new(power),
            cadence,
        }),
        (None, Some(slope)) => Some(Target::Slope {
            slope: SlopeTarget::new(slope),
            cadence,
        }),
        (None, None) => cadence.map(Target::Cadence),
    }
}

fn average(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    match (left, right) {
        (Some(left), Some(right)) => Some((left + right) / 2.0),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn round_cents(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn number(element: &Element, attribute: &str) -> Result<Option<f64>, ParseError> {
    match element.attribute(attribute) {
        Some(raw) => parse_number(element, attribute, raw).map(Some),
        None => Ok(None),
    }
}

fn parse_number(element: &Element, attribute: &str, raw: &str) -> Result<f64, ParseError> {
    let value = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| ParseError::InvalidNumber {
            element: element.name.clone(),
            attribute: attribute.to_string(),
            value: raw.to_string(),
        })?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ParseError::InvalidNumber {
            element: element.name.clone(),
            attribute: attribute.to_string(),
            value: raw.to_string(),
        })
    }
}

fn seconds(element: &Element, attribute: &str) -> Result<Option<f64>, ParseError> {
    let Some(value) = number(element, attribute)? else {
        return Ok(None);
    };
    if value < 0.0 {
        return Err(ParseError::InvalidDuration {
            element: element.name.clone(),
            value: value.to_string(),
            reason: "duration cannot be negative",
        });
    }
    Ok(Some(value.trunc()))
}

fn required_seconds(element: &Element, attribute: &'static str) -> Result<f64, ParseError> {
    seconds(element, attribute)?.ok_or(ParseError::MissingAttribute {
        element: element.name.clone(),
        attribute,
    })
}

fn integer(element: &Element, attribute: &str) -> Result<Option<u32>, ParseError> {
    let Some(value) = number(element, attribute)? else {
        return Ok(None);
    };
    if value < 0.0 || value > f64::from(u32::MAX) {
        return Err(ParseError::InvalidNumber {
            element: element.name.clone(),
            attribute: attribute.to_string(),
            value: value.to_string(),
        });
    }
    Ok(Some(value.trunc() as u32))
}

fn list(element: &Element, attribute: &str) -> Result<Option<Vec<f64>>, ParseError> {
    let Some(raw) = element.attribute(attribute) else {
        return Ok(None);
    };
    let mut values = Vec::new();
    for token in raw.split(',') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let Ok(value) = token.parse::<f64>() else {
            // The browser parser skips tokens it cannot read.
            continue;
        };
        if !value.is_finite() {
            continue;
        }
        if value < 0.0 {
            return Err(ParseError::InvalidAttribute {
                element: element.name.clone(),
                attribute: attribute.to_string(),
                reason: "values cannot be negative",
            });
        }
        values.push(value);
    }
    Ok(Some(values))
}

fn pairs(
    element: &Element,
    attribute: &str,
    values: &[f64],
) -> Result<Vec<(f64, f64)>, ParseError> {
    if !values.len().is_multiple_of(2) {
        return Err(ParseError::InvalidAttribute {
            element: element.name.clone(),
            attribute: attribute.to_string(),
            reason: "expected slope,value pairs",
        });
    }
    let mut pairs = Vec::new();
    for i in (0..values.len()).step_by(2) {
        pairs.push((values[i], values[i + 1]));
    }
    Ok(pairs)
}

struct RawTextEvent {
    offset: f64,
    duration: Option<u32>,
    message: String,
}

fn read_text_events(element: &Element) -> Result<Vec<RawTextEvent>, ParseError> {
    let mut events = Vec::new();
    for child in &element.children {
        if !child.name.eq_ignore_ascii_case("textevent") {
            continue;
        }
        let Some(offset) = text_event_number(child, "timeoffset")? else {
            // The browser parser drops an event with no offset.
            continue;
        };
        let duration =
            text_event_number(child, "duration")?.map(|value| value.max(0.0).trunc() as u32);
        let message = child
            .attribute("message")
            .or_else(|| child.attribute_ignore_ascii_case("message"))
            .unwrap_or("")
            .to_string();
        events.push(RawTextEvent {
            offset,
            duration,
            message,
        });
    }
    Ok(events)
}

fn text_event_number(element: &Element, attribute: &str) -> Result<Option<f64>, ParseError> {
    match element
        .attribute(attribute)
        .or_else(|| element.attribute_ignore_ascii_case(attribute))
    {
        Some(raw) => parse_number(element, attribute, raw).map(Some),
        None => Ok(None),
    }
}

fn assign_messages(intervals: &mut [Interval], events: &[RawTextEvent]) {
    if events.is_empty() {
        return;
    }

    let mut cursor = 0.0;
    for interval in intervals {
        for step in &mut interval.steps {
            let Duration::Time(seconds) = step.body().duration else {
                // A distance step has no clock, so it cannot host a timed message.
                continue;
            };
            let start = cursor;
            let end = start + seconds;

            let messages: Vec<TextEvent> = events
                .iter()
                .filter(|event| event.offset >= start && event.offset < end)
                .map(|event| TextEvent {
                    offset: event.offset - start,
                    duration: event.duration,
                    message: event.message.clone(),
                })
                .collect();

            if !messages.is_empty() {
                step.body_mut().messages = messages;
            }
            cursor = end;
        }
    }
}
