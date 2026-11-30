//! The workout library and its interval timeline, driven through the real core.
//!
//! Fixtures are real ZWO documents copied into a scratch directory, so the test
//! exercises the parser, the plan conversion and the wire without a fake service.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use auuki_protocol::{
    Command, ControlState, DraftInterval, PlanTarget, RecordingState, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, Target, UiEvent, WorkoutDraft, WorkoutLibrary, WorkoutState,
    WorkoutStepKind, WorkoutTimeline,
};
use auuki_service::service::{run_core_with_sync, CoreMsg, Paths};

const DIJON: &str = include_str!("fixtures/dijon.zwo");
const CHILI: &str = include_str!("fixtures/chili.zwo");
const MALFORMED: &str = include_str!("fixtures/malformed.zwo");
const THREE_STEP: &str = include_str!("fixtures/three_step.zwo");

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "auuki-workouts-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("scratch dir");
        Self { path }
    }

    fn write(&self, name: &str, contents: &str) {
        std::fs::write(self.path.join(name), contents).expect("fixture");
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
    last: Seq,
    initial_library: Option<WorkoutLibrary>,
    initial_snapshot: auuki_protocol::SessionSnapshot,
    _scratch: Scratch,
}

impl Harness {
    fn with_fixtures(tag: &str, fixtures: &[(&str, &str)]) -> Self {
        let scratch = Scratch::new(tag);
        for (name, contents) in fixtures {
            scratch.write(name, contents);
        }
        let (inbox, core) = mpsc::sync_channel(64);
        let path = scratch.path.clone();
        thread::spawn(move || {
            run_core_with_sync(
                core,
                Paths {
                    workouts: Some(path),
                    ..Paths::default()
                },
                None,
                None,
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
            last: Seq(0),
            initial_library: None,
            initial_snapshot: Default::default(),
            _scratch: scratch,
        };
        let snapshot = harness.next();
        let ServiceEventBody::Snapshot(snapshot) = snapshot.body else {
            panic!("attach must answer with a snapshot");
        };
        harness.initial_snapshot = snapshot;
        if !harness.initial_snapshot.workouts.workouts.is_empty() {
            let library = harness.next();
            let ServiceEventBody::Workouts(library) = library.body else {
                panic!("a non-empty library is published on attach");
            };
            harness.initial_library = Some(library);
        }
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

    /// Run one started second and return every event it produced, ending at Metrics.
    fn tick(&mut self, tick: u64) -> Vec<ServiceEvent> {
        self.inbox.send(CoreMsg::Tick { tick }).expect("tick");
        self.next_until(|body| matches!(body, ServiceEventBody::Metrics(_)))
    }

    fn select(&mut self, id: &str) -> Vec<ServiceEvent> {
        self.send(SessionCommand::SelectWorkout { id: id.to_owned() });
        self.next_until(|body| matches!(body, ServiceEventBody::Workouts(_)))
    }

    fn start(&mut self) -> Vec<ServiceEvent> {
        self.send(SessionCommand::StartWorkout);
        self.next_until(|body| matches!(body, ServiceEventBody::WorkoutTimeline(_)))
    }
}

fn timeline(events: &[ServiceEvent]) -> Option<&WorkoutTimeline> {
    events.iter().rev().find_map(|event| match &event.body {
        ServiceEventBody::WorkoutTimeline(timeline) => Some(timeline),
        _ => None,
    })
}

fn control(events: &[ServiceEvent]) -> Option<&ControlState> {
    events.iter().rev().find_map(|event| match &event.body {
        ServiceEventBody::Control(control) => Some(control),
        _ => None,
    })
}

fn workouts_event(events: &[ServiceEvent]) -> Option<&WorkoutLibrary> {
    events.iter().rev().find_map(|event| match &event.body {
        ServiceEventBody::Workouts(library) => Some(library),
        _ => None,
    })
}

#[test]
fn the_library_lists_every_file_and_reports_a_malformed_row() {
    let harness = Harness::with_fixtures(
        "library",
        &[
            ("dijon.zwo", DIJON),
            ("chili.zwo", CHILI),
            ("malformed.zwo", MALFORMED),
        ],
    );
    let library = harness
        .initial_library
        .as_ref()
        .expect("the attach published the library");

    let ids: Vec<&str> = library
        .workouts
        .iter()
        .map(|workout| workout.id.as_str())
        .collect();
    assert_eq!(ids, vec!["chili", "dijon", "malformed"]);
    assert_eq!(library.selected.as_deref(), Some("chili"));

    let dijon = library
        .workouts
        .iter()
        .find(|workout| workout.id == "dijon")
        .expect("dijon");
    assert_eq!(dijon.name, "Dijon");
    assert_eq!(dijon.category, "VO2 Max");
    assert_eq!(dijon.duration_s, 360.0);
    assert_eq!(dijon.plan.intervals.len(), 6);
    assert!(!dijon.selected);

    let broken = library
        .workouts
        .iter()
        .find(|workout| workout.id == "malformed")
        .expect("malformed row");
    assert!(
        broken
            .error
            .as_deref()
            .is_some_and(|error| error.contains("workout")),
        "a malformed file keeps its row and a readable error: {broken:?}"
    );
    assert!(broken.plan.intervals.is_empty());
}

#[test]
fn selecting_a_row_survives_a_new_attach() {
    let mut harness =
        Harness::with_fixtures("select", &[("dijon.zwo", DIJON), ("chili.zwo", CHILI)]);
    let events = harness.select("dijon");
    let library = workouts_event(&events).expect("selection event");
    assert_eq!(library.selected.as_deref(), Some("dijon"));
    assert!(library
        .workouts
        .iter()
        .find(|workout| workout.id == "dijon")
        .is_some_and(|workout| workout.selected));

    // A second client attaches and must see the same selection.
    let (tx, events) = mpsc::channel();
    harness
        .inbox
        .send(CoreMsg::Connected {
            id: 2,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");
    harness
        .inbox
        .send(CoreMsg::Client {
            id: 2,
            command: Command::Attach,
        })
        .expect("attach");
    let UiEvent::ServiceEvent(snapshot) = events
        .recv_timeout(Duration::from_secs(2))
        .expect("snapshot")
    else {
        panic!("detached");
    };
    let ServiceEventBody::Snapshot(snapshot) = snapshot.body else {
        panic!("expected a snapshot");
    };
    assert_eq!(snapshot.workouts.selected.as_deref(), Some("dijon"));
}

#[test]
fn an_empty_directory_is_an_empty_library() {
    let harness = Harness::with_fixtures("empty", &[]);
    assert!(
        harness.initial_library.is_none(),
        "an empty attach sends one snapshot"
    );
    assert!(harness.initial_snapshot.workouts.workouts.is_empty());
    assert_eq!(harness.initial_snapshot.workouts.selected, None);
}

#[test]
fn a_three_interval_plan_runs_end_to_end_on_the_tick() {
    let mut harness = Harness::with_fixtures("plan", &[("three_step.zwo", THREE_STEP)]);
    harness.select("three_step");
    let events = harness.start();

    assert!(
        events.iter().any(|event| matches!(
            event.body,
            ServiceEventBody::Recording(RecordingState::Started)
        )),
        "starting a workout starts the recording"
    );
    assert!(events
        .iter()
        .any(|event| matches!(event.body, ServiceEventBody::Workout(WorkoutState::Started))));
    let started = timeline(&events).expect("interval 0");
    assert_eq!(started.interval_index, 0);
    assert_eq!(started.plan.intervals[0].duration_s, 10.0);
    assert_eq!(started.plan.intervals[0].target.ftp_percent, Some(50.0));
    assert_eq!(
        started.auto_start_s,
        Some(3),
        "a pre-ride countdown runs first"
    );

    // The countdown is visible before the first interval.
    let events = harness.tick(1);
    assert_eq!(timeline(&events).and_then(|t| t.auto_start_s), Some(2));
    let events = harness.tick(2);
    assert_eq!(timeline(&events).and_then(|t| t.auto_start_s), Some(1));
    let events = harness.tick(3);
    let timeline_at_start = timeline(&events).expect("interval 0 clock");
    assert_eq!(timeline_at_start.auto_start_s, None);
    assert_eq!(timeline_at_start.interval_elapsed_s, 0.0);
    assert_eq!(
        control(&events).and_then(|control| control.target),
        Some(Target::Erg { watts: 100 }),
        "50 percent of the 200 W default FTP"
    );

    // The text event is up for its three seconds and then clears.
    let events = harness.tick(4);
    assert_eq!(
        timeline(&events).and_then(|t| t.text.clone()),
        Some("EASY".to_owned())
    );
    harness.tick(5);
    let events = harness.tick(6);
    assert_eq!(timeline(&events).and_then(|t| t.text.clone()), None);

    // The interval advances when its duration elapses and the next target is applied.
    let mut boundary = Vec::new();
    for tick in 7..=13 {
        boundary = harness.tick(tick);
    }
    let second = timeline(&boundary).expect("interval 1");
    assert_eq!(second.interval_index, 1);
    assert_eq!(
        control(&boundary).and_then(|control| control.target),
        Some(Target::Erg { watts: 200 })
    );

    // The third interval and the finish, all from ticks.
    let mut finished = Vec::new();
    for tick in 14..=60 {
        finished = harness.tick(tick);
        if timeline(&finished).is_some_and(|timeline| timeline.finished) {
            break;
        }
    }
    let end = timeline(&finished).expect("final timeline");
    assert_eq!(end.interval_index, 2);
    assert_eq!(end.interval_elapsed_s, 10.0);
    assert_eq!(end.interval_remaining_s, 0.0);
    assert!(end.finished);
    assert!(
        finished
            .iter()
            .any(|event| matches!(event.body, ServiceEventBody::Workout(WorkoutState::Done))),
        "finishing the last interval marks the workout done"
    );
}

#[test]
fn previous_interval_moves_back_and_applies_the_earlier_target() {
    let mut harness = Harness::with_fixtures("previous", &[("three_step.zwo", THREE_STEP)]);
    harness.select("three_step");
    harness.start();
    for tick in 1..=14 {
        harness.tick(tick);
    }

    harness.send(SessionCommand::PreviousInterval);
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::WorkoutTimeline(_)));
    let timeline = timeline(&events).expect("interval 0 again");
    assert_eq!(timeline.interval_index, 0);
    assert_eq!(
        control(&events).and_then(|control| control.target),
        Some(Target::Erg { watts: 100 })
    );
}

#[test]
fn lap_reaches_the_wire_and_the_timeline_index() {
    let mut harness = Harness::with_fixtures("lap", &[("three_step.zwo", THREE_STEP)]);
    harness.select("three_step");
    harness.start();
    for tick in 1..=4 {
        harness.tick(tick);
    }

    harness.send(SessionCommand::Lap);
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Lap(_)));
    assert!(matches!(
        &events.last().expect("lap").body,
        ServiceEventBody::Lap(_)
    ));
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::WorkoutTimeline(_)));
    assert_eq!(
        timeline(&events).map(|timeline| timeline.lap_index),
        Some(1)
    );
}

#[test]
fn a_new_client_restores_the_interval_clock() {
    let mut harness = Harness::with_fixtures("restore", &[("three_step.zwo", THREE_STEP)]);
    harness.select("three_step");
    harness.start();
    for tick in 1..=6 {
        harness.tick(tick);
    }

    let (tx, events) = mpsc::channel();
    harness
        .inbox
        .send(CoreMsg::Connected {
            id: 2,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");
    harness
        .inbox
        .send(CoreMsg::Client {
            id: 2,
            command: Command::Attach,
        })
        .expect("attach");
    let UiEvent::ServiceEvent(event) = events
        .recv_timeout(Duration::from_secs(2))
        .expect("snapshot")
    else {
        panic!("detached");
    };
    let ServiceEventBody::Snapshot(snapshot) = event.body else {
        panic!("expected a snapshot");
    };
    let timeline = snapshot.timeline.expect("restored timeline");
    assert_eq!(timeline.interval_index, 0);
    assert_eq!(timeline.interval_elapsed_s, 3.0);
    assert_eq!(timeline.interval_remaining_s, 7.0);
    assert_eq!(snapshot.workouts.selected.as_deref(), Some("three_step"));
}

fn draft(name: &str) -> WorkoutDraft {
    WorkoutDraft {
        id: None,
        name: name.to_owned(),
        author: "Auuki".to_owned(),
        description: "A saved workout".to_owned(),
        category: "Custom".to_owned(),
        subcategory: String::new(),
        sport_type: "bike".to_owned(),
        tags: String::new(),
        intervals: vec![DraftInterval {
            kind: WorkoutStepKind::Steady,
            duration_s: 60.0,
            target: PlanTarget {
                ftp_percent: Some(80.0),
                ..PlanTarget::default()
            },
            end_target: None,
            messages: Vec::new(),
        }],
    }
}

#[test]
fn the_editor_saves_a_new_workout_and_reopens_it() {
    let mut harness = Harness::with_fixtures("save", &[]);
    harness.send(SessionCommand::SaveWorkout(draft("Editor One")));
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Workouts(_)));
    let library = workouts_event(&events).expect("saved library");
    assert_eq!(library.workouts.len(), 1);
    let id = library.selected.clone().expect("the saved row is selected");
    assert_eq!(id, "Editor One");
    let saved = &library.workouts[0];
    assert_eq!(saved.name, "Editor One");
    assert_eq!(saved.plan.intervals.len(), 1);
    assert_eq!(saved.plan.intervals[0].target.ftp_percent, Some(80.0));

    // The file the service wrote parses again with the same plan.
    let document = std::fs::read_to_string(harness._scratch.path.join("Editor One.zwo"))
        .expect("the saved file");
    let reopened = auuki_domain::parse_zwo(&document).expect("the saved file parses");
    assert_eq!(reopened.meta.name, "Editor One");
    assert_eq!(reopened.intervals.len(), 1);

    // Editing the same row replaces the file instead of adding a second one.
    let mut edited = draft("Editor One +1");
    edited.id = Some(id);
    harness.send(SessionCommand::SaveWorkout(edited));
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Workouts(_)));
    let library = workouts_event(&events).expect("edited library");
    assert_eq!(library.workouts.len(), 1);
    assert_eq!(library.workouts[0].name, "Editor One +1");
}

#[test]
fn an_invalid_draft_is_rejected_before_a_file_is_written() {
    let mut harness = Harness::with_fixtures("invalid-save", &[]);
    harness.send(SessionCommand::SaveWorkout(draft("")));
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Error { .. }));
    assert!(
        matches!(&events.last().expect("error").body, ServiceEventBody::Error { message } if message.contains("name"))
    );
    let files: Vec<String> = std::fs::read_dir(&harness._scratch.path)
        .expect("library directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        files.is_empty(),
        "a rejected draft writes no file: {files:?}"
    );
}

#[test]
fn a_valid_import_lands_and_a_malformed_one_changes_nothing() {
    let mut harness = Harness::with_fixtures("import", &[]);
    harness.send(SessionCommand::LoadWorkout {
        name: "dijon.zwo".to_owned(),
        contents: DIJON.to_owned(),
    });
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Workouts(_)));
    let library = workouts_event(&events).expect("imported library");
    assert_eq!(library.workouts.len(), 1);
    assert_eq!(library.workouts[0].id, "dijon");
    assert_eq!(library.selected.as_deref(), Some("dijon"));

    harness.send(SessionCommand::LoadWorkout {
        name: "broken.zwo".to_owned(),
        contents: MALFORMED.to_owned(),
    });
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Error { .. }));
    assert!(
        matches!(&events.last().expect("error").body, ServiceEventBody::Error { message } if !message.is_empty())
    );

    // The library still holds only the valid file, and no broken.zwo was written.
    let files: Vec<String> = std::fs::read_dir(&harness._scratch.path)
        .expect("library directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, vec!["dijon.zwo".to_owned()]);
}
