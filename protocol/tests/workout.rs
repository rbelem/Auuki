//! Wire shapes for the workout library, timeline and editor draft.

use std::fmt::Debug;

use auuki_protocol::{
    Command, DraftInterval, PlanInterval, PlanMessage, PlanTarget, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, SessionSnapshot, UiEvent, WorkoutDraft, WorkoutLibrary,
    WorkoutMeta, WorkoutPlan, WorkoutStepKind, WorkoutSummary, WorkoutTimeline,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T) {
    let json = serde_json::to_value(&value).expect("serialize");
    let back: T = serde_json::from_value(json.clone()).expect("deserialize");
    assert_eq!(back, value, "json was {json}");
}

fn render<T: Serialize>(value: T) -> serde_json::Value {
    serde_json::to_value(value).expect("serialize")
}

fn plan() -> WorkoutPlan {
    WorkoutPlan {
        intervals: vec![
            PlanInterval {
                duration_s: 600.0,
                distance_m: None,
                kind: WorkoutStepKind::Warmup,
                target: PlanTarget {
                    ftp_percent: Some(55.0),
                    watts: Some(138),
                    ..PlanTarget::default()
                },
                end_target: Some(PlanTarget {
                    ftp_percent: Some(75.0),
                    watts: Some(188),
                    ..PlanTarget::default()
                }),
                messages: vec![PlanMessage {
                    offset_s: 30.0,
                    duration_s: Some(10),
                    message: "settle in".to_owned(),
                }],
            },
            PlanInterval {
                duration_s: 60.0,
                distance_m: None,
                kind: WorkoutStepKind::Interval,
                target: PlanTarget {
                    ftp_percent: Some(121.0),
                    watts: Some(302),
                    cadence_rpm: Some(95),
                    ..PlanTarget::default()
                },
                end_target: None,
                messages: Vec::new(),
            },
        ],
    }
}

fn library() -> WorkoutLibrary {
    WorkoutLibrary {
        workouts: vec![
            WorkoutSummary {
                id: "dijon".to_owned(),
                name: "Dijon".to_owned(),
                category: "VO2 Max".to_owned(),
                duration_s: 660.0,
                selected: true,
                error: None,
                meta: WorkoutMeta {
                    author: "Flux".to_owned(),
                    name: "Dijon".to_owned(),
                    description: "60/60".to_owned(),
                    category: "VO2 Max".to_owned(),
                    subcategory: String::new(),
                    sport_type: "bike".to_owned(),
                    tags: "vo2".to_owned(),
                },
                plan: plan(),
            },
            WorkoutSummary {
                id: "broken".to_owned(),
                name: "broken".to_owned(),
                category: String::new(),
                duration_s: 0.0,
                selected: false,
                error: Some("missing <workout> element".to_owned()),
                meta: WorkoutMeta {
                    name: "broken".to_owned(),
                    ..WorkoutMeta::default()
                },
                plan: WorkoutPlan::default(),
            },
        ],
        selected: Some("dijon".to_owned()),
    }
}

fn timeline() -> WorkoutTimeline {
    WorkoutTimeline {
        workout_id: "dijon".to_owned(),
        plan: plan(),
        interval_index: 0,
        interval_elapsed_s: 42.0,
        interval_remaining_s: 558.0,
        text: Some("settle in".to_owned()),
        auto_start_s: None,
        lap_index: 1,
        finished: false,
    }
}

#[test]
fn every_workout_command_round_trips() {
    for command in [
        SessionCommand::PreviousInterval,
        SessionCommand::NextInterval,
        SessionCommand::SelectWorkout {
            id: "dijon".to_owned(),
        },
        SessionCommand::LoadWorkout {
            name: "dijon.zwo".to_owned(),
            contents: "<workout_file/>".to_owned(),
        },
        SessionCommand::SaveWorkout(WorkoutDraft {
            id: Some("dijon".to_owned()),
            name: "Dijon".to_owned(),
            author: "Flux".to_owned(),
            description: "60/60".to_owned(),
            category: "VO2 Max".to_owned(),
            subcategory: String::new(),
            sport_type: "bike".to_owned(),
            tags: "vo2".to_owned(),
            intervals: vec![DraftInterval {
                kind: WorkoutStepKind::Steady,
                duration_s: 60.0,
                target: PlanTarget {
                    ftp_percent: Some(121.0),
                    watts: Some(302),
                    ..PlanTarget::default()
                },
                end_target: None,
                messages: vec![PlanMessage {
                    offset_s: 0.0,
                    duration_s: Some(10),
                    message: "go".to_owned(),
                }],
            }],
        }),
    ] {
        round_trip(Command::SendCommand(command));
    }
}

#[test]
fn every_workout_body_round_trips() {
    for body in [
        ServiceEventBody::Workouts(library()),
        ServiceEventBody::WorkoutTimeline(timeline()),
    ] {
        round_trip(UiEvent::ServiceEvent(ServiceEvent { seq: Seq(1), body }));
    }
}

#[test]
fn workout_wire_names_are_pinned() {
    assert_eq!(
        render(Command::SendCommand(SessionCommand::SelectWorkout {
            id: "dijon".to_owned()
        })),
        serde_json::json!({ "send_command": { "select_workout": { "id": "dijon" } } })
    );
    assert_eq!(
        render(Command::SendCommand(SessionCommand::PreviousInterval)),
        serde_json::json!({ "send_command": "previous_interval" })
    );
    assert_eq!(
        render(Command::SendCommand(SessionCommand::NextInterval)),
        serde_json::json!({ "send_command": "next_interval" })
    );
    assert_eq!(
        render(ServiceEventBody::Workouts(library())),
        serde_json::json!({
            "workouts": {
                "workouts": [
                    {
                        "id": "dijon",
                        "name": "Dijon",
                        "category": "VO2 Max",
                        "duration_s": 660.0,
                        "selected": true,
                        "error": null,
                        "meta": {
                            "author": "Flux",
                            "name": "Dijon",
                            "description": "60/60",
                            "category": "VO2 Max",
                            "subcategory": "",
                            "sport_type": "bike",
                            "tags": "vo2"
                        },
                        "plan": {
                            "intervals": [
                                {
                                    "duration_s": 600.0,
                                    "distance_m": null,
                                    "kind": "warmup",
                                    "target": {
                                        "ftp_percent": 55.0,
                                        "watts": 138,
                                        "slope_percent": null,
                                        "cadence_rpm": null
                                    },
                                    "end_target": {
                                        "ftp_percent": 75.0,
                                        "watts": 188,
                                        "slope_percent": null,
                                        "cadence_rpm": null
                                    },
                                    "messages": [
                                        {
                                            "offset_s": 30.0,
                                            "duration_s": 10,
                                            "message": "settle in"
                                        }
                                    ]
                                },
                                {
                                    "duration_s": 60.0,
                                    "distance_m": null,
                                    "kind": "interval",
                                    "target": {
                                        "ftp_percent": 121.0,
                                        "watts": 302,
                                        "slope_percent": null,
                                        "cadence_rpm": 95
                                    },
                                    "end_target": null,
                                    "messages": []
                                }
                            ]
                        }
                    },
                    {
                        "id": "broken",
                        "name": "broken",
                        "category": "",
                        "duration_s": 0.0,
                        "selected": false,
                        "error": "missing <workout> element",
                        "meta": {
                            "author": "",
                            "name": "broken",
                            "description": "",
                            "category": "",
                            "subcategory": "",
                            "sport_type": "",
                            "tags": ""
                        },
                        "plan": { "intervals": [] }
                    }
                ],
                "selected": "dijon"
            }
        })
    );
}

#[test]
fn a_snapshot_carries_the_library_and_the_timeline() {
    let snapshot = SessionSnapshot {
        workouts: library(),
        timeline: Some(timeline()),
        ..SessionSnapshot::default()
    };
    round_trip(snapshot.clone());
    let json = render(&snapshot);
    assert_eq!(json["workouts"]["selected"], "dijon");
    assert_eq!(json["timeline"]["interval_index"], 0);
    assert_eq!(json["timeline"]["interval_remaining_s"], 558.0);
}
