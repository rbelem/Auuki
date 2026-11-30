//! Strava scaffold: checked OAuth state transitions and the asynchronous upload object.

mod common;

use auuki_service::sync::http::{HttpResponse, Method};
use auuki_service::sync::strava::{
    oauth_transition, parse_upload, OAuthConfig, OAuthEffect, OAuthEvent, OAuthState, PkcePair,
    StravaClient, StravaUploadStatus, TokenBundle, AUTHORIZE_URL, REQUIRED_SCOPES, UPLOAD_URL,
};
use auuki_service::sync::SyncError;
use common::{contains, ScratchFile, ScriptedTransport};

const PROCESSING: &str = include_str!("fixtures/sync/strava_upload_processing.json");
const READY: &str = include_str!("fixtures/sync/strava_upload_ready.json");
const FAILED: &str = include_str!("fixtures/sync/strava_upload_failed.json");

fn config() -> OAuthConfig {
    OAuthConfig::new("12345", "auuki://oauth")
}

fn pkce() -> PkcePair {
    PkcePair {
        verifier: "verifier-abc".to_owned(),
        challenge: "challenge-abc".to_owned(),
    }
}

fn authorizing() -> OAuthState {
    oauth_transition(
        OAuthState::Disconnected,
        OAuthEvent::Begin {
            state: "csrf-9".to_owned(),
            pkce: pkce(),
        },
        &config(),
    )
    .0
}

#[test]
fn oauth_opens_an_s256_url_with_both_required_scopes() {
    let (state, effects) = oauth_transition(
        OAuthState::Disconnected,
        OAuthEvent::Begin {
            state: "csrf-9".to_owned(),
            pkce: pkce(),
        },
        &config(),
    );

    assert!(matches!(state, OAuthState::Authorizing { .. }));
    let OAuthEffect::OpenAuthorization { url } = &effects[0] else {
        panic!("expected an authorization URL, got {:?}", effects);
    };
    assert!(url.starts_with(AUTHORIZE_URL));
    assert!(url.contains("client_id=12345"));
    assert!(url.contains("redirect_uri=auuki%3A%2F%2Foauth"));
    assert!(url.contains("state=csrf-9"));
    assert!(url.contains("code_challenge=challenge-abc"));
    assert!(url.contains("code_challenge_method=S256"));
    let scope = url
        .split("scope=")
        .nth(1)
        .and_then(|tail| tail.split('&').next())
        .expect("scope parameter");
    assert_eq!(scope, "activity%3Awrite%2Cactivity%3Aread_all");
    for required in REQUIRED_SCOPES {
        assert!(url.contains(&required.replace(':', "%3A")));
    }
}

#[test]
fn oauth_exchanges_only_after_the_state_matches() {
    let (state, effects) = oauth_transition(
        authorizing(),
        OAuthEvent::Redirected {
            code: "code-1".to_owned(),
            state: "csrf-9".to_owned(),
        },
        &config(),
    );

    assert_eq!(
        state,
        OAuthState::Exchanging {
            verifier: "verifier-abc".to_owned()
        }
    );
    let OAuthEffect::ExchangeCode { code, verifier } = &effects[0] else {
        panic!("expected ExchangeCode, got {:?}", effects);
    };
    assert_eq!(code, "code-1");
    assert_eq!(verifier, "verifier-abc");
    assert!(!format!("{:?}", effects[0]).contains("verifier-abc"));
}

#[test]
fn a_mismatched_state_never_reaches_the_token_endpoint() {
    let (state, effects) = oauth_transition(
        authorizing(),
        OAuthEvent::Redirected {
            code: "stolen".to_owned(),
            state: "not-the-state".to_owned(),
        },
        &config(),
    );

    assert_eq!(state, OAuthState::Failed(SyncError::OAuthStateMismatch));
    assert!(effects.is_empty());
}

#[test]
fn an_exchange_stores_tokens_behind_a_redacted_debug() {
    let tokens = TokenBundle {
        access_token: "access-secret".to_owned(),
        refresh_token: Some("refresh-secret".to_owned()),
        expires_at: Some(1_800_000_000),
    };
    let exchanging = oauth_transition(
        authorizing(),
        OAuthEvent::Redirected {
            code: "code-1".to_owned(),
            state: "csrf-9".to_owned(),
        },
        &config(),
    )
    .0;

    let (state, effects) = oauth_transition(
        exchanging,
        OAuthEvent::Exchanged {
            tokens: tokens.clone(),
        },
        &config(),
    );

    assert_eq!(state, OAuthState::Connected);
    assert!(matches!(effects[0], OAuthEffect::PersistTokens(_)));
    let debug = format!("{:?}", effects[0]);
    assert!(!debug.contains("access-secret"));
    assert!(!debug.contains("refresh-secret"));
    assert!(debug.contains("<redacted>"));
    assert!(!format!("{tokens:?}").contains("access-secret"));
}

#[test]
fn disconnect_forgets_stored_tokens() {
    let (state, effects) =
        oauth_transition(OAuthState::Connected, OAuthEvent::Disconnect, &config());

    assert_eq!(state, OAuthState::Disconnected);
    assert_eq!(effects, vec![OAuthEffect::ForgetTokens]);
}

#[test]
fn upload_objects_map_to_three_outcomes() {
    let processing = parse_upload(PROCESSING.as_bytes()).expect("processing");
    assert_eq!(processing.id, 16_486_788);
    assert_eq!(processing.status, StravaUploadStatus::Processing);

    let ready = parse_upload(READY.as_bytes()).expect("ready");
    assert_eq!(
        ready.status,
        StravaUploadStatus::Ready {
            activity_id: 987_654_321
        }
    );

    let failed = parse_upload(FAILED.as_bytes()).expect("failed");
    assert_eq!(
        failed.status,
        StravaUploadStatus::Failed {
            error: "The created activity has no data.".to_owned()
        }
    );
}

#[test]
fn submit_upload_reads_the_fit_at_call_time() {
    let scratch = ScratchFile::new("strava-race");
    scratch.write(b"STRAVA-ONE");
    let transport = ScriptedTransport::new(vec![
        HttpResponse::new(201, PROCESSING.as_bytes().to_vec()),
        HttpResponse::new(201, PROCESSING.as_bytes().to_vec()),
    ]);
    let seen = transport.clone();
    let client = StravaClient::new(transport, "token-secret");

    client.submit_upload(&scratch.path).expect("first upload");
    let first = seen.last_request();
    assert_eq!(first.method, Method::Post);
    assert_eq!(first.url, UPLOAD_URL);
    assert_eq!(
        first.header_value("authorization"),
        Some("Bearer token-secret")
    );
    assert!(contains(&first.body, b"STRAVA-ONE"));
    assert!(contains(&first.body, b"name=\"data_type\""));
    assert!(contains(&first.body, b"fit"));

    scratch.write(b"STRAVA-TWO");
    client.submit_upload(&scratch.path).expect("second upload");
    let second = seen.last_request();
    assert!(contains(&second.body, b"STRAVA-TWO"));
    assert!(!contains(&second.body, b"STRAVA-ONE"));
}

#[test]
fn poll_upload_returns_a_terminal_activity() {
    let transport = ScriptedTransport::new(vec![HttpResponse::new(200, READY.as_bytes().to_vec())]);
    let seen = transport.clone();
    let client = StravaClient::new(transport, "token-secret");

    let upload = client.poll_upload(16_486_788).expect("poll");

    assert_eq!(
        upload.status,
        StravaUploadStatus::Ready {
            activity_id: 987_654_321
        }
    );
    let request = seen.last_request();
    assert_eq!(request.method, Method::Get);
    assert_eq!(request.url, format!("{UPLOAD_URL}/16486788"));
}

#[test]
fn debug_redacts_the_access_token_everywhere() {
    let transport = ScriptedTransport::new(vec![HttpResponse::new(200, READY.as_bytes().to_vec())]);
    let seen = transport.clone();
    let client = StravaClient::new(transport, "token-secret");

    assert!(!format!("{client:?}").contains("token-secret"));
    client.poll_upload(16_486_788).expect("poll");
    let debug = format!("{:?}", seen.last_request());
    assert!(!debug.contains("token-secret"));
    assert!(debug.contains("<redacted>"));
}
