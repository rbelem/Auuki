//! A whole ride through the real core lands a .FIT file on disk.
//!
//! The core runs on its own thread, exactly as in the service. The channel is a
//! rendezvous channel, so a send returns only after the core has handled the
//! previous message: the final tick is the barrier that guarantees the stop was
//! processed and the file written before the test reads it.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

use auuki_fit::{decode, verify, DecodedFile};
use auuki_protocol::{
    Command, Metrics, RecordingState, ServiceEventBody, SessionCommand, Target, UiEvent,
};
use auuki_service::service::{run_core_with, run_core_with_settings, CoreMsg, Paths};
use auuki_service::settings::Settings;

const GLOBAL_RECORD: u16 = 20;
const GLOBAL_SESSION: u16 = 18;
const GLOBAL_LAP: u16 = 19;
const GLOBAL_HRV: u16 = 132;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("auuki-fit-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn start_three_ticks_and_stop_write_a_valid_fit_file() {
    let dir = scratch_dir("ride");
    let path = dir.join("ride.fit");

    let (inbox, core) = mpsc::sync_channel(0);
    let core_path = path.clone();
    thread::spawn(move || {
        run_core_with(
            core,
            Paths {
                state: None,
                fit: Some(core_path),
            },
            None,
        )
    });

    let (tx, events) = mpsc::channel::<UiEvent>();
    inbox
        .send(CoreMsg::Connected {
            id: 1,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");

    let command = |session: SessionCommand| CoreMsg::Client {
        id: 1,
        command: Command::SendCommand(session),
    };

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    inbox
        .send(command(SessionCommand::StartRecording))
        .expect("start");
    // The rider pushes 200 W with a strap and a cadence sensor live, then the clock
    // fires three times.
    inbox.send(CoreMsg::PowerSample(200)).expect("power");
    inbox
        .send(CoreMsg::Metrics(Metrics {
            cadence_rpm: Some(88),
            speed_kph: Some(36.0),
            heart_rate_bpm: Some(142),
            ..Metrics::default()
        }))
        .expect("sensor metrics");
    for tick in 1..=3 {
        inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }
    inbox
        .send(command(SessionCommand::StopRecording))
        .expect("stop");
    // Rendezvous: this returns after the stop has been handled and written.
    inbox.send(CoreMsg::Tick { tick: 4 }).expect("barrier");

    let bytes = std::fs::read(&path).expect("the core wrote the activity");
    verify(&bytes).expect("header crc, data size and file crc are valid");

    // The header CRC is checked again from the bytes, not via the helper.
    let header_crc = u16::from_le_bytes([bytes[12], bytes[13]]);
    assert_eq!(header_crc, auuki_fit::crc::checksum(&bytes[..12]));

    let file = decode(&bytes).expect("the file decodes");
    let records: Vec<_> = file
        .records
        .iter()
        .filter(|record| record.global == GLOBAL_RECORD)
        .collect();
    assert_eq!(records.len(), 3, "one record per tick");
    assert!(records.iter().all(|record| record.u16(7) == Some(200)));
    // Field 3 is heart rate, 4 is cadence (both U8), 6 is enhanced speed in m/s
    // scaled by 1000; 36 km/h is 10 m/s.
    assert!(records
        .iter()
        .all(|record| record.raw(3) == Some(&[142u8][..])));
    assert!(records
        .iter()
        .all(|record| record.raw(4) == Some(&[88u8][..])));
    assert!(records.iter().all(|record| record.u16(6) == Some(10_000)));
    assert_eq!(file.count(GLOBAL_LAP), 1);
    assert_eq!(file.count(GLOBAL_SESSION), 1);

    let session = file
        .records
        .iter()
        .find(|record| record.global == GLOBAL_SESSION)
        .expect("session");
    assert_eq!(session.u32(7), Some(3_000), "3 s elapsed, in ms");
    assert_eq!(session.u32(8), Some(3_000), "3 s timer, in ms");

    // The client saw the stop, so the recording really ran through the core.
    let bodies: Vec<_> = events
        .try_iter()
        .map(|event| match event {
            UiEvent::ServiceEvent(event) => event.body,
            other => panic!("unexpected frame {other:?}"),
        })
        .collect();
    assert!(bodies
        .iter()
        .any(|body| matches!(body, ServiceEventBody::Recording(RecordingState::Stopped))));

    std::fs::remove_dir_all(&dir).ok();
}

/// A strap's beats reach the file as hrv records, not just as a heart-rate number.
#[test]
fn heart_rate_rr_intervals_are_written_to_the_hrv_record() {
    let dir = scratch_dir("rr");
    let path = dir.join("rr.fit");

    let (inbox, core) = mpsc::sync_channel(0);
    let core_path = path.clone();
    thread::spawn(move || {
        run_core_with(
            core,
            Paths {
                state: None,
                fit: Some(core_path),
            },
            None,
        )
    });

    let (tx, _events) = mpsc::channel::<UiEvent>();
    inbox
        .send(CoreMsg::Connected {
            id: 1,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");
    let command = |session: SessionCommand| CoreMsg::Client {
        id: 1,
        command: Command::SendCommand(session),
    };

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    inbox
        .send(command(SessionCommand::StartRecording))
        .expect("start");

    // The three-interval golden frame from `hrs`: 882, 906 and 1173 ticks. They are
    // 861.3, 884.8 and 1145.5 ms, which the file carries rounded to whole ms.
    let golden = [0b0001_0000, 103, 114, 3, 138, 3, 149, 4];
    let measurement = auuki_ble::hrs::decode(&golden).expect("the golden frame decodes");
    inbox.send(CoreMsg::PowerSample(200)).expect("power");
    inbox
        .send(CoreMsg::SensorSample(auuki_ble::SensorReading::from(
            measurement,
        )))
        .expect("strap");
    for tick in 1..=3 {
        inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }
    inbox
        .send(command(SessionCommand::StopRecording))
        .expect("stop");
    inbox.send(CoreMsg::Tick { tick: 4 }).expect("barrier");

    let bytes = std::fs::read(&path).expect("the core wrote the activity");
    auuki_fit::verify(&bytes).expect("header crc, data size and file crc are valid");
    let file = decode(&bytes).expect("the file decodes");

    let records: Vec<_> = file
        .records
        .iter()
        .filter(|record| record.global == GLOBAL_RECORD)
        .collect();
    assert_eq!(records.len(), 3, "one record per tick");
    assert!(
        records
            .iter()
            .all(|record| record.raw(3) == Some(&[103u8][..])),
        "the strap's beats reach the record"
    );

    let hrv: Vec<_> = file
        .records
        .iter()
        .filter(|record| record.global == GLOBAL_HRV)
        .collect();
    assert_eq!(
        hrv.len(),
        3,
        "every record with intervals gets an hrv message"
    );
    // Field 0 is the five-slot uint16 time array: 861, 885 and 1146 ms little-endian,
    // then the 0xFFFF invalid padding the FIT profile asks for.
    let expected = [0x5D, 0x03, 0x75, 0x03, 0x7A, 0x04, 0xFF, 0xFF, 0xFF, 0xFF];
    assert!(
        hrv.iter()
            .all(|record| record.raw(0) == Some(expected.as_slice())),
        "the RR series survived from the notification to the file"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// A controller lap command closes a lap in the open recording, exactly as the
/// stop does at the end.
#[test]
fn a_lap_command_splits_the_recording() {
    let dir = scratch_dir("lap");
    let path = dir.join("lap.fit");

    let (inbox, core) = mpsc::sync_channel(0);
    let core_path = path.clone();
    thread::spawn(move || {
        run_core_with(
            core,
            Paths {
                state: None,
                fit: Some(core_path),
            },
            None,
        )
    });

    let (tx, _events) = mpsc::channel::<UiEvent>();
    inbox
        .send(CoreMsg::Connected {
            id: 1,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");
    let command = |session: SessionCommand| CoreMsg::Client {
        id: 1,
        command: Command::SendCommand(session),
    };

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    inbox
        .send(command(SessionCommand::StartRecording))
        .expect("start");
    inbox.send(CoreMsg::PowerSample(200)).expect("power");
    inbox.send(CoreMsg::Tick { tick: 1 }).expect("tick");
    inbox
        .send(command(SessionCommand::Lap))
        .expect("controller lap");
    inbox.send(CoreMsg::Tick { tick: 2 }).expect("tick");
    inbox
        .send(command(SessionCommand::StopRecording))
        .expect("stop");
    inbox.send(CoreMsg::Tick { tick: 3 }).expect("barrier");

    let bytes = std::fs::read(&path).expect("the core wrote the activity");
    auuki_fit::verify(&bytes).expect("header crc, data size and file crc are valid");
    let file = decode(&bytes).expect("the file decodes");
    assert_eq!(
        file.count(GLOBAL_LAP),
        2,
        "the explicit lap plus the stop's closing lap"
    );
    assert_eq!(
        file.records
            .iter()
            .filter(|record| record.global == GLOBAL_RECORD)
            .count(),
        2,
        "one record per tick"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// A minimal ride through the real core, for the tickets that changed what the
/// FIT file carries. The channel is rendezvous, so the final tick is a barrier:
/// the stop has been handled and the file written before it returns.
struct RideHarness {
    inbox: mpsc::SyncSender<CoreMsg>,
    path: PathBuf,
    dir: PathBuf,
    /// Kept alive so the core's publishes do not drop the subscriber.
    _events: mpsc::Receiver<UiEvent>,
}

impl RideHarness {
    fn start(name: &str) -> Self {
        Self::start_with_settings(name, Settings::default())
    }

    fn start_with_settings(name: &str, settings: Settings) -> Self {
        let dir = scratch_dir(name);
        let path = dir.join("ride.fit");
        let (inbox, core) = mpsc::sync_channel(0);
        let core_path = path.clone();
        thread::spawn(move || {
            run_core_with_settings(
                core,
                Paths {
                    state: None,
                    fit: Some(core_path),
                },
                None,
                settings,
            )
        });

        let (tx, events) = mpsc::channel::<UiEvent>();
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
            path,
            dir,
            _events: events,
        }
    }

    fn send(&self, command: SessionCommand) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::SendCommand(command),
            })
            .expect("send command");
    }

    fn metrics(&self, metrics: Metrics) {
        self.inbox.send(CoreMsg::Metrics(metrics)).expect("metrics");
    }

    fn sensor(&self, reading: auuki_ble::SensorReading) {
        self.inbox
            .send(CoreMsg::SensorSample(reading))
            .expect("sensor");
    }

    fn tick(&self, tick: u64) {
        self.inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }

    fn ride(&self, drive: impl FnOnce(&Self)) -> DecodedFile {
        self.send(SessionCommand::StartRecording);
        drive(self);
        self.send(SessionCommand::StopRecording);
        self.tick(9_999);

        let bytes = std::fs::read(&self.path).expect("the core wrote the activity");
        verify(&bytes).expect("header crc, data size and file crc are valid");
        decode(&bytes).expect("the file decodes")
    }
}

impl Drop for RideHarness {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn records(file: &DecodedFile) -> Vec<&auuki_fit::DecodedRecord> {
    file.records
        .iter()
        .filter(|record| record.global == GLOBAL_RECORD)
        .collect()
}

fn session(file: &DecodedFile) -> &auuki_fit::DecodedRecord {
    file.records
        .iter()
        .find(|record| record.global == GLOBAL_SESSION)
        .expect("session")
}

/// A power-meter ride records the meter's watts, not the trainer reducer's zero.
#[test]
fn a_power_meter_ride_records_the_meters_watts() {
    let harness = RideHarness::start("meter-power");
    let file = harness.ride(|harness| {
        harness.sensor(auuki_ble::SensorReading::Power { watts: 260 });
        for tick in 1..=3 {
            harness.tick(tick);
        }
    });

    let records = records(&file);
    assert_eq!(records.len(), 3);
    assert!(
        records.iter().all(|record| record.u16(7) == Some(260)),
        "every record carries the meter's watts"
    );
    assert_eq!(session(&file).u16(20), Some(260), "session average power");
}

/// Distance comes from the resolved speed through the real core and increases
/// with each sample.
#[test]
fn a_ride_records_integrated_distance() {
    let harness = RideHarness::start("distance");
    let file = harness.ride(|harness| {
        harness.metrics(Metrics {
            speed_kph: Some(36.0),
            ..Metrics::default()
        });
        for tick in 1..=3 {
            harness.tick(tick);
        }
    });

    let distance: Vec<u32> = records(&file)
        .iter()
        .filter_map(|record| record.u32(5))
        .collect();
    // 10 m/s from a standing start: (0+10)/2, then 10, then 10 metres. FIT
    // writes centimetres.
    assert_eq!(distance, vec![500, 1_500, 2_500]);
    assert!(
        distance.windows(2).all(|pair| pair[1] > pair[0]),
        "distance must increase monotonically"
    );
    assert_eq!(session(&file).u32(9), Some(2_500));
}

/// A slope target reaches the record as a grade and moves the altitude.
#[test]
fn a_slope_ride_records_grade_and_altitude() {
    let harness = RideHarness::start("slope");
    let file = harness.ride(|harness| {
        harness.send(SessionCommand::SetTarget(Target::Sim { grade_pct: 4.0 }));
        harness.metrics(Metrics {
            speed_kph: Some(36.0),
            ..Metrics::default()
        });
        for tick in 1..=3 {
            harness.tick(tick);
        }
    });

    let records = records(&file);
    assert!(
        records
            .iter()
            .all(|record| record.raw(9) == Some(&[0x90, 0x01][..])),
        "4 percent is grade 400, little-endian"
    );
    let altitude: Vec<u16> = records.iter().filter_map(|record| record.u16(2)).collect();
    assert_eq!(altitude.len(), 3);
    assert!(
        altitude.windows(2).all(|pair| pair[1] > pair[0]),
        "climbing 4 percent must raise altitude: {altitude:?}"
    );
}

/// A ride with no strap and no cadence sensor writes the invalid sentinel for
/// both averages and maxima, not zero.
#[test]
fn absent_heart_rate_and_cadence_write_the_invalid_sentinel() {
    let harness = RideHarness::start("absent-sensors");
    let file = harness.ride(|harness| {
        harness.metrics(Metrics {
            power_watts: Some(200),
            ..Metrics::default()
        });
        for tick in 1..=3 {
            harness.tick(tick);
        }
    });

    let session = session(&file);
    for field in [16u8, 17, 18, 19] {
        assert_eq!(
            session.raw(field),
            Some(&[0xFF][..]),
            "field {field} must be absent, not zero"
        );
    }
    assert_eq!(session.u16(20), Some(200), "power was still recorded");
}

/// The FIT session carries threshold power only when FTP is configured.
#[test]
fn configured_ftp_sets_the_session_threshold_power() {
    let harness = RideHarness::start_with_settings(
        "ftp",
        Settings {
            ftp_watts: Some(250),
        },
    );
    let file = harness.ride(|harness| {
        harness.metrics(Metrics {
            power_watts: Some(200),
            ..Metrics::default()
        });
        harness.tick(1);
    });

    assert_eq!(session(&file).u16(45), Some(250));
}

/// Without FTP the threshold field is absent, not zero.
#[test]
fn missing_ftp_leaves_threshold_power_absent() {
    let harness = RideHarness::start("no-ftp");
    let file = harness.ride(|harness| {
        harness.metrics(Metrics {
            power_watts: Some(200),
            ..Metrics::default()
        });
        harness.tick(1);
    });

    assert_eq!(session(&file).raw(45), Some(&[0xFF, 0xFF][..]));
}
