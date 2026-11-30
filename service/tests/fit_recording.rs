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

use auuki_fit::{decode, verify};
use auuki_protocol::{Command, Metrics, RecordingState, ServiceEventBody, SessionCommand, UiEvent};
use auuki_service::service::{run_core_with, CoreMsg, Paths};

const GLOBAL_RECORD: u16 = 20;
const GLOBAL_SESSION: u16 = 18;
const GLOBAL_LAP: u16 = 19;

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
