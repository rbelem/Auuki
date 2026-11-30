//! A whole ride through the real core lands a .FIT file on disk.
//!
//! The core runs on its own thread, exactly as in the service. The channel is a
//! rendezvous channel, so a send returns only after the core has handled the
//! previous message: the final tick is the barrier that guarantees the stop was
//! processed and the file written before the test reads it.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use auuki_ble::SensorReading;
use auuki_fit::{decode, verify};
use auuki_protocol::{Command, RecordingState, ServiceEventBody, SessionCommand, UiEvent};
use auuki_service::service::{run_core_with, run_core_with_sync, CoreMsg, Paths};
use auuki_service::sync::runtime::Request as SyncRequest;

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
    inbox
        .send(CoreMsg::SensorSample(SensorReading::Trainer {
            power_watts: Some(200),
            cadence_rpm: Some(88),
            speed_kph: Some(36.0),
            heart_rate_bpm: Some(142),
        }))
        .expect("trainer reading");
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

    // The snapshot after the stop carries the finished file and a zeroed clock, so an
    // attached client can offer to export it without guessing a path.
    let stopped = bodies
        .iter()
        .rev()
        .find_map(|body| match body {
            ServiceEventBody::Snapshot(snapshot)
                if snapshot.recording == RecordingState::Stopped =>
            {
                Some(snapshot)
            }
            _ => None,
        })
        .expect("the stop publishes a stopped snapshot");
    assert_eq!(stopped.elapsed_s, 0.0);
    assert_eq!(stopped.activity.as_deref(), Some(path.as_path()));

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
                credentials: None,
                workouts: None,
                activities: None,
            },
            None,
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
                credentials: None,
                workouts: None,
                activities: None,
            },
            None,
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

/// The stop that writes the FIT also hands the path to the sync worker. The worker rereads
/// the bytes itself, so this only asserts the request, not an upload.
#[test]
fn a_finished_ride_asks_the_sync_worker_to_upload_it() {
    let dir = scratch_dir("upload-after-stop");
    let path = dir.join("ride.fit");

    let (inbox, core) = mpsc::sync_channel(0);
    let (sync_tx, sync_rx) = mpsc::sync_channel(4);
    let core_path = path.clone();
    thread::spawn(move || {
        run_core_with_sync(
            core,
            Paths {
                state: None,
                fit: Some(core_path),
                credentials: None,
                workouts: None,
                activities: None,
            },
            None,
            Some(sync_tx),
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
    inbox.send(CoreMsg::Tick { tick: 1 }).expect("tick");
    inbox
        .send(command(SessionCommand::StopRecording))
        .expect("stop");
    // Rendezvous: the stop has been handled, the FIT written and the request queued.
    inbox.send(CoreMsg::Tick { tick: 2 }).expect("barrier");

    assert_eq!(
        sync_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the finished ride asks for an upload"),
        SyncRequest::Upload(path)
    );

    std::fs::remove_dir_all(&dir).ok();
}
