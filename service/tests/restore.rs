//! Crash recovery: a snapshot left by a dead process restores paused, and an unreadable one
//! starts a fresh session instead of failing to start.
//!
//! The pure test pins the resume policy; the restart test drives two real cores over the
//! message channel so the write on one side and the read on the other are both exercised.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auuki_protocol::{
    Command, RecordingState, ServiceEvent, ServiceEventBody, SessionCommand, SessionSnapshot,
    UiEvent, WorkoutState,
};
use auuki_service::restore::{restore, RestoreError};
use auuki_service::service::{run_core, CoreMsg};
use auuki_service::{transition, Event, Session, WatchStatus, WorkoutStatus};

#[test]
fn a_running_session_restores_paused_with_its_interval() {
    let mut session = transition(Session::new(), Event::UiWorkoutStart).0;
    session = transition(session, Event::NextInterval).0;
    session = transition(session, Event::NextInterval).0;
    assert_eq!(session.interval_index, 2);

    let bytes = serde_json::to_vec(&session).expect("serialize");
    let restored = restore(&bytes).expect("a legal snapshot restores");

    assert_eq!(restored.watch_status, WatchStatus::Paused);
    assert_eq!(
        restored.interval_index, 2,
        "the workout continues where it stopped"
    );
    assert_eq!(restored.workout_status, WorkoutStatus::WStarted);
}

#[test]
fn an_auto_paused_session_does_not_resume_itself_after_a_crash() {
    let mut auto_paused = transition(Session::new(), Event::UiWorkoutStart).0;
    for _ in 0..4 {
        auto_paused = transition(auto_paused, Event::PowerSample(0)).0;
    }
    assert_eq!(auto_paused.watch_status, WatchStatus::Paused);
    assert!(auto_paused.has_been_auto_paused);

    let restored = restore(&serde_json::to_vec(&auto_paused).expect("serialize"))
        .expect("a legal snapshot restores");
    assert_eq!(restored.watch_status, WatchStatus::Paused);
    assert!(
        !restored.has_been_auto_paused,
        "watch.js does not persist the latch, so only the rider may restart a restored ride"
    );
}

#[test]
fn a_corrupt_snapshot_is_rejected() {
    assert!(matches!(
        restore(b"not a session"),
        Err(RestoreError::Malformed(_))
    ));
}

#[test]
fn a_snapshot_that_breaks_an_invariant_is_rejected() {
    let session = transition(
        transition(Session::new(), Event::UiWorkoutStart).0,
        Event::NextInterval,
    )
    .0;
    let mut value = serde_json::to_value(&session).expect("serialize");
    // Paused + a stopped workout + a nonzero interval is the pair the model forbids.
    value["watchStatus"] = "paused".into();
    value["workoutStatus"] = "stopped".into();

    let bytes = serde_json::to_vec(&value).expect("serialize");
    assert_eq!(restore(&bytes), Err(RestoreError::Illegal));
}

#[test]
fn a_stopped_snapshot_starts_a_fresh_session() {
    let bytes = serde_json::to_vec(&Session::new()).expect("serialize");
    assert_eq!(restore(&bytes).expect("restore"), Session::new());
}

#[test]
fn a_restart_reads_the_snapshot_and_pauses_the_recording() {
    let path = unique_state_path();

    let (mut first, attached) = CoreHarness::open(Some(path.clone()));
    assert_eq!(attached.recording, RecordingState::Stopped);

    // StartWorkout both starts the workout and the recording; the reducer persists on the
    // way to publishing the two events.
    first.command(SessionCommand::StartWorkout);
    assert_eq!(
        first.next().body,
        ServiceEventBody::Recording(RecordingState::Started)
    );
    assert_eq!(
        first.next().body,
        ServiceEventBody::Workout(WorkoutState::Started)
    );
    first.shutdown();

    let persisted: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("state file")).expect("json");
    assert_eq!(
        persisted["watchStatus"], "started",
        "the dead process left a live recording on disk"
    );

    let (second, attached) = CoreHarness::open(Some(path.clone()));
    assert_eq!(
        attached.recording,
        RecordingState::Paused,
        "a crash must not leave the view claiming a ride is live"
    );
    assert_eq!(
        attached.workout,
        WorkoutState::Started,
        "the workout is resumable, only the recording paused"
    );
    second.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

#[test]
fn a_corrupt_state_file_starts_a_fresh_session() {
    let path = unique_state_path();
    std::fs::write(&path, "definitely not json").expect("write corrupt state");

    let (core, attached) = CoreHarness::open(Some(path.clone()));
    assert_eq!(attached.recording, RecordingState::Stopped);
    assert_eq!(attached.workout, WorkoutState::Stopped);
    core.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

/// The core driven over its message channel, with one attached subscriber.
struct CoreHarness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    handle: JoinHandle<()>,
    last_seq: u64,
}

impl CoreHarness {
    fn open(state: Option<PathBuf>) -> (Self, SessionSnapshot) {
        let (inbox, core) = mpsc::sync_channel(16);
        let handle = thread::spawn(move || run_core(core, state));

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
            handle,
            last_seq: 0,
        };
        let snapshot = match harness.next().body {
            ServiceEventBody::Snapshot(snapshot) => snapshot,
            other => panic!("Attach must answer with a snapshot, got {other:?}"),
        };
        (harness, snapshot)
    }

    fn command(&self, command: SessionCommand) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::SendCommand(command),
            })
            .expect("send command");
    }

    fn next(&mut self) -> ServiceEvent {
        let UiEvent::ServiceEvent(event) = self
            .events
            .recv_timeout(Duration::from_secs(2))
            .expect("event")
        else {
            panic!("service detached");
        };
        assert_eq!(event.seq.0, self.last_seq + 1, "seq must be contiguous");
        self.last_seq = event.seq.0;
        event
    }

    fn shutdown(self) {
        self.inbox.send(CoreMsg::Shutdown).expect("shutdown");
        self.handle.join().expect("core exits");
    }
}

fn unique_state_path() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("auuki-restore-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create dir");
    dir.join("state.json")
}
