//! The production sync worker: it owns the [SyncShell] for the life of the service.
//!
//! The core never performs sync I/O. A worker thread owns the shell, the TLS transport, the
//! protected credential file and the browser handoff, and reports each state change back to
//! the core as [CoreMsg::SyncSnapshot]. Upload polling and rate-limit backoff can sleep for
//! tens of seconds without stopping the ride clock.
//!
//! The worker is intentionally generic over its four seams ([HttpTransport], [CredentialStore],
//! [Browser], [Sleeper]) in [run_worker], so a lifecycle test drives the same loop with a
//! recorded transport and no network.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;

use auuki_protocol::{PlannedWorkouts, SyncSnapshot};

use crate::service::CoreMsg;
use crate::sync::callback::CallbackHandle;
use crate::sync::credentials::{CredentialStore, FileCredentialStore};
use crate::sync::error::SyncError;
use crate::sync::http::HttpTransport;
use crate::sync::intervals::{select_today, PlannedQuery};
use crate::sync::platform::{SystemBrowser, ThreadSleeper};
use crate::sync::shell::{Browser, Sleeper, SyncShell};
use crate::sync::state::{AuthState, Service};
use crate::sync::strava::{OAuthConfig, StravaOAuthSettings};
use crate::sync::tls::TlsTransport;

/// The loopback port the Strava app registers. Override with [OAUTH_PORT_ENV] when the
/// registration uses another port.
pub const DEFAULT_OAUTH_PORT: u16 = 41874;

/// Where the protected credential files live. On Android the host sets this to a directory
/// inside the app's private files dir.
pub const CREDENTIALS_DIR_ENV: &str = "AUUKI_CREDENTIALS_DIR";
/// Overrides the loopback callback port.
pub const OAUTH_PORT_ENV: &str = "AUUKI_OAUTH_PORT";
/// Strava application client id. Without it and the secret, Strava stays unconfigured.
pub const STRAVA_CLIENT_ID_ENV: &str = "AUUKI_STRAVA_CLIENT_ID";
/// Strava application client secret.
pub const STRAVA_CLIENT_SECRET_ENV: &str = "AUUKI_STRAVA_CLIENT_SECRET";
/// Overrides the redirect URI derived from the callback listener.
pub const STRAVA_REDIRECT_URI_ENV: &str = "AUUKI_STRAVA_REDIRECT_URI";

/// Enough room for a connect, a redirect and a finished-ride upload without dropping work.
const REQUEST_QUEUE: usize = 32;

/// Work for the sync worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Connect(Service),
    Disconnect(Service),
    StravaRedirect {
        code: String,
        state: String,
    },
    /// The browser came back with an OAuth error instead of a code.
    StravaRejected {
        message: String,
    },
    /// Upload the finished ride at this path to every connected service.
    Upload(PathBuf),
    /// Fetch the Intervals.icu calendar around today.
    RefreshPlanned,
    Shutdown,
}

/// The core's handle to the worker. Dropping it stops the callback listener and closes the
/// request channel.
pub struct Link {
    requests: SyncSender<Request>,
    _callback: Option<CallbackHandle>,
}

impl Link {
    /// A clone of the request queue for the core. The link stays alive in the core loop so
    /// the callback listener lives as long as the worker.
    pub fn sender(&self) -> SyncSender<Request> {
        self.requests.clone()
    }
}

/// Queue one request without blocking. A full queue means an upload is in flight; the caller
/// logs and moves on rather than stopping the ride clock.
pub fn enqueue(sender: &SyncSender<Request>, request: Request) {
    if sender.try_send(request).is_err() {
        eprintln!("sync: request queue is full or the worker has stopped");
    }
}

/// Start the production worker.
///
/// Returns an error only when the worker thread cannot be spawned. A callback port that is
/// already taken is logged: the connection flow still starts, but the redirect has nowhere to
/// land, which is exactly the failure a rider sees if another process owns the port.
pub fn spawn(credentials_dir: PathBuf, updates: SyncSender<CoreMsg>) -> io::Result<Link> {
    let (requests, inbox) = mpsc::sync_channel(REQUEST_QUEUE);
    let callback = match CallbackHandle::bind(oauth_port(), requests.clone()) {
        Ok(callback) => Some(callback),
        Err(error) => {
            eprintln!("sync: strava callback unavailable: {error}");
            None
        }
    };
    let settings = settings_from_env(callback.as_ref().map(CallbackHandle::redirect_uri));
    let shell = SyncShell::new(
        TlsTransport::new(),
        FileCredentialStore::new(credentials_dir),
        SystemBrowser,
        ThreadSleeper,
        settings,
    );
    thread::Builder::new()
        .name("auuki-sync".to_owned())
        .spawn(move || run_worker(shell, inbox, updates))?;
    Ok(Link {
        requests,
        _callback: callback,
    })
}

fn oauth_port() -> u16 {
    std::env::var(OAUTH_PORT_ENV)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_OAUTH_PORT)
}

fn settings_from_env(redirect_uri: Option<String>) -> Option<StravaOAuthSettings> {
    settings_from(|name| std::env::var(name).ok(), redirect_uri)
}

/// Build the Strava settings from a variable lookup and the bound redirect URI.
///
/// All three values are required: a missing piece leaves Strava unconfigured instead of
/// opening a browser that cannot come back.
pub fn settings_from(
    lookup: impl Fn(&str) -> Option<String>,
    redirect_uri: Option<String>,
) -> Option<StravaOAuthSettings> {
    let present = |name: &str| lookup(name).filter(|value| !value.trim().is_empty());
    let client_id = present(STRAVA_CLIENT_ID_ENV)?;
    let client_secret = present(STRAVA_CLIENT_SECRET_ENV)?;
    let redirect_uri = present(STRAVA_REDIRECT_URI_ENV).or(redirect_uri)?;
    Some(StravaOAuthSettings::new(
        OAuthConfig::new(client_id, redirect_uri),
        client_secret,
    ))
}

/// Restore stored credentials, then serve requests until the core drops its handle.
pub fn run_worker<T, C, B, S>(
    mut shell: SyncShell<T, C, B, S>,
    inbox: Receiver<Request>,
    updates: SyncSender<CoreMsg>,
) where
    T: HttpTransport,
    C: CredentialStore,
    B: Browser,
    S: Sleeper,
{
    if let Err(error) = shell.start() {
        eprintln!("sync: restore stored credentials: {error}");
    }
    if publish(&shell, &updates).is_err() {
        return;
    }
    // A restored Intervals.icu account has a calendar ready to read. The fetch runs before
    // the request loop so the first attached view does not wait for a command.
    if intervals_connected(&shell) {
        refresh_planned(&shell, &updates);
    }

    while let Ok(request) = inbox.recv() {
        let result = match request {
            Request::Connect(service) => {
                let result = shell.connect(service);
                if result.is_ok() && service == Service::IntervalsIcu && intervals_connected(&shell)
                {
                    refresh_planned(&shell, &updates);
                }
                result
            }
            Request::Disconnect(service) => shell.disconnect(service),
            Request::StravaRedirect { code, state } => shell.strava_redirect(&code, &state),
            Request::StravaRejected { message } => {
                shell.fail_connect(Service::Strava, SyncError::Configuration { message })
            }
            Request::Upload(path) => {
                upload_connected(&mut shell, &path);
                Ok(())
            }
            Request::RefreshPlanned => {
                refresh_planned(&shell, &updates);
                Ok(())
            }
            Request::Shutdown => break,
        };
        if let Err(error) = result {
            eprintln!("sync: {error}");
        }
        if publish(&shell, &updates).is_err() {
            break;
        }
    }
}

/// True while the calendar can be read.
fn intervals_connected<T, C, B, S>(shell: &SyncShell<T, C, B, S>) -> bool {
    matches!(
        shell.state().slot(Service::IntervalsIcu).auth,
        AuthState::Connected
    )
}

/// Fetch the calendar around today and hand the selected rows to the core. A failure is a
/// value on the wire, never a silent empty calendar.
fn refresh_planned<T, C, B, S>(shell: &SyncShell<T, C, B, S>, updates: &SyncSender<CoreMsg>)
where
    T: HttpTransport,
    C: CredentialStore,
    B: Browser,
    S: Sleeper,
{
    let now = crate::state::unix_seconds();
    let query = PlannedQuery {
        oldest: Some(crate::history::civil_date(now - 86_400)),
        newest: Some(crate::history::civil_date(now + 86_400)),
    };
    let planned = match shell.planned_workouts(&query) {
        Ok(events) => {
            let mut planned = PlannedWorkouts {
                workouts: events.iter().map(|event| event.planned()).collect(),
                ..PlannedWorkouts::default()
            };
            select_today(&mut planned, &crate::history::civil_date(now));
            planned
        }
        Err(error) => PlannedWorkouts {
            error: Some(format!("planned workouts unavailable: {error}")),
            ..PlannedWorkouts::default()
        },
    };
    let _ = updates.send(CoreMsg::Planned(planned));
}

/// Upload one finished ride to every connected service. A failure is already recorded in that
/// service's slot; the other service still gets its copy.
fn upload_connected<T, C, B, S>(shell: &mut SyncShell<T, C, B, S>, path: &Path)
where
    T: HttpTransport,
    C: CredentialStore,
    B: Browser,
    S: Sleeper,
{
    for service in [Service::Strava, Service::IntervalsIcu] {
        let connected = matches!(shell.state().slot(service).auth, AuthState::Connected);
        if connected {
            if let Err(error) = shell.upload(service, path.to_path_buf()) {
                eprintln!("sync: upload to {}: {error}", service.label());
            }
        }
    }
}

fn publish<T, C, B, S>(
    shell: &SyncShell<T, C, B, S>,
    updates: &SyncSender<CoreMsg>,
) -> Result<(), ()> {
    let snapshot = SyncSnapshot::from(shell.state());
    updates
        .send(CoreMsg::SyncSnapshot(snapshot))
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use auuki_protocol::SyncAuthState;

    use crate::sync::credentials::{Credentials, MemoryCredentialStore};
    use crate::sync::http::{HttpRequest, HttpResponse, HttpTransport, TransportError};
    use crate::sync::state::Service;

    #[derive(Clone, Default)]
    struct RecordedTransport {
        requests: Arc<Mutex<Vec<HttpRequest>>>,
    }

    impl RecordedTransport {
        fn requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().expect("requests").clone()
        }
    }

    impl HttpTransport for RecordedTransport {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.requests.lock().expect("requests").push(request);
            Ok(HttpResponse::new(200, b"[]".to_vec()))
        }
    }

    #[derive(Clone, Default)]
    struct NoBrowser;

    impl Browser for NoBrowser {
        fn open(&self, _url: &str) -> Result<(), SyncError> {
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct NoSleep;

    impl Sleeper for NoSleep {
        fn sleep(&self, _seconds: u64) {}
    }

    fn next_snapshot(updates: &Receiver<CoreMsg>) -> SyncSnapshot {
        // A calendar report from the startup fetch may arrive between sync snapshots.
        loop {
            match updates
                .recv_timeout(Duration::from_secs(2))
                .expect("snapshot")
            {
                CoreMsg::SyncSnapshot(snapshot) => return snapshot,
                CoreMsg::Planned(_) => continue,
                _ => panic!("expected a sync snapshot"),
            }
        }
    }

    #[test]
    fn the_worker_restores_then_serves_disconnect_and_connect_without_a_ride_thread() {
        let store = Arc::new(MemoryCredentialStore::new());
        store
            .save(&Credentials::IntervalsIcu {
                athlete_id: "i42".to_owned(),
                api_key: "key-secret".to_owned(),
            })
            .expect("store key");
        let transport = RecordedTransport::default();
        let shell = SyncShell::new(transport.clone(), store, NoBrowser, NoSleep, None);

        let (requests, inbox) = mpsc::sync_channel(4);
        let (updates, snapshots) = mpsc::sync_channel(4);
        let worker = thread::spawn(move || run_worker(shell, inbox, updates));

        let restored = next_snapshot(&snapshots);
        assert_eq!(restored.intervals_icu.auth, SyncAuthState::Connected);
        assert_eq!(restored.intervals_icu.account.as_deref(), Some("i42"));

        // A restored Intervals.icu account fetches its calendar without a command.
        match snapshots.recv_timeout(Duration::from_secs(2)) {
            Ok(CoreMsg::Planned(planned)) => {
                assert!(
                    planned.workouts.is_empty(),
                    "the recorded calendar is empty"
                );
                assert!(planned.error.is_none());
            }
            _ => panic!("the worker must report the startup calendar fetch"),
        }

        requests
            .send(Request::Disconnect(Service::IntervalsIcu))
            .expect("disconnect");
        let disconnected = next_snapshot(&snapshots);
        assert_eq!(disconnected.intervals_icu.auth, SyncAuthState::Disconnected);

        // No Strava settings: the connect fails as a value and reports Failed.
        let before = transport.requests().len();
        requests
            .send(Request::Connect(Service::Strava))
            .expect("connect");
        let failed = next_snapshot(&snapshots);
        assert_eq!(failed.strava.auth, SyncAuthState::Failed);
        assert_eq!(
            transport.requests().len(),
            before,
            "a failed connect did not invent a request"
        );

        requests.send(Request::Shutdown).expect("shutdown");
        worker.join().expect("worker exits");
    }

    #[test]
    fn strava_settings_require_every_value() {
        let mut values = HashMap::new();
        values.insert(STRAVA_CLIENT_ID_ENV, "12345");
        values.insert(STRAVA_CLIENT_SECRET_ENV, "client-secret");
        let lookup = |name: &str| values.get(name).map(|value| (*value).to_owned());

        assert!(settings_from(lookup, None).is_none(), "no redirect URI");

        let settings = settings_from(
            lookup,
            Some("http://127.0.0.1:41874/oauth/strava".to_owned()),
        )
        .expect("configured");
        assert_eq!(settings.config.client_id, "12345");
        assert_eq!(
            settings.config.redirect_uri,
            "http://127.0.0.1:41874/oauth/strava"
        );
        assert!(!format!("{settings:?}").contains("client-secret"));
    }

    #[test]
    fn an_explicit_redirect_uri_wins_over_the_bound_callback() {
        let mut values = HashMap::new();
        values.insert(STRAVA_CLIENT_ID_ENV, "12345");
        values.insert(STRAVA_CLIENT_SECRET_ENV, "client-secret");
        values.insert(STRAVA_REDIRECT_URI_ENV, "auuki://oauth");
        let lookup = |name: &str| values.get(name).map(|value| (*value).to_owned());

        let settings = settings_from(lookup, Some("http://127.0.0.1:1/oauth/strava".to_owned()))
            .expect("configured");
        assert_eq!(settings.config.redirect_uri, "auuki://oauth");
    }
}
