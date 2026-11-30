//! Standalone entry point. The service runs and ticks with no UI attached.
//!
//! Usage: auuki-service [port]
//! Env: AUUKI_STATE_PATH=<file> persists a session snapshot on every change.
//!      AUUKI_FIT_PATH=<file> names the activity directory and its default FIT
//!      name (default auuki-activity.fit in the working directory). Each finished
//!      ride is written beside it under its own name, indexed in activities.json.
//!      AUUKI_CREDENTIALS_DIR=<dir> holds protected sync credentials (default
//!      $XDG_DATA_HOME/auuki/credentials, or ~/.local/share/auuki/credentials).
//!      AUUKI_WORKOUTS_DIR=<dir> holds the .zwo workout library (default
//!      $XDG_DATA_HOME/auuki/workouts, or ~/.local/share/auuki/workouts).
//!      The Strava app is configured with AUUKI_STRAVA_CLIENT_ID,
//!      AUUKI_STRAVA_CLIENT_SECRET, and optionally AUUKI_STRAVA_REDIRECT_URI and
//!      AUUKI_OAUTH_PORT.
//!
//! Build with `--features radio` to drive a real trainer; without it the service
//! answers scan and connect commands with an empty list and a disconnected device.

//!      AUUKI_TOKEN_PATH=<file> overrides where the loopback token is written.
//!      AUUKI_FTP_WATTS=<watts> sets FTP until the settings document (#34) lands.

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

fn default_credentials_dir() -> PathBuf {
    credentials_dir(
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

fn default_workouts_dir() -> PathBuf {
    workouts_dir(
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

/// The per-user data directory when the host names no credential directory.
fn credentials_dir(xdg_data_home: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = xdg_data_home {
        return dir.join("auuki").join("credentials");
    }
    if let Some(home) = home {
        return home
            .join(".local")
            .join("share")
            .join("auuki")
            .join("credentials");
    }
    PathBuf::from("auuki-credentials")
}

/// The workout library directory, beside the credential directory.
fn workouts_dir(xdg_data_home: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = xdg_data_home {
        return dir.join("auuki").join("workouts");
    }
    if let Some(home) = home {
        return home
            .join(".local")
            .join("share")
            .join("auuki")
            .join("workouts");
    }
    PathBuf::from("auuki-workouts")
}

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
    let fit = Some(
        std::env::var_os("AUUKI_FIT_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_FIT_PATH)),
    );
    // Finished rides live beside the configured FIT path, each under its own name.
    let activities = fit
        .as_ref()
        .and_then(|path| path.parent())
        .map(PathBuf::from);
    let paths = Paths {
        state: std::env::var_os("AUUKI_STATE_PATH").map(PathBuf::from),
        fit,
        activities,
        // The service always owns sync; only a test core passes `None`.
        credentials: Some(
            std::env::var_os("AUUKI_CREDENTIALS_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(default_credentials_dir),
        ),
        workouts: Some(
            std::env::var_os("AUUKI_WORKOUTS_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(default_workouts_dir),
        ),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_data_home_wins_for_the_default_credentials() {
        assert_eq!(
            credentials_dir(
                Some(PathBuf::from("/data")),
                Some(PathBuf::from("/home/rider"))
            ),
            PathBuf::from("/data/auuki/credentials")
        );
    }

    #[test]
    fn home_is_the_fallback_when_xdg_is_unset() {
        assert_eq!(
            credentials_dir(None, Some(PathBuf::from("/home/rider"))),
            PathBuf::from("/home/rider/.local/share/auuki/credentials")
        );
        assert_eq!(
            credentials_dir(None, None),
            PathBuf::from("auuki-credentials")
        );
    }
}
