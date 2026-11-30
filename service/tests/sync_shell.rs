//! The sync shell drives effects to a terminal state: OAuth exchange, token refresh before
//! an upload, rate-limit backoff, and the Strava poll loop.

mod common;

use std::sync::{Arc, Mutex};

use auuki_service::sync::credentials::{
    CredentialStore, Credentials, FileCredentialStore, MemoryCredentialStore,
};
use auuki_service::sync::http::HttpResponse;
use auuki_service::sync::shell::{Browser, Sleeper, SyncShell};
use auuki_service::sync::state::MAX_UPLOAD_POLLS;
use auuki_service::sync::strava::{
    OAuthConfig, OAuthState, StravaOAuthSettings, TokenBundle, TOKEN_URL, UPLOAD_URL,
};
use auuki_service::sync::{AuthState, Service, SyncError, UploadState};
use common::{ScratchDir, ScratchFile, ScriptedTransport};

const TOKEN: &str = include_str!("fixtures/sync/strava_token_response.json");
const PROCESSING: &str = include_str!("fixtures/sync/strava_upload_processing.json");
const READY: &str = include_str!("fixtures/sync/strava_upload_ready.json");
const FAILED: &str = include_str!("fixtures/sync/strava_upload_failed.json");
const ACTIVITIES: &str = include_str!("fixtures/sync/intervals_activities.json");
const CREATED: &str = include_str!("fixtures/sync/intervals_activity.json");

#[derive(Clone, Default)]
struct BrowserLog {
    urls: Arc<Mutex<Vec<String>>>,
}

impl BrowserLog {
    fn urls(&self) -> Vec<String> {
        self.urls.lock().expect("browser log").clone()
    }
}

impl Browser for BrowserLog {
    fn open(&self, url: &str) -> Result<(), SyncError> {
        self.urls.lock().expect("browser log").push(url.to_owned());
        Ok(())
    }
}

#[derive(Clone, Default)]
struct SleepLog {
    waits: Arc<Mutex<Vec<u64>>>,
}

impl SleepLog {
    fn waits(&self) -> Vec<u64> {
        self.waits.lock().expect("sleep log").clone()
    }
}

impl Sleeper for SleepLog {
    fn sleep(&self, seconds: u64) {
        self.waits.lock().expect("sleep log").push(seconds);
    }
}

fn settings() -> StravaOAuthSettings {
    StravaOAuthSettings::new(OAuthConfig::new("12345", "auuki://oauth"), "client-secret")
}

fn tokens(expires_at: u64, access: &str) -> TokenBundle {
    TokenBundle {
        access_token: access.to_owned(),
        refresh_token: Some("refresh-secret".to_owned()),
        expires_at: Some(expires_at),
        account: Some("Rider One".to_owned()),
    }
}

#[test]
fn the_oauth_handshake_persists_a_connected_bundle() {
    let transport = ScriptedTransport::new(vec![HttpResponse::new(200, TOKEN.as_bytes().to_vec())]);
    let store = Arc::new(MemoryCredentialStore::new());
    let browser = BrowserLog::default();
    let mut shell = SyncShell::new(
        transport.clone(),
        store.clone(),
        browser.clone(),
        SleepLog::default(),
        Some(settings()),
    );

    shell.connect(Service::Strava).expect("begin");
    assert!(matches!(
        shell.oauth_state(),
        OAuthState::Authorizing { .. }
    ));
    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Connecting
    );
    let url = browser.urls().pop().expect("authorization url");
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains("scope=activity%3Awrite%2Cactivity%3Aread_all"));

    let state = url
        .split("state=")
        .nth(1)
        .and_then(|tail| tail.split('&').next())
        .expect("state parameter")
        .to_owned();
    shell.strava_redirect("code-1", &state).expect("redirect");

    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Connected
    );
    assert_eq!(
        shell.state().slot(Service::Strava).account.as_deref(),
        Some("Rider One")
    );
    let stored = store
        .load(Service::Strava)
        .expect("load")
        .expect("stored bundle");
    assert_eq!(
        stored.strava_tokens().expect("tokens").access_token,
        "access-secret"
    );
    assert!(!format!("{stored:?}").contains("access-secret"));
}

#[test]
fn a_mismatched_redirect_never_reaches_the_token_endpoint() {
    let transport = ScriptedTransport::new(Vec::new());
    let mut shell = SyncShell::new(
        transport.clone(),
        MemoryCredentialStore::new(),
        BrowserLog::default(),
        SleepLog::default(),
        Some(settings()),
    );

    shell.connect(Service::Strava).expect("begin");
    let error = shell
        .strava_redirect("code-1", "not-the-state")
        .expect_err("state mismatch");

    assert_eq!(error, SyncError::OAuthStateMismatch);
    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Failed(SyncError::OAuthStateMismatch)
    );
    assert!(transport.requests().is_empty());
}

#[test]
fn a_fresh_process_restores_stored_tokens_without_a_request() {
    let scratch = ScratchDir::new("shell-restore");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::Strava {
            tokens: tokens(1_900_000_000, "access-secret"),
        })
        .expect("save");

    let transport = ScriptedTransport::new(Vec::new());
    let browser = BrowserLog::default();
    let mut shell = SyncShell::new(
        transport.clone(),
        FileCredentialStore::new(&scratch.path),
        browser.clone(),
        SleepLog::default(),
        Some(settings()),
    );
    shell.start().expect("restore");

    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Connected
    );
    assert!(transport.requests().is_empty());
    assert!(browser.urls().is_empty());
}

#[test]
fn an_expired_token_refreshes_before_the_upload() {
    let scratch = ScratchDir::new("shell-refresh");
    let fit = ScratchFile::new("shell-refresh");
    fit.write(b"FIT-BYTES");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::Strava {
            tokens: tokens(1_700_000_000, "old-access"),
        })
        .expect("save");

    let transport = ScriptedTransport::new(vec![
        HttpResponse::new(200, TOKEN.as_bytes().to_vec()),
        HttpResponse::new(201, READY.as_bytes().to_vec()),
    ]);
    let mut shell = SyncShell::new(
        transport.clone(),
        FileCredentialStore::new(&scratch.path),
        BrowserLog::default(),
        SleepLog::default(),
        Some(settings()),
    );
    shell.start().expect("restore");
    shell
        .upload(Service::Strava, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::Strava).upload,
        UploadState::Success
    );
    assert_eq!(
        shell.state().slot(Service::Strava).remote_id.as_deref(),
        Some("987654321")
    );
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].url, TOKEN_URL);
    assert_eq!(requests[1].url, UPLOAD_URL);
    assert_eq!(
        requests[1].header_value("authorization"),
        Some("Bearer access-secret")
    );
}

#[test]
fn a_rate_limited_upload_backs_off_and_retries_the_same_path() {
    let fit = ScratchFile::new("shell-backoff");
    fit.write(b"FIT-BYTES");
    let store = MemoryCredentialStore::new();
    store
        .save(&Credentials::Strava {
            tokens: tokens(u64::MAX, "access-secret"),
        })
        .expect("save");

    let transport = ScriptedTransport::new(vec![
        HttpResponse::new(429, Vec::new()).header("Retry-After", "7"),
        HttpResponse::new(201, PROCESSING.as_bytes().to_vec()),
        HttpResponse::new(200, READY.as_bytes().to_vec()),
    ]);
    let sleeper = SleepLog::default();
    let mut shell = SyncShell::new(
        transport.clone(),
        store,
        BrowserLog::default(),
        sleeper.clone(),
        Some(settings()),
    );
    shell.start().expect("restore");
    shell
        .upload(Service::Strava, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::Strava).upload,
        UploadState::Success
    );
    let requests = transport.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].url, UPLOAD_URL);
    assert_eq!(requests[1].url, UPLOAD_URL);
    assert!(requests[2].url.starts_with(&format!("{UPLOAD_URL}/")));
    assert_eq!(sleeper.waits(), vec![7, 5]);
}

#[test]
fn a_processing_upload_polls_until_the_activity_id() {
    let store = MemoryCredentialStore::new();
    store
        .save(&Credentials::Strava {
            tokens: tokens(u64::MAX, "access-secret"),
        })
        .expect("save");
    let fit = ScratchFile::new("shell-poll");
    fit.write(b"FIT-BYTES");
    let transport = ScriptedTransport::new(vec![
        HttpResponse::new(201, PROCESSING.as_bytes().to_vec()),
        HttpResponse::new(200, PROCESSING.as_bytes().to_vec()),
        HttpResponse::new(200, READY.as_bytes().to_vec()),
    ]);
    let sleeper = SleepLog::default();
    let mut shell = SyncShell::new(
        transport.clone(),
        store,
        BrowserLog::default(),
        sleeper.clone(),
        Some(settings()),
    );
    shell.start().expect("restore");
    shell
        .upload(Service::Strava, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::Strava).upload,
        UploadState::Success
    );
    assert_eq!(
        shell.state().slot(Service::Strava).remote_id.as_deref(),
        Some("987654321")
    );
    assert_eq!(sleeper.waits(), vec![5, 5]);
    assert_eq!(transport.requests().len(), 3);
}

#[test]
fn a_processing_error_ends_the_upload_as_failed() {
    let store = MemoryCredentialStore::new();
    store
        .save(&Credentials::Strava {
            tokens: tokens(u64::MAX, "access-secret"),
        })
        .expect("save");
    let fit = ScratchFile::new("shell-processing-fail");
    fit.write(b"FIT-BYTES");
    let transport = ScriptedTransport::new(vec![
        HttpResponse::new(201, PROCESSING.as_bytes().to_vec()),
        HttpResponse::new(200, FAILED.as_bytes().to_vec()),
    ]);
    let mut shell = SyncShell::new(
        transport,
        store,
        BrowserLog::default(),
        SleepLog::default(),
        Some(settings()),
    );
    shell.start().expect("restore");
    shell
        .upload(Service::Strava, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::Strava).upload,
        UploadState::Fail
    );
    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Connected
    );
}

#[test]
fn a_poll_loop_that_never_finishes_gives_up_in_ten_attempts() {
    let store = MemoryCredentialStore::new();
    store
        .save(&Credentials::Strava {
            tokens: tokens(u64::MAX, "access-secret"),
        })
        .expect("save");
    let fit = ScratchFile::new("shell-poll-timeout");
    fit.write(b"FIT-BYTES");
    let mut responses = vec![HttpResponse::new(201, PROCESSING.as_bytes().to_vec())];
    for _ in 0..MAX_UPLOAD_POLLS {
        responses.push(HttpResponse::new(200, PROCESSING.as_bytes().to_vec()));
    }
    let transport = ScriptedTransport::new(responses);
    let sleeper = SleepLog::default();
    let mut shell = SyncShell::new(
        transport.clone(),
        store,
        BrowserLog::default(),
        sleeper.clone(),
        Some(settings()),
    );
    shell.start().expect("restore");
    shell
        .upload(Service::Strava, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::Strava).upload,
        UploadState::Fail
    );
    assert_eq!(transport.requests().len(), 1 + MAX_UPLOAD_POLLS as usize);
    assert_eq!(sleeper.waits().len(), MAX_UPLOAD_POLLS as usize);
}

#[test]
fn an_intervals_key_is_stored_protected_and_its_upload_is_synchronous() {
    let scratch = ScratchDir::new("shell-intervals");
    let fit = ScratchFile::new("shell-intervals");
    fit.write(b"FIT-BYTES");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::IntervalsIcu {
            athlete_id: "i42".to_owned(),
            api_key: "key-secret".to_owned(),
        })
        .expect("save");

    let transport = ScriptedTransport::new(vec![
        HttpResponse::new(200, ACTIVITIES.as_bytes().to_vec()),
        HttpResponse::new(200, CREATED.as_bytes().to_vec()),
    ]);
    let mut shell = SyncShell::new(
        transport.clone(),
        FileCredentialStore::new(&scratch.path),
        BrowserLog::default(),
        SleepLog::default(),
        Some(settings()),
    );
    shell.connect(Service::IntervalsIcu).expect("connect");
    shell
        .upload(Service::IntervalsIcu, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::IntervalsIcu).auth,
        AuthState::Connected
    );
    assert_eq!(
        shell.state().slot(Service::IntervalsIcu).upload,
        UploadState::Success
    );
    assert_eq!(
        shell
            .state()
            .slot(Service::IntervalsIcu)
            .remote_id
            .as_deref(),
        Some("i123458")
    );
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[0]
        .header_value("authorization")
        .is_some_and(|value| value.starts_with("Basic ")));
    assert!(!format!("{requests:?}").contains("key-secret"));
}

#[test]
fn a_rejected_refresh_fails_the_connection_instead_of_retrying_forever() {
    let scratch = ScratchDir::new("shell-refresh-fail");
    let fit = ScratchFile::new("shell-refresh-fail");
    fit.write(b"FIT-BYTES");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::Strava {
            tokens: tokens(1_700_000_000, "old-access"),
        })
        .expect("save");
    let transport = ScriptedTransport::new(vec![HttpResponse::new(401, Vec::new())]);
    let mut shell = SyncShell::new(
        transport.clone(),
        FileCredentialStore::new(&scratch.path),
        BrowserLog::default(),
        SleepLog::default(),
        Some(settings()),
    );
    shell.start().expect("restore");
    shell
        .upload(Service::Strava, fit.path.clone())
        .expect("upload");

    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Failed(SyncError::Unauthorized)
    );
    assert_eq!(
        shell.state().slot(Service::Strava).upload,
        UploadState::Fail
    );
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(transport.requests()[0].url, TOKEN_URL);
}

#[test]
fn a_cancelled_authorization_can_be_retried_with_a_fresh_browser_handoff() {
    let transport = ScriptedTransport::new(Vec::new());
    let browser = BrowserLog::default();
    let mut shell = SyncShell::new(
        transport,
        MemoryCredentialStore::new(),
        browser.clone(),
        SleepLog::default(),
        Some(settings()),
    );

    shell.connect(Service::Strava).expect("begin");
    assert!(matches!(
        shell.oauth_state(),
        OAuthState::Authorizing { .. }
    ));
    shell
        .fail_connect(
            Service::Strava,
            SyncError::Configuration {
                message: "Denied by rider".to_owned(),
            },
        )
        .expect("failed connect");
    assert_eq!(
        shell.state().slot(Service::Strava).auth,
        AuthState::Failed(SyncError::Configuration {
            message: "Denied by rider".to_owned(),
        })
    );

    // A second connect must start a new authorization, not reuse the abandoned verifier.
    shell.connect(Service::Strava).expect("retry");
    assert_eq!(browser.urls().len(), 2);
    assert_ne!(browser.urls()[0], browser.urls()[1]);
}
