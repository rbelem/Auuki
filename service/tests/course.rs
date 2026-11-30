//! Course mode through the real core: a FIT course is decoded, its grade is
//! driven from distance, and it hands the rider's target back at the end.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use auuki_fit::messages::{GLOBAL_COURSE, GLOBAL_RECORD};
use auuki_fit::{BaseType, DataMessage, Field, FitWriter, Scalar, Timestamp};
use auuki_protocol::{
    Command, ControlState, CourseState, Metrics, ServiceEventBody, SessionCommand, Target, UiEvent,
};
use auuki_service::service::{run_core_with, CoreMsg, Paths};

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("auuki-course-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A minimal FIT course: 300 m, climbing 10 %, flat, then descending 15 %.
fn course_bytes(name: &str) -> Vec<u8> {
    let mut writer = FitWriter::new();
    writer.push(&auuki_fit::messages::file_id(Timestamp::from_wire(0)));
    writer.push(&DataMessage {
        global: GLOBAL_COURSE,
        local: 5,
        fields: vec![Field::bytes(
            5,
            BaseType::String,
            [name.as_bytes(), &[0]].concat(),
        )],
    });
    for (distance, altitude) in [(0.0, 100.0), (100.0, 110.0), (200.0, 110.0), (300.0, 95.0)] {
        writer.push(&DataMessage {
            global: GLOBAL_RECORD,
            local: 3,
            fields: vec![
                Field::scalar(
                    5,
                    BaseType::U32,
                    Some(Scalar::U32((distance * 100.0) as u32)),
                ),
                Field::scalar(
                    2,
                    BaseType::U16,
                    Some(Scalar::U16(((altitude + 500.0) * 5.0) as u16)),
                ),
            ],
        });
    }
    writer.finish()
}

struct CourseHarness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    path: PathBuf,
    dir: PathBuf,
}

impl CourseHarness {
    fn start(name: &str) -> Self {
        let dir = scratch_dir(name);
        let path = dir.join("ride.fit");
        let (inbox, core) = mpsc::sync_channel(0);
        let core_path = path.clone();
        thread::spawn(move || {
            run_core_with(
                core,
                Paths {
                    state: None,
                    fit: Some(core_path),
                    credentials: None,
                    workouts: None,
                    activities: None,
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
        Self {
            inbox,
            events,
            path,
            dir,
        }
    }

    fn send(&self, command: SessionCommand) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::SendCommand(command),
            })
            .expect("command");
    }

    fn tick(&self, tick: u64) {
        self.inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }

    fn metrics(&self, metrics: Metrics) {
        self.inbox
            .send(CoreMsg::SensorSample(auuki_ble::SensorReading::Trainer {
                power_watts: metrics.power_watts,
                cadence_rpm: metrics.cadence_rpm,
                speed_kph: metrics.speed_kph,
                heart_rate_bpm: metrics.heart_rate_bpm,
            }))
            .expect("metrics");
    }

    /// Collect the events published so far. A short receive timeout covers the
    /// gap between a rendezvous send returning and the core handling it.
    fn drain(&mut self) -> Vec<ServiceEventBody> {
        let mut bodies = Vec::new();
        while let Ok(event) = self.events.recv_timeout(Duration::from_secs(1)) {
            if let UiEvent::ServiceEvent(event) = event {
                bodies.push(event.body);
            }
        }
        bodies
    }
}

impl Drop for CourseHarness {
    fn drop(&mut self) {
        let _ = self.inbox.send(CoreMsg::Shutdown);
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn course_grade(body: &ServiceEventBody) -> Option<f32> {
    match body {
        ServiceEventBody::Course(CourseState {
            grade_pct: Some(grade),
            ..
        }) => Some(*grade),
        _ => None,
    }
}

fn control_target(body: &ServiceEventBody) -> Option<Target> {
    match body {
        ServiceEventBody::Control(ControlState { target, .. }) => *target,
        _ => None,
    }
}

#[test]
fn a_course_drives_the_slope_from_distance_and_restores_the_target() {
    const GLOBAL_RECORD_NUMBER: u16 = 20;
    let mut harness = CourseHarness::start("drive");
    let path = harness.path.clone();

    harness.send(SessionCommand::SetTarget(Target::Erg { watts: 180 }));
    harness.send(SessionCommand::LoadCourse {
        bytes: course_bytes("Rolling"),
    });
    let loaded = harness.drain();
    assert!(
        loaded.iter().any(|body| matches!(
            body,
            ServiceEventBody::Course(CourseState {
                name: Some(name),
                active: true,
                ..
            }) if name == "Rolling"
        )),
        "the loaded course is named in the UI state"
    );
    assert!(
        loaded
            .iter()
            .filter_map(control_target)
            .any(|target| target == Target::Sim { grade_pct: 10.0 }),
        "the first segment's 10 percent is in force"
    );

    harness.send(SessionCommand::StartRecording);
    harness.metrics(Metrics {
        speed_kph: Some(36.0),
        ..Metrics::default()
    });
    for tick in 1..=13 {
        harness.tick(tick);
    }
    let events = harness.drain();
    let grades: Vec<f32> = events.iter().filter_map(course_grade).collect();
    assert!(
        grades.contains(&10.0) && grades.contains(&0.0),
        "the grade changed as distance advanced: {grades:?}"
    );

    // Ride to the end of the 300 m route. The saved ERG target comes back.
    for tick in 14..=32 {
        harness.tick(tick);
    }
    let events = harness.drain();
    assert!(
        events
            .iter()
            .filter_map(control_target)
            .any(|target| target == Target::Erg { watts: 180 }),
        "the pre-course target is restored when the course ends"
    );
    assert!(
        events.iter().any(|body| matches!(
            body,
            ServiceEventBody::Course(CourseState { active: false, .. })
        )),
        "the course reports that it is no longer driving"
    );

    harness.send(SessionCommand::StopRecording);
    let events = harness.drain();
    assert!(!events.is_empty());
    let bytes = std::fs::read(&path).expect("the ride wrote a FIT file");
    let file = auuki_fit::decode(&bytes).expect("the file decodes");
    let records: Vec<_> = file
        .records
        .iter()
        .filter(|record| record.global == GLOBAL_RECORD_NUMBER)
        .collect();
    assert!(
        records
            .iter()
            .any(|record| record.raw(9) == Some(&[0xE8, 0x03][..])),
        "the 10 percent first segment reached the FIT grade field"
    );
    assert!(
        records
            .iter()
            .any(|record| record.raw(9) == Some(&[0x00, 0x00][..])),
        "the flat segment reached the FIT grade field"
    );
}

#[test]
fn a_course_without_distance_or_altitude_is_a_clear_error() {
    let mut harness = CourseHarness::start("bad");
    harness.send(SessionCommand::LoadCourse {
        bytes: vec![1, 2, 3, 4],
    });
    let events = harness.drain();
    assert!(
        events.iter().any(|body| matches!(
            body,
            ServiceEventBody::Error { message } if message.contains("course")
        )),
        "a bad course is rejected with a visible error"
    );
}

#[test]
fn clearing_a_course_restores_the_manual_slope() {
    let mut harness = CourseHarness::start("clear");
    harness.send(SessionCommand::SetTarget(Target::Sim { grade_pct: 3.5 }));
    harness.send(SessionCommand::LoadCourse {
        bytes: course_bytes("Clearable"),
    });
    harness.drain();
    harness.send(SessionCommand::ClearCourse);
    let events = harness.drain();
    assert!(
        events
            .iter()
            .filter_map(control_target)
            .any(|target| target == Target::Sim { grade_pct: 3.5 }),
        "clearing the course gives the manual slope back"
    );
    assert!(
        events.iter().any(|body| matches!(
            body,
            ServiceEventBody::Course(CourseState { name: None, .. })
        )),
        "the course bar clears"
    );
}
