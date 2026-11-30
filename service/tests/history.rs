//! Recorded-ride history through the real core: unique FIT files, the index, the report
//! numbers, deletion and restart.
//!
//! A rendezvous channel makes every send a barrier: the stop has been handled and the file
//! written before the test reads it. The known ride uses fixed power, speed and heart rate, so
//! the summary and power-zone histogram have one honest expected value.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use auuki_ble::SensorReading;
use auuki_protocol::{
    ActivityHistory, ActivitySummary, Command, RecordingState, Seq, ServiceEvent, ServiceEventBody,
    SessionCommand, SessionSnapshot, Settings, UiEvent,
};
use auuki_service::service::{run_core_with_sync, CoreMsg, Paths};

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "auuki-history-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        Self { dir }
    }

    fn activities(&self) -> PathBuf {
        self.dir.join("activities")
    }

    fn state(&self) -> PathBuf {
        self.dir.join("session.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    last: Seq,
    initial: SessionSnapshot,
    _scratch: Arc<Scratch>,
}

impl Harness {
    fn new(scratch: Arc<Scratch>) -> Self {
        let (inbox, core) = mpsc::sync_channel(0);
        let state = scratch.state();
        let activities = scratch.activities();
        thread::spawn(move || {
            run_core_with_sync(
                core,
                Paths {
                    state: Some(state),
                    fit: None,
                    activities: Some(activities),
                    workouts: None,
                    credentials: None,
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
            initial: SessionSnapshot::default(),
            _scratch: scratch,
        };
        let snapshot = harness.next();
        let ServiceEventBody::Snapshot(snapshot) = snapshot.body else {
            panic!("attach must answer with a snapshot");
        };
        harness.initial = snapshot;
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
        for _ in 0..128 {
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

    fn sensor(&self, reading: SensorReading) {
        self.inbox
            .send(CoreMsg::SensorSample(reading))
            .expect("sensor");
    }

    fn tick(&self, tick: u64) {
        self.inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }

    /// Record a three-second ride at the given power and heart rate. A lap is marked after
    /// the second second when requested, so the report has two rows.
    fn ride(&mut self, powers: [i32; 3], heart_rates: [u32; 3], lap: bool) -> Vec<ServiceEvent> {
        self.send(SessionCommand::StartRecording);
        for (index, (power, heart_rate)) in powers.into_iter().zip(heart_rates).enumerate() {
            self.sensor(SensorReading::Trainer {
                power_watts: Some(power),
                cadence_rpm: Some(90),
                speed_kph: Some(36.0),
                heart_rate_bpm: Some(heart_rate),
            });
            self.tick(index as u64 + 1);
            if lap && index == 1 {
                self.send(SessionCommand::Lap);
            }
        }
        self.send(SessionCommand::StopRecording);
        self.next_until(|body| matches!(body, ServiceEventBody::Activities(_)))
    }
}

fn history(events: &[ServiceEvent]) -> Option<&ActivityHistory> {
    events.iter().rev().find_map(|event| match &event.body {
        ServiceEventBody::Activities(history) => Some(history),
        _ => None,
    })
}

fn known_ride(history: &ActivityHistory) -> &ActivitySummary {
    history
        .activities
        .iter()
        .find(|activity| activity.average_power_watts == Some(200))
        .expect("the known 100/200/300 W ride")
}

#[test]
fn two_rides_survive_a_restart_and_report_the_known_numbers() {
    let scratch = Arc::new(Scratch::new("restart"));
    let dir = scratch.activities();
    // The report uses the document's FTP, not a hard-coded number.
    auuki_service::settings::persist(
        &auuki_service::settings::path_beside(&scratch.state()),
        &Settings {
            ftp_watts: 250,
            ..Settings::default()
        },
    )
    .expect("settings");
    let mut harness = Harness::new(scratch.clone());

    let first = harness.ride([100, 200, 300], [100, 120, 140], true);
    let first_history = history(&first).expect("first activity");
    assert_eq!(first_history.activities.len(), 1);
    let first_id = first_history.activities[0].id.clone();
    let first_fit = first_history.activities[0]
        .fit
        .clone()
        .expect("the first FIT");

    let second = harness.ride([150, 160, 170], [130, 135, 138], false);
    let after = history(&second).expect("second activity");
    assert_eq!(after.activities.len(), 2);
    assert!(
        after
            .activities
            .iter()
            .any(|activity| activity.id == first_id),
        "the first ride is still listed"
    );
    assert_ne!(after.activities[0].id, first_id, "the newest ride is first");

    let known = known_ride(after);
    assert_eq!(known.duration_s, 3.0);
    assert_eq!(known.distance_m, 25.0);
    assert_eq!(known.average_power_watts, Some(200));
    assert_eq!(known.max_power_watts, Some(300));
    assert_eq!(known.average_heart_rate_bpm, Some(120));
    assert_eq!(known.max_heart_rate_bpm, Some(140));
    assert_eq!(
        known.power_zones_s,
        vec![1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        "at FTP 250: 100 W is zone 1, 200 W is zone 3, 300 W is zone 7"
    );
    assert_eq!(
        known.power_zones_s.iter().sum::<f64>(),
        known.duration_s,
        "the histogram matches the recorded time"
    );
    assert!(!known.laps.is_empty(), "the report has per-lap rows");
    assert!(known.laps.iter().all(|lap| lap.elapsed_s > 0.0));

    // The file exists under the activity directory, not at a fixed shared path.
    let fit = known.fit.as_ref().expect("a FIT path");
    assert!(fit.starts_with(&dir));
    assert!(fit.exists());
    assert!(dir.join("activities.json").exists());

    drop(harness);

    // A fresh core reads the same directory and answers with the same list.
    let restarted = Harness::new(scratch.clone());
    let restored = restarted.initial.history.clone();
    assert_eq!(restored.activities.len(), 2);
    assert!(restored.error.is_none());
    assert_eq!(
        restored.activities[0].id, after.activities[0].id,
        "the restart keeps newest first"
    );
    assert_eq!(known_ride(&restored).id, known.id);
    assert!(first_fit.exists(), "the earlier ride's FIT survived");
}

#[test]
fn deleting_a_ride_removes_its_fit_and_its_row() {
    let scratch = Arc::new(Scratch::new("delete"));
    let dir = scratch.activities();
    let mut harness = Harness::new(scratch.clone());
    let events = harness.ride([180, 180, 180], [120, 120, 120], false);
    let listed = history(&events).expect("activity");
    let activity = listed.activities[0].clone();
    let fit = activity.fit.clone().expect("a FIT path");
    assert!(fit.exists());

    harness.send(SessionCommand::DeleteActivity {
        id: activity.id.clone(),
    });
    let events = harness.next_until(|body| matches!(body, ServiceEventBody::Activities(_)));
    let remaining = history(&events).expect("remaining history");
    assert!(remaining.activities.is_empty());
    assert!(!fit.exists(), "the FIT file is gone");
    assert!(dir.join("activities.json").exists(), "the index remains");

    drop(harness);
    let restarted = Harness::new(scratch.clone());
    assert!(restarted.initial.history.activities.is_empty());
}

#[test]
fn a_missing_fit_is_reported_without_hiding_the_other_rides() {
    let scratch = Arc::new(Scratch::new("missing"));
    let mut harness = Harness::new(scratch.clone());
    harness.ride([100, 100, 100], [100, 100, 100], false);
    harness.ride([200, 200, 200], [120, 120, 120], false);
    assert!(
        harness.initial.history.activities.is_empty(),
        "the first snapshot is empty"
    );
    drop(harness);

    let restarted = Harness::new(scratch.clone());
    let restored = restarted.initial.history.clone();
    assert_eq!(restored.activities.len(), 2);
    let missing = restored
        .activities
        .first()
        .and_then(|activity| activity.fit.clone())
        .expect("a FIT path");
    std::fs::remove_file(&missing).expect("remove one FIT");
    drop(restarted);

    let restarted = Harness::new(scratch.clone());
    let history = restarted.initial.history.clone();
    assert_eq!(history.activities.len(), 2, "both rows are still shown");
    assert!(
        history
            .error
            .as_deref()
            .is_some_and(|error| error.contains("missing")),
        "the missing file is reported: {history:?}"
    );
}

#[test]
fn a_corrupt_index_is_reported_without_stopping_startup() {
    let scratch = Arc::new(Scratch::new("corrupt"));
    std::fs::create_dir_all(scratch.activities()).expect("activity dir");
    std::fs::write(scratch.activities().join("activities.json"), b"{not json")
        .expect("corrupt index");

    let harness = Harness::new(scratch);
    let history = harness.initial.history.clone();
    assert!(history.activities.is_empty());
    assert!(
        history
            .error
            .as_deref()
            .is_some_and(|error| error.contains("unreadable")),
        "the corrupt index is reported: {history:?}"
    );
}

#[test]
fn a_stopped_snapshot_still_points_at_the_last_ride() {
    let scratch = Arc::new(Scratch::new("snapshot"));
    let mut harness = Harness::new(scratch);
    harness.ride([210, 210, 210], [125, 125, 125], false);
    let events = harness.next_until(|body| {
        matches!(
            body,
            ServiceEventBody::Snapshot(snapshot) if snapshot.recording == RecordingState::Stopped
        )
    });
    let stopped = events
        .iter()
        .rev()
        .find_map(|event| match &event.body {
            ServiceEventBody::Snapshot(snapshot)
                if snapshot.recording == RecordingState::Stopped =>
            {
                Some(snapshot)
            }
            _ => None,
        })
        .expect("a stopped snapshot");
    assert!(stopped.activity.is_some());
    assert_eq!(stopped.history.activities.len(), 1);
}
