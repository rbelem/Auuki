//! The settings document end to end: validation, persistence beside the session, restart,
//! and the two switches the reducer reads.
//!
//! Drives the real core over its message channel, so the test pins the translation and the
//! file it writes, not a re-implementation.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auuki_protocol::{
    Command, RecordingState, ServiceEvent, ServiceEventBody, SessionCommand, Settings,
    SettingsPatch, Theme, TileSelection, UiEvent, Units, WorkoutState,
};
use auuki_service::service::{run_core, CoreMsg};

fn changed() -> Settings {
    Settings {
        ftp_watts: 312,
        weight_kg: 81.5,
        units: Units::Imperial,
        theme: Theme::Light,
        volume: 0,
        auto_start: false,
        auto_pause: true,
        tiles: TileSelection {
            power: 1,
            heart_rate: 2,
            cadence: 3,
            target: 1,
            small_stat: 2,
        },
    }
}

fn patch_from(settings: &Settings) -> SettingsPatch {
    SettingsPatch {
        ftp_watts: Some(settings.ftp_watts),
        weight_kg: Some(settings.weight_kg),
        units: Some(settings.units),
        theme: Some(settings.theme),
        volume: Some(settings.volume),
        auto_start: Some(settings.auto_start),
        auto_pause: Some(settings.auto_pause),
        tiles: Some(settings.tiles),
    }
}

#[test]
fn every_field_survives_a_service_restart() {
    let path = unique_state_path();
    let (mut first, attached) = CoreHarness::open(Some(path.clone()));
    assert_eq!(
        attached.settings,
        Settings::default(),
        "a new service starts from the documented defaults"
    );

    let expected = changed();
    first.command(SessionCommand::UpdateSettings(patch_from(&expected)));
    match first.next().body {
        ServiceEventBody::Settings(settings) => assert_eq!(settings, expected),
        other => panic!("expected a settings event, got {other:?}"),
    }
    first.shutdown();

    let settings_file = path.with_file_name("settings.json");
    let on_disk: Settings =
        serde_json::from_slice(&std::fs::read(&settings_file).expect("settings file"))
            .expect("settings json");
    assert_eq!(on_disk, expected, "the document lands beside the session");

    let (second, attached) = CoreHarness::open(Some(path.clone()));
    assert_eq!(
        attached.settings, expected,
        "a restart reads the same document back"
    );
    second.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

#[test]
fn an_out_of_range_patch_is_dropped_without_losing_the_previous_document() {
    let path = unique_state_path();
    let (mut core, _) = CoreHarness::open(Some(path.clone()));

    core.command(SessionCommand::UpdateSettings(SettingsPatch {
        ftp_watts: Some(250),
        ..SettingsPatch::default()
    }));
    match core.next().body {
        ServiceEventBody::Settings(settings) => assert_eq!(settings.ftp_watts, 250),
        other => panic!("expected a settings event, got {other:?}"),
    }

    core.command(SessionCommand::UpdateSettings(SettingsPatch {
        ftp_watts: Some(5000),
        weight_kg: Some(500.0),
        volume: Some(200),
        ..SettingsPatch::default()
    }));
    // The invalid patch produces no event. Attach answers with a snapshot, which fences it.
    core.inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    match core.next().body {
        ServiceEventBody::Snapshot(snapshot) => {
            assert_eq!(snapshot.settings.ftp_watts, 250, "the good value stays");
            assert_eq!(snapshot.settings.weight_kg, 75.0);
            assert_eq!(snapshot.settings.volume, 50);
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    core.shutdown();

    let on_disk: Settings = serde_json::from_slice(
        &std::fs::read(path.with_file_name("settings.json")).expect("settings file"),
    )
    .expect("settings json");
    assert_eq!(on_disk.ftp_watts, 250, "the bad patch never reached disk");

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

#[test]
fn a_corrupt_settings_file_starts_with_defaults() {
    let path = unique_state_path();
    std::fs::write(path.with_file_name("settings.json"), "not json").expect("corrupt file");

    let (core, attached) = CoreHarness::open(Some(path.clone()));
    assert_eq!(attached.settings, Settings::default());
    core.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

#[test]
fn the_auto_start_switch_changes_the_reducer() {
    let path = unique_state_path();
    let (mut core, _) = CoreHarness::open(Some(path.clone()));

    core.command(SessionCommand::UpdateSettings(SettingsPatch {
        auto_start: Some(false),
        ..SettingsPatch::default()
    }));
    match core.next().body {
        ServiceEventBody::Settings(settings) => assert!(!settings.auto_start),
        other => panic!("expected a settings event, got {other:?}"),
    }

    // Four high-power seconds would auto-start with the flag on; each publishes only its
    // metrics.
    for _ in 0..4 {
        core.power(60);
        assert!(matches!(core.next().body, ServiceEventBody::Metrics(_)));
    }
    core.inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    match core.next().body {
        ServiceEventBody::Snapshot(snapshot) => {
            assert_eq!(
                snapshot.recording,
                RecordingState::Stopped,
                "auto-start is off"
            );
            assert_eq!(snapshot.workout, WorkoutState::Stopped);
        }
        other => panic!("expected a snapshot, got {other:?}"),
    }
    core.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

#[test]
fn the_auto_pause_switch_changes_the_reducer() {
    let path = unique_state_path();
    let (mut core, _) = CoreHarness::open(Some(path.clone()));

    core.command(SessionCommand::UpdateSettings(SettingsPatch {
        auto_pause: Some(false),
        ..SettingsPatch::default()
    }));
    let _ = core.next();
    core.command(SessionCommand::StartWorkout);
    let _ = core.next();
    let _ = core.next();

    for _ in 0..4 {
        core.power(0);
        assert!(matches!(core.next().body, ServiceEventBody::Metrics(_)));
    }
    core.inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    match core.next().body {
        ServiceEventBody::Snapshot(snapshot) => assert_eq!(
            snapshot.recording,
            RecordingState::Started,
            "auto-pause is off"
        ),
        other => panic!("expected a snapshot, got {other:?}"),
    }

    core.command(SessionCommand::UpdateSettings(SettingsPatch {
        auto_pause: Some(true),
        ..SettingsPatch::default()
    }));
    let _ = core.next();
    // Three zeros publish metrics only; the fourth publishes metrics then the pause.
    for _ in 0..4 {
        core.power(0);
        assert!(matches!(core.next().body, ServiceEventBody::Metrics(_)));
    }
    assert_eq!(
        core.next().body,
        ServiceEventBody::Recording(RecordingState::Paused),
        "with the flag on, four zero seconds pause"
    );
    core.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

#[test]
fn weight_reaches_the_sim_speed_from_power() {
    let path = unique_state_path();
    let (mut core, _) = CoreHarness::open(Some(path.clone()));

    core.command(SessionCommand::SetTarget(auuki_protocol::Target::Sim {
        grade_pct: 0.0,
    }));
    let _ = core.next();

    core.power(200);
    let speed_at_75 = match core.next().body {
        ServiceEventBody::Metrics(metrics) => metrics.speed_kph.expect("a simulated speed"),
        other => panic!("expected metrics, got {other:?}"),
    };

    core.command(SessionCommand::UpdateSettings(SettingsPatch {
        weight_kg: Some(110.0),
        ..SettingsPatch::default()
    }));
    let _ = core.next();
    core.power(200);
    let speed_at_110 = match core.next().body {
        ServiceEventBody::Metrics(metrics) => metrics.speed_kph.expect("a simulated speed"),
        other => panic!("expected metrics, got {other:?}"),
    };

    assert!(
        speed_at_75 > speed_at_110,
        "the same power moves a lighter rider faster: {speed_at_75} vs {speed_at_110}"
    );
    core.shutdown();

    let _ = std::fs::remove_dir_all(path.parent().expect("state dir"));
}

struct CoreHarness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    handle: JoinHandle<()>,
    last_seq: u64,
}

impl CoreHarness {
    fn open(state: Option<PathBuf>) -> (Self, auuki_protocol::SessionSnapshot) {
        let (inbox, core) = mpsc::sync_channel(32);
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

    fn power(&self, watts: i32) {
        self.inbox
            .send(CoreMsg::PowerSample(watts))
            .expect("power sample");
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
    let dir = std::env::temp_dir().join(format!("auuki-settings-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create dir");
    dir.join("state.json")
}
