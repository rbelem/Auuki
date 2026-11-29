//! Lifecycle of the in-process session service.
//!
//! The core is platform-neutral, so the same start/stop the Android foreground service drives
//! is proven here on the host: it binds a real port, the second start is a no-op, and stop
//! releases the port for the next run.

use std::net::TcpListener;
use std::sync::{Mutex, MutexGuard};

use auuki_android::service;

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
