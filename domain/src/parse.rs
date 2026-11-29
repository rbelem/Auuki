//! ZWO document to typed workout.
//!
//! The browser parser emits loose objects and fills missing attributes with
//! undefined. This port keeps the same timing rules but rejects values the
//! typed model cannot represent, so a bad file fails once, at the boundary,
//! instead of producing a workout that breaks the timer halfway through.

use crate::elements::{cooldown, free_ride, intervals_t, ramp, steady};
use crate::error::ParseError;
use crate::model::{Interval, Meta, StepKind, Workout};
use crate::xml::{self, Element};

/// Parse a ZWO document into a [Workout].
pub fn parse_zwo(input: &str) -> Result<Workout, ParseError> {
    let document = xml::parse_document(input)?;
    let root = if document.name.eq_ignore_ascii_case("workout_file") {
        &document
    } else {
        document
            .child("workout_file")
            .ok_or(ParseError::MissingElement("workout_file"))?
    };
    let workout_element = root
        .child("workout")
        .ok_or(ParseError::MissingElement("workout"))?;

    let mut intervals = Vec::new();
    for element in &workout_element.children {
        intervals.extend(parse_workout_element(element)?);
    }

    let mut meta = read_meta(root);
    meta.duration_secs = intervals
        .iter()
        .filter_map(|interval| interval.duration.time())
        .sum();

    Ok(Workout { intervals, meta })
}

fn read_meta(root: &Element) -> Meta {
    let mut meta = Meta::default();
    let set = |name: &str, target: &mut String| {
        if let Some(text) = text_of(root, name) {
            *target = text;
        }
    };
    set("author", &mut meta.author);
    set("name", &mut meta.name);
    set("description", &mut meta.description);
    set("category", &mut meta.category);
    set("subcategory", &mut meta.subcategory);
    set("sporttype", &mut meta.sport_type);
    set("tags", &mut meta.tags);
    meta
}

fn text_of(root: &Element, name: &str) -> Option<String> {
    let text = root.child(name)?.text_trimmed();
    (!text.is_empty()).then(|| text.to_string())
}

fn parse_workout_element(element: &Element) -> Result<Vec<Interval>, ParseError> {
    match element.name.to_ascii_lowercase().as_str() {
        "warmup" => ramp(element, StepKind::Warmup),
        "ramp" => ramp(element, StepKind::Ramp),
        "cooldown" => cooldown(element),
        "steadystate" => steady(element),
        "intervalst" => intervals_t(element),
        "freeride" => free_ride(element),
        // A text event only carries meaning through its parent effort.
        "textevent" => Ok(Vec::new()),
        _ => Err(ParseError::UnsupportedElement {
            element: element.name.clone(),
        }),
    }
}
