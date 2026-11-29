use auuki_domain::{Step, Target};

pub fn power(step: &Step) -> f64 {
    match &step.body().target {
        Target::Power { power, .. } | Target::PowerAndSlope { power, .. } => power.fraction(),
        other => panic!("step has no power target: {other:?}"),
    }
}

pub fn slope(step: &Step) -> Option<f64> {
    match &step.body().target {
        Target::Slope { slope, .. } | Target::PowerAndSlope { slope, .. } => Some(slope.percent()),
        _ => None,
    }
}

pub fn cadence(step: &Step) -> Option<u32> {
    match &step.body().target {
        Target::Power { cadence, .. }
        | Target::Slope { cadence, .. }
        | Target::PowerAndSlope { cadence, .. } => (*cadence).map(|value| value.rpm()),
        Target::Cadence(value) => Some(value.rpm()),
        _ => None,
    }
}

pub fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}
