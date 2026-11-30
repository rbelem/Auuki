//! FIT content for the tickets that changed what the file carries.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;

use auuki_ble::SensorReading;
use auuki_fit::{decode, verify, DecodedFile};
use auuki_protocol::{Command, SessionCommand, Settings, Target, UiEvent};
use auuki_service::service::{run_core_with, CoreMsg, Paths};

const GLOBAL_RECORD: u16 = 20;
const GLOBAL_SESSION: u16 = 18;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("auuki-fit-content-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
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
        let state = dir.join("session.json");
        let settings_path = auuki_service::settings::path_beside(&state);
        auuki_service::settings::persist(&settings_path, &settings).expect("settings");
        let (inbox, core) = mpsc::sync_channel(0);
        let core_path = path.clone();
        thread::spawn(move || {
            run_core_with(
                core,
                Paths {
                    state: Some(state),
                    fit: Some(core_path),
                    credentials: None,
                    workouts: None,
                    activities: None,
                },
                None,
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

    fn trainer(
        &self,
        power_watts: Option<i32>,
        cadence_rpm: Option<u32>,
        speed_kph: Option<f64>,
        heart_rate_bpm: Option<u32>,
    ) {
        self.sensor(SensorReading::Trainer {
            power_watts,
            cadence_rpm,
            speed_kph,
            heart_rate_bpm,
        });
    }

    fn sensor(&self, reading: SensorReading) {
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
        harness.sensor(auuki_ble::SensorReading::Power {
            watts: 260,
            cadence_rpm: None,
            speed_kph: None,
        });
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
        harness.trainer(None, None, Some(36.0), None);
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
        harness.trainer(None, None, Some(36.0), None);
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

/// Moxy and CORE keep the raw readings on the record: total haemoglobin (54),
/// saturated haemoglobin (57), core temperature (139) and the developer skin
/// temperature field.
#[test]
fn moxy_and_core_readings_reach_the_record() {
    let harness = RideHarness::start("moxy-core");
    let file = harness.ride(|harness| {
        harness.sensor(auuki_ble::SensorReading::SmO2 {
            sensor_count: 1739,
            current_percent: 53.3,
            total_hemoglobin_gdl: 12.16,
        });
        harness.sensor(auuki_ble::SensorReading::CoreTemp {
            core_c: 38.12,
            skin_c: Some(38.47),
            heart_rate_bpm: None,
        });
        harness.tick(1);
    });

    let record = records(&file)[0];
    assert_eq!(record.u16(54), Some(1_216), "total haemoglobin, g/dL x100");
    assert_eq!(record.u16(57), Some(533), "SmO2 percent x10");
    assert_eq!(record.u16(139), Some(3_812), "core temperature x100");
    assert_eq!(
        record.developer_raw(0),
        Some(&[0x07, 0x0F][..]),
        "skin temperature x100 in the developer field"
    );
}

/// No Moxy and no CORE link means every sensor field is the invalid sentinel,
/// not zero. Skin temperature is a developer field, so it uses 0xFFFF too.
#[test]
fn absent_sensor_fields_are_invalid_not_zero() {
    let harness = RideHarness::start("absent-sensor-fields");
    let file = harness.ride(|harness| {
        harness.sensor(auuki_ble::SensorReading::Power {
            watts: 200,
            cadence_rpm: None,
            speed_kph: None,
        });
        harness.tick(1);
    });

    let record = records(&file)[0];
    for field in [54u8, 57, 139] {
        assert_eq!(
            record.raw(field),
            Some(&[0xFF, 0xFF][..]),
            "field {field} must be absent, not zero"
        );
    }
    assert_eq!(
        record.developer_raw(0),
        Some(&[0xFF, 0xFF][..]),
        "the skin temperature developer field must be absent, not zero"
    );
}

/// A ride with no strap and no cadence sensor writes the invalid sentinel for
/// both averages and maxima, not zero.
#[test]
fn absent_heart_rate_and_cadence_write_the_invalid_sentinel() {
    let harness = RideHarness::start("absent-sensors");
    let file = harness.ride(|harness| {
        harness.trainer(Some(200), None, None, None);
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
            ftp_watts: 250,
            ..Settings::default()
        },
    );
    let file = harness.ride(|harness| {
        harness.trainer(Some(200), None, None, None);
        harness.tick(1);
    });

    assert_eq!(session(&file).u16(45), Some(250));
}

/// With the documented default document, FTP is 200 and the threshold is written.
#[test]
fn the_default_ftp_sets_threshold_power() {
    let harness = RideHarness::start("default-ftp");
    let file = harness.ride(|harness| {
        harness.trainer(Some(200), None, None, None);
        harness.tick(1);
    });

    assert_eq!(session(&file).u16(45), Some(200));
}
