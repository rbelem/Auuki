//! ZWO writer round trips: parse(write(workout)) equals the workout.

use auuki_domain::{
    parse_zwo, write_zwo, CadenceTarget, Duration, HrTarget, Interval, Meta, PowerTarget,
    SlopeTarget, Step, StepBody, Target, TextEvent, Workout, WriteError,
};

fn body(duration_s: f64, target: Target, messages: Vec<TextEvent>) -> StepBody {
    StepBody {
        duration: Duration::Time(duration_s),
        target,
        messages,
    }
}

fn text(offset: f64, message: &str, length: Option<u32>) -> TextEvent {
    TextEvent {
        offset,
        duration: length,
        message: message.to_owned(),
    }
}

fn meta(name: &str) -> Meta {
    Meta {
        author: "Auuki <test>".to_owned(),
        name: name.to_owned(),
        description: "Ride & recover".to_owned(),
        category: "Sweet Spot".to_owned(),
        subcategory: "Over/Under".to_owned(),
        sport_type: "bike".to_owned(),
        tags: "test".to_owned(),
        duration_secs: 0.0,
    }
}

/// Warmup, ramp, cooldown, steady power, steady slope, cadence-only, interval pair,
/// text events and a timed free ride.
fn every_element() -> Workout {
    let mut meta = meta("Everything & More <1>");
    meta.duration_secs = 30.0 + 30.0 + 30.0 + 20.0 + 15.0 + 10.0 + 40.0 + 20.0 + 60.0;
    Workout {
        meta,
        intervals: vec![
            Interval {
                duration: Duration::Time(30.0),
                steps: vec![
                    Step::Warmup(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.3),
                            cadence: Some(CadenceTarget::new(80)),
                        },
                        Vec::new(),
                    )),
                    Step::Warmup(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.45),
                            cadence: Some(CadenceTarget::new(85)),
                        },
                        Vec::new(),
                    )),
                    Step::Warmup(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.6),
                            cadence: Some(CadenceTarget::new(90)),
                        },
                        vec![text(5.0, "ramp up", Some(10))],
                    )),
                ],
            },
            Interval {
                duration: Duration::Time(30.0),
                steps: vec![
                    Step::Ramp(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.4),
                            cadence: Some(CadenceTarget::new(90)),
                        },
                        Vec::new(),
                    )),
                    Step::Ramp(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.55),
                            cadence: Some(CadenceTarget::new(93)),
                        },
                        Vec::new(),
                    )),
                    Step::Ramp(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.7),
                            cadence: Some(CadenceTarget::new(95)),
                        },
                        Vec::new(),
                    )),
                ],
            },
            Interval {
                duration: Duration::Time(30.0),
                steps: vec![
                    Step::Cooldown(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.6),
                            cadence: None,
                        },
                        Vec::new(),
                    )),
                    Step::Cooldown(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.45),
                            cadence: None,
                        },
                        Vec::new(),
                    )),
                    Step::Cooldown(body(
                        10.0,
                        Target::Power {
                            power: PowerTarget::new(0.3),
                            cadence: None,
                        },
                        Vec::new(),
                    )),
                ],
            },
            Interval {
                duration: Duration::Time(20.0),
                steps: vec![Step::Steady(body(
                    20.0,
                    Target::Power {
                        power: PowerTarget::new(0.88),
                        cadence: Some(CadenceTarget::new(85)),
                    },
                    vec![text(0.0, "hold steady", Some(20))],
                ))],
            },
            Interval {
                duration: Duration::Time(15.0),
                steps: vec![Step::Steady(body(
                    15.0,
                    Target::PowerAndSlope {
                        power: PowerTarget::new(0.9),
                        slope: SlopeTarget::new(2.5),
                        cadence: None,
                    },
                    Vec::new(),
                ))],
            },
            Interval {
                duration: Duration::Time(10.0),
                steps: vec![Step::Steady(body(
                    10.0,
                    Target::Cadence(CadenceTarget::new(90)),
                    Vec::new(),
                ))],
            },
            Interval {
                duration: Duration::Time(40.0),
                steps: vec![Step::Interval(body(
                    40.0,
                    Target::Power {
                        power: PowerTarget::new(1.21),
                        cadence: Some(CadenceTarget::new(95)),
                    },
                    vec![text(0.0, "on", Some(10))],
                ))],
            },
            Interval {
                duration: Duration::Time(20.0),
                steps: vec![Step::Recovery(body(
                    20.0,
                    Target::Power {
                        power: PowerTarget::new(0.7),
                        cadence: None,
                    },
                    vec![text(2.0, "off", None)],
                ))],
            },
            Interval {
                duration: Duration::Time(60.0),
                steps: vec![Step::Steady(body(60.0, Target::FreeRide, Vec::new()))],
            },
        ],
    }
}

#[test]
fn every_supported_element_round_trips() {
    let workout = every_element();
    let document = write_zwo(&workout).expect("write");
    let parsed = parse_zwo(&document).expect("parse what the writer produced");
    assert_eq!(
        parsed, workout,
        "the writer and parser disagree on:\n{document}"
    );
}

#[test]
fn a_single_slice_ramp_round_trips() {
    let document = r#"<workout_file><name>Short</name><workout><Warmup Duration="10" PowerLow="0.4" PowerHigh="0.5"/><Cooldown Duration="10" PowerLow="0.5" PowerHigh="0.4"/></workout></workout_file>"#;
    let workout = parse_zwo(document).expect("parse");
    assert_eq!(workout.intervals[0].steps.len(), 1);
    let written = write_zwo(&workout).expect("write");
    assert_eq!(parse_zwo(&written).expect("parse"), workout);
}

#[test]
fn a_distance_free_ride_round_trips() {
    let document = r#"<workout_file><name>Track</name><workout><FreeRide Duration="100" Track="1,50,2,50"/></workout></workout_file>"#;
    let workout = parse_zwo(document).expect("parse");
    let written = write_zwo(&workout).expect("write");
    assert_eq!(parse_zwo(&written).expect("parse"), workout);
}

#[test]
fn text_events_keep_their_step_and_offset() {
    let document = concat!(
        "<workout_file><name>Text</name><workout>",
        r#"<SteadyState Duration="20" Power="0.8"><textevent timeoffset="5" duration="5" message="five &amp; more"/><textevent timeoffset="12" message="twelve"/></SteadyState>"#,
        r#"<IntervalsT Repeat="2" OnDuration="10" OffDuration="5" OnPower="1.2" OffPower="0.6"><textevent timeoffset="2" message="on"/><textevent timeoffset="12" message="off"/></IntervalsT>"#,
        "</workout></workout_file>"
    );
    let workout = parse_zwo(document).expect("parse");
    let written = write_zwo(&workout).expect("write");
    let again = parse_zwo(&written).expect("parse");
    assert_eq!(again, workout);
}

#[test]
fn a_heart_rate_target_is_rejected() {
    let workout = Workout {
        meta: meta("HR"),
        intervals: vec![Interval {
            duration: Duration::Time(10.0),
            steps: vec![Step::Steady(body(
                10.0,
                Target::Hr(HrTarget::new(150)),
                Vec::new(),
            ))],
        }],
    };
    assert!(matches!(
        write_zwo(&workout),
        Err(WriteError::UnsupportedTarget { .. })
    ));
}
