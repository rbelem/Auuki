//! Planned workouts through the real core: refresh, today selection, adoption and start.
//!
//! The sync worker is not started. The test reads the request the core queues, then feeds a
//! calendar back exactly as the worker would, so the wire path is exercised without a socket.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use auuki_protocol::{
    Command, PlanInterval, PlanTarget, PlannedWorkout, PlannedWorkouts, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, SyncCommand, UiEvent, WorkoutPlan, WorkoutStepKind,
    WorkoutTimeline,
};
use auuki_service::service::{run_core_with_sync, CoreMsg, Paths};
use auuki_service::sync::runtime::Request as SyncRequest;

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "auuki-planned-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("scratch dir");
        Self { path }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    requests: mpsc::Receiver<SyncRequest>,
    last: Seq,
    _scratch: Scratch,
}

impl Harness {
    fn new(tag: &str) -> Self {
        let scratch = Scratch::new(tag);
        let (inbox, core) = mpsc::sync_channel(64);
        let (requests, request_rx) = mpsc::sync_channel(8);
        let path = scratch.path.clone();
        thread::spawn(move || {
            run_core_with_sync(
                core,
                Paths {
                    workouts: Some(path),
                    ..Paths::default()
                },
                None,
                Some(requests),
            )
        });
        let (tx, events) = mpsc::channel();
        inbox
            .send(CoreMsg::Connected {
                id: 1,
                tx,
                attached: Arc::new(AtomicBool::new(false)),
            })
            .expect("connect");
        inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::Attach,
            })
            .expect("attach");
        let mut harness = Self {
            inbox,
            events,
            requests: request_rx,
            last: Seq(0),
            _scratch: scratch,
        };
        let snapshot = harness.next();
        assert!(matches!(snapshot.body, ServiceEventBody::Snapshot(_)));
        harness
    }

    fn next(&mut self) -> ServiceEvent {
        let UiEvent::ServiceEvent(event) = self
            .events
            .recv_timeout(Duration::from_secs(2))
            .expect("event")
        else {
            panic!("service detached");
        };
        assert_eq!(event.seq, Seq(self.last.0 + 1), "seq must be contiguous");
        self.last = event.seq;
        event
    }

    fn next_until(&mut self, predicate: impl Fn(&ServiceEventBody) -> bool) -> Vec<ServiceEvent> {
        let mut events = Vec::new();
        for _ in 0..64 {
            let event = self.next();
            let matched = predicate(&event.body);
            events.push(event);
            if matched {
                return events;
            }
        }
        panic!("no matching event arrived");
    }

    fn send(&self, command: SessionCommand) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::SendCommand(command),
            })
            .expect("send command");
    }
}

fn planned() -> PlannedWorkout {
    PlannedWorkout {
        id: "i9001".to_owned(),
        date: "2026-11-30".to_owned(),
        name: "Sweet Spot".to_owned(),
        category: "WORKOUT".to_owned(),
        duration_s: 600.0,
        plan: WorkoutPlan {
            intervals: vec![PlanInterval {
                duration_s: 600.0,
                distance_m: None,
                kind: WorkoutStepKind::Steady,
                target: PlanTarget {
                    ftp_percent: Some(80.0),
                    ..PlanTarget::default()
                },
                end_target: None,
                messages: Vec::new(),
            }],
        },
        selected: true,
    }
}

#[test]
fn a_refresh_queues_a_calendar_request_and_publishes_loading() {
    let mut harness = Harness::new("refresh");
    harness
        .inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Sync(SyncCommand::RefreshPlanned),
        })
        .expect("refresh");
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Planned(_)));
    let planned = events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            ServiceEventBody::Planned(planned) => Some(planned),
            _ => None,
        })
        .expect("planned event");
    assert!(planned.loading);
    assert_eq!(
        harness
            .requests
            .recv_timeout(Duration::from_secs(2))
            .expect("request"),
        SyncRequest::RefreshPlanned
    );
}

#[test]
fn a_selected_planned_workout_is_adopted_and_starts_with_resolved_watts() {
    let mut harness = Harness::new("select");
    harness
        .inbox
        .send(CoreMsg::Planned(PlannedWorkouts {
            loading: false,
            error: None,
            workouts: vec![planned()],
            selected: Some("i9001".to_owned()),
        }))
        .expect("calendar");
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Planned(_)));
    assert!(events.iter().any(|event| matches!(
        &event.body,
        ServiceEventBody::Planned(planned) if planned.workouts.len() == 1
    )));

    harness.send(SessionCommand::SelectPlanned {
        id: "i9001".to_owned(),
    });
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Workouts(_)));
    let library = events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            ServiceEventBody::Workouts(library) => Some(library),
            _ => None,
        })
        .expect("library");
    assert_eq!(library.selected.as_deref(), Some("i9001"));
    assert!(library
        .workouts
        .iter()
        .any(|workout| workout.id == "i9001" && workout.selected));

    harness.send(SessionCommand::StartWorkout);
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::WorkoutTimeline(_)));
    let timeline = events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            ServiceEventBody::WorkoutTimeline(timeline) => Some(timeline),
            _ => None,
        })
        .expect("timeline");
    let WorkoutTimeline { plan, .. } = timeline;
    assert_eq!(plan.intervals.len(), 1);
    assert_eq!(plan.intervals[0].target.ftp_percent, Some(80.0));
    assert_eq!(
        plan.intervals[0].target.watts,
        Some(160),
        "80 percent of the default 200 W FTP"
    );
}

#[test]
fn a_planned_event_without_steps_is_reported_instead_of_started() {
    let mut harness = Harness::new("no-steps");
    let mut event = planned();
    event.plan = WorkoutPlan::default();
    harness
        .inbox
        .send(CoreMsg::Planned(PlannedWorkouts {
            loading: false,
            error: None,
            workouts: vec![event],
            selected: Some("i9001".to_owned()),
        }))
        .expect("calendar");
    harness.next_until(|body| matches!(body, ServiceEventBody::Planned(_)));
    harness.send(SessionCommand::SelectPlanned {
        id: "i9001".to_owned(),
    });
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Error { .. }));
    assert!(matches!(
        &events.last().expect("error").body,
        ServiceEventBody::Error { message } if message.contains("structured steps")
    ));
}
