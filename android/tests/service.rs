//! Lifecycle of the in-process session service.
//!
//! The core is platform-neutral, so the same start/stop the Android foreground service drives
//! is proven here on the host: it binds a real port, the second start is a no-op, and stop
//! releases the port for the next run.

use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use auuki_android::service;
use auuki_service::auth::token_path;
use auuki_service::rpc::{
    Command, RecordingState, ServiceEventBody, SessionCommand, UiEvent, read_frame, write_frame,
};
use auuki_service::service::Paths;

/// `service` is process-wide, so the tests must not interleave.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn free_port() -> std::net::SocketAddr {
    let probe = TcpListener::bind("127.0.0.1:0").expect("probe port");
    let addr = probe.local_addr().expect("probe address");
    drop(probe);
    addr
}

#[test]
fn start_binds_and_stop_releases_the_port() {
    let _guard = serial();
    let addr = free_port();

    assert_eq!(service::start(addr).expect("start"), addr);
    assert!(service::is_running());

    service::stop();
    assert!(!service::is_running());

    let rebound = TcpListener::bind(addr).expect("stop must release the listener");
    drop(rebound);
}

#[test]
fn start_is_idempotent() {
    let _guard = serial();
    let addr = free_port();

    assert_eq!(service::start(addr).expect("first start"), addr);
    assert_eq!(
        service::start(addr).expect("second start keeps the running one"),
        addr
    );

    service::stop();
}

#[test]
fn stop_without_start_is_a_no_op() {
    let _guard = serial();
    service::stop();
    assert!(!service::is_running());
}

/// The device's wiring, minus Android: the service gets a FIT destination, a ride runs on
/// the real clock, and the stop leaves a valid activity at that destination. The client is
/// the same loopback protocol the UI speaks, so this is the whole path a phone exercises.
#[test]
fn a_ride_started_and_stopped_writes_a_fit_file_at_the_host_destination() {
    let _guard = serial();
    let dir = std::env::temp_dir().join(format!("auuki-android-fit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let fit = dir.join("auuki-activity.fit");

    let addr = service::start_with(
        free_port(),
        Paths {
            state: None,
            fit: Some(fit.clone()),
            credentials: None,
            workouts: None,
            activities: None,
        },
    )
    .expect("start");

    let token = std::fs::read_to_string(token_path(addr.port())).expect("token file");
    let mut client = TcpStream::connect(addr).expect("connect");
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    write_frame(
        &mut client,
        &Command::Auth {
            token: token.trim().to_owned(),
        },
    )
    .expect("auth");
    write_frame(&mut client, &Command::Attach).expect("attach");
    // A recording left over from an earlier test ends here instead of merging with this ride.
    write_frame(
        &mut client,
        &Command::SendCommand(SessionCommand::StopRecording),
    )
    .expect("settle");
    write_frame(
        &mut client,
        &Command::SendCommand(SessionCommand::StartRecording),
    )
    .expect("start");

    // The clock belongs to the service, so wait for two real ticks before stopping.
    let mut ticks = 0;
    while ticks < 2 {
        match read_frame::<UiEvent>(&mut client).expect("event") {
            UiEvent::ServiceEvent(event) => {
                if matches!(event.body, ServiceEventBody::Tick { .. }) {
                    ticks += 1;
                }
            }
            UiEvent::Detached => panic!("service detached mid-ride"),
        }
    }

    write_frame(
        &mut client,
        &Command::SendCommand(SessionCommand::StopRecording),
    )
    .expect("stop");
    // The core writes the file before it publishes the stopped snapshot, so this is the
    // barrier. The snapshot also carries the finished path the rider exports from.
    let stopped = loop {
        match read_frame::<UiEvent>(&mut client).expect("event") {
            UiEvent::ServiceEvent(event) => {
                if let ServiceEventBody::Snapshot(snapshot) = event.body
                    && snapshot.recording == RecordingState::Stopped
                {
                    break snapshot;
                }
            }
            UiEvent::Detached => panic!("service detached before the stop"),
        }
    };
    assert_eq!(stopped.elapsed_s, 0.0, "the stopped clock is 00:00");
    assert_eq!(
        stopped.activity.as_deref(),
        Some(fit.as_path()),
        "the snapshot names the activity the host wrote"
    );

    service::stop();
    let bytes = std::fs::read(&fit).expect("the service wrote the activity");
    auuki_fit::verify(&bytes).expect("valid FIT header and CRCs");
    assert!(bytes.len() > 16, "a ride with ticks writes a data section");
    std::fs::remove_dir_all(&dir).ok();
}
