//! Advanced ride metrics and lap events through the real core.
//!
//! The test drives metrics samples and the 1 Hz clock, then reads the wire events
//! the Home UI will consume. Nothing re-implements an accumulator: the service's
//! own pure statistics do the work.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use auuki_ble::SensorReading;
use auuki_protocol::Settings;
use auuki_protocol::{
    Command, LapSummary, Metrics, RecordingState, Seq, ServiceEvent, ServiceEventBody,
    SessionCommand, Target, UiEvent,
};
use auuki_service::service::{run_core_with, CoreMsg, Paths};

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    last: Seq,
}

impl Harness {
    fn start(settings: Settings) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "auuki-stats-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        let state = dir.join("session.json");
        auuki_service::settings::persist(&auuki_service::settings::path_beside(&state), &settings)
            .expect("settings doc");
        let (inbox, core) = mpsc::sync_channel(64);
        thread::spawn(move || {
            run_core_with(
                core,
                Paths {
                    state: Some(state),
                    fit: None,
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
                attached: Arc::new(AtomicBool::new(true)),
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
        };
        assert!(matches!(harness.next().body, ServiceEventBody::Snapshot(_)));
        harness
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

    fn next(&mut self) -> ServiceEvent {
        let UiEvent::ServiceEvent(event) = self
            .events
            .recv_timeout(Duration::from_secs(5))
            .expect("event")
        else {
            panic!("service detached");
        };
        assert_eq!(event.seq, Seq(self.last.0 + 1), "seq must be contiguous");
        self.last = event.seq;
        event
    }

    fn next_metrics_at(&mut self, elapsed_s: f64) -> Metrics {
        loop {
            match self.next().body {
                ServiceEventBody::Metrics(metrics) if metrics.elapsed_s == elapsed_s => {
                    return metrics;
                }
                _ => {}
            }
        }
    }

    fn start_recording(&mut self) {
        self.send(SessionCommand::StartRecording);
        assert_eq!(
            self.next().body,
            ServiceEventBody::Recording(RecordingState::Started)
        );
    }

    fn lap(&mut self) -> LapSummary {
        self.send(SessionCommand::Lap);
        loop {
            if let ServiceEventBody::Lap(lap) = self.next().body {
                return lap;
            }
        }
    }

    fn snapshot(&mut self) -> auuki_protocol::SessionSnapshot {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::Attach,
            })
            .expect("re-attach");
        loop {
            if let ServiceEventBody::Snapshot(snapshot) = self.next().body {
                return snapshot;
            }
        }
    }
}

fn sample(power: i32, heart_rate: u32, cadence: u32) -> SensorReading {
    SensorReading::Trainer {
        power_watts: Some(power),
        cadence_rpm: Some(cadence),
        speed_kph: Some(36.0),
        heart_rate_bpm: Some(heart_rate),
    }
}

#[test]
fn samples_and_a_lap_fill_every_statistic() {
    let mut harness = Harness::start(Settings::default());
    harness.start_recording();

    // Ten seconds at 200 W, 140 bpm and 88 rpm.
    harness.sensor(sample(200, 140, 88));
    for tick in 1..=10 {
        harness.tick(tick);
    }
    let metrics = harness.next_metrics_at(10.0);
    assert_eq!(metrics.power_3s_watts, Some(200));
    assert_eq!(metrics.power_lap_avg_watts, Some(200));
    assert_eq!(metrics.power_avg_watts, Some(200));
    assert_eq!(metrics.power_max_watts, Some(200));
    assert_eq!(metrics.heart_rate_lap_avg_bpm, Some(140));
    assert_eq!(metrics.heart_rate_avg_bpm, Some(140));
    assert_eq!(metrics.heart_rate_max_bpm, Some(140));
    assert_eq!(metrics.cadence_lap_avg_rpm, Some(88));
    assert_eq!(metrics.cadence_avg_rpm, Some(88));
    assert_eq!(metrics.cadence_max_rpm, Some(88));
    assert_eq!(metrics.interval_s, 10.0);
    assert_eq!(metrics.energy_kcal, Some(2.0));
    assert_eq!(metrics.distance_km, Some(0.095), "10 s at 10 m/s");

    let lap = harness.lap();
    assert_eq!(lap.index, 0);
    assert_eq!(lap.elapsed_s, 10.0);
    assert_eq!(lap.power_avg_watts, Some(200));
    assert_eq!(lap.power_max_watts, Some(200));
    assert_eq!(lap.heart_rate_avg_bpm, Some(140));
    assert_eq!(lap.cadence_max_rpm, Some(88));

    // Three more seconds at 400 W and 150 bpm: the lap starts fresh, the whole
    // ride does not.
    harness.sensor(sample(400, 150, 90));
    for tick in 11..=13 {
        harness.tick(tick);
    }
    let metrics = harness.next_metrics_at(13.0);
    assert_eq!(metrics.power_3s_watts, Some(400));
    assert_eq!(metrics.power_lap_avg_watts, Some(400));
    assert_eq!(metrics.power_max_watts, Some(400));
    assert_eq!(metrics.power_avg_watts, Some(246)); // (10*200 + 3*400) / 13
    assert_eq!(metrics.heart_rate_lap_avg_bpm, Some(150));
    assert_eq!(metrics.heart_rate_avg_bpm, Some(142));
    assert_eq!(metrics.heart_rate_max_bpm, Some(150));
    assert_eq!(metrics.cadence_lap_avg_rpm, Some(90));
    assert_eq!(metrics.cadence_avg_rpm, Some(88));
    assert_eq!(metrics.interval_s, 13.0);

    let snapshot = harness.snapshot();
    assert_eq!(snapshot.laps.len(), 1, "a reattach recovers the closed lap");
    assert_eq!(snapshot.laps[0].index, 0);
}

#[test]
fn gear_and_ftp_target_come_from_control_state_and_settings() {
    let mut harness = Harness::start(Settings {
        ftp_watts: 250,
        ..Settings::default()
    });
    harness.start_recording();
    harness.sensor(sample(200, 140, 88));

    harness.send(SessionCommand::SetTarget(Target::VirtualGear { gear: 7 }));
    harness.tick(1);
    let metrics = harness.next_metrics_at(1.0);
    assert_eq!(metrics.gear, Some(7));
    assert_eq!(
        metrics.target_ftp_percent, None,
        "a gear target is not a fraction of FTP"
    );

    harness.send(SessionCommand::SetTarget(Target::Erg { watts: 200 }));
    harness.tick(2);
    let metrics = harness.next_metrics_at(2.0);
    assert_eq!(metrics.gear, None, "ERG has no gear");
    assert_eq!(metrics.target_ftp_percent, Some(80.0));
}
