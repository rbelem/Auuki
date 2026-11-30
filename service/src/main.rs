//! Standalone entry point. The service runs and ticks with no UI attached.
//!
//! Usage: auuki-service [port]
//! Env: AUUKI_STATE_PATH=<file> persists a session snapshot on every change.
//!      AUUKI_FIT_PATH=<file> receives the finished activity (default
//!      auuki-activity.fit in the working directory).
//!      AUUKI_CREDENTIALS_DIR=<dir> enables cloud sync and holds protected credentials.
//!      The Strava app is configured with AUUKI_STRAVA_CLIENT_ID,
//!      AUUKI_STRAVA_CLIENT_SECRET, and optionally AUUKI_STRAVA_REDIRECT_URI and
//!      AUUKI_OAUTH_PORT.
//!
//! Build with `--features radio` to drive a real trainer; without it the service
//! answers scan and connect commands with an empty list and a disconnected device.

//!      AUUKI_TOKEN_PATH=<file> overrides where the loopback token is written.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};

use auuki_service::auth::{token_path, AuthToken};
use auuki_service::net::spawn_acceptor;
use auuki_service::service::{run_core_with, CoreMsg, Paths};
use auuki_service::timer::spawn_timer;

const DEFAULT_PORT: u16 = 41873;
const DEFAULT_FIT_PATH: &str = "auuki-activity.fit";

fn main() {
    let port = std::env::args()
        .nth(1)
        .map(|arg| arg.parse::<u16>())
        .transpose()
        .unwrap_or_else(|_| {
            eprintln!("usage: auuki-service [port]");
            std::process::exit(2);
        })
        .unwrap_or(DEFAULT_PORT);
    let paths = Paths {
        state: std::env::var_os("AUUKI_STATE_PATH").map(PathBuf::from),
        fit: Some(
            std::env::var_os("AUUKI_FIT_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_FIT_PATH)),
        ),
        // Cloud sync is opt-in: no directory means no worker, no network and no browser.
        credentials: std::env::var_os("AUUKI_CREDENTIALS_DIR").map(PathBuf::from),
    };

    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap_or_else(|error| {
        eprintln!("bind failed on 127.0.0.1:{port}: {error}");
        std::process::exit(1);
    });
    let address = listener
        .local_addr()
        .expect("bound listener has an address");

    // The port is known only after the bind; the file is written before the acceptor starts,
    // so no client can be processed before its secret exists.
    let token = AuthToken::generate();
    let token_file = token_path(address.port());
    if let Err(error) = token.write_to(&token_file) {
        eprintln!("write token {}: {error}", token_file.display());
        std::process::exit(1);
    }
    println!(
        "auuki-service listening on {address}; token in {}",
        token_file.display()
    );

    let (inbox, core) = mpsc::sync_channel::<CoreMsg>(100);
    let _timer = spawn_timer(inbox.clone());
    // None when this build was made without the `radio` feature.
    let radio = auuki_service::radio::spawn_available_radio(inbox.clone());
    // The standalone binary lives until it is killed, so its acceptor never stops.
    let _acceptor = spawn_acceptor(
        listener,
        inbox.clone(),
        Arc::new(AtomicBool::new(false)),
        token,
    );

    // The core keeps the sender so the sync worker can report its state to it.
    run_core_with(core, paths, radio, Some(inbox));
}
