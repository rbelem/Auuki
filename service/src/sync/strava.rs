//! Strava scaffold: the OAuth state machine and the upload object.
//!
//! The slice deliberately stops short of two pieces that need platform work:
//!
//! * **PKCE generation.** The machine accepts a verifier/challenge pair and validates the
//!   returned `state`; producing an S256 challenge needs a SHA-256 implementation and a
//!   platform browser handoff, which is follow-up work. [OAuthEffect::OpenAuthorization]
//!   carries the URL the shell opens.
//! * **Token exchange and refresh.** [OAuthEffect::ExchangeCode] hands the code and verifier
//!   to the shell; the token endpoint response becomes [OAuthEvent::Exchanged]. Refreshing an
//!   expired token and persisting the bundle in platform-protected storage are follow-up.
//!
//! The upload path is implemented against the same HTTP seam as Intervals.icu, but Strava
//! uploads are asynchronous: `submit_upload` returns a processing object, and the caller must
//! poll `poll_upload` until [StravaUploadStatus::Ready] or [StravaUploadStatus::Failed].
//! Wiring that polling loop into the sync state machine is follow-up.
//!
//! Scopes are `activity:write` and `activity:read_all`. The PWA only requested
//! `activity:write`, which is why it could never download a completed ride.

use std::fmt;
use std::path::Path;

use serde::Deserialize;

use crate::sync::error::SyncError;
use crate::sync::http::{
    bearer_authorization, check_status, encode_component, multipart_body, parse_json, HttpRequest,
    HttpTransport, MultipartPart,
};

pub const AUTHORIZE_URL: &str = "https://www.strava.com/oauth/authorize";
pub const UPLOAD_URL: &str = "https://www.strava.com/api/v3/uploads";
pub const REQUIRED_SCOPES: [&str; 2] = ["activity:write", "activity:read_all"];
const MULTIPART_BOUNDARY: &str = "auuki-strava-boundary-k3Jd8QpLmN0r";

/// The parts of a Strava app registration the authorization URL needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthConfig {
    pub client_id: String,
    pub redirect_uri: String,
}

impl OAuthConfig {
    pub fn new(client_id: impl Into<String>, redirect_uri: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            redirect_uri: redirect_uri.into(),
        }
    }
}

/// A code verifier and its S256 challenge, produced by the platform shell.
#[derive(Clone, PartialEq, Eq)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

impl fmt::Debug for PkcePair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkcePair")
            .field("verifier", &"<redacted>")
            .field("challenge", &self.challenge)
            .finish()
    }
}

/// The tokens an exchange returns. Debug never prints them.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenBundle {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<u64>,
}

impl fmt::Debug for TokenBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenBundle")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Strava's OAuth handshake. A checked `state` parameter is part of the machine, not the
/// shell: a redirect whose state does not match the request fails without an exchange.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OAuthState {
    #[default]
    Disconnected,
    Authorizing {
        state: String,
        verifier: String,
        challenge: String,
    },
    Exchanging {
        verifier: String,
    },
    Connected,
    Failed(SyncError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthEvent {
    Begin {
        state: String,
        pkce: PkcePair,
        config: OAuthConfig,
    },
    Redirected {
        code: String,
        state: String,
    },
    Exchanged {
        tokens: TokenBundle,
    },
    ExchangeFailed {
        error: SyncError,
    },
    Disconnect,
}

/// Work the shell performs. Secrets in an effect are redacted by its `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub enum OAuthEffect {
    /// Open this URL in the platform browser.
    OpenAuthorization { url: String },
    /// POST the code and verifier to Strava's token endpoint.
    ExchangeCode { code: String, verifier: String },
    /// Persist the bundle in platform-protected storage.
    PersistTokens(TokenBundle),
    /// Drop the stored bundle.
    ForgetTokens,
}

impl fmt::Debug for OAuthEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OAuthEffect::OpenAuthorization { url } => f
                .debug_struct("OpenAuthorization")
                .field("url", url)
                .finish(),
            OAuthEffect::ExchangeCode { .. } => f
                .debug_struct("ExchangeCode")
                .field("code", &"<redacted>")
                .field("verifier", &"<redacted>")
                .finish(),
            OAuthEffect::PersistTokens(tokens) => {
                f.debug_tuple("PersistTokens").field(tokens).finish()
            }
            OAuthEffect::ForgetTokens => f.write_str("ForgetTokens"),
        }
    }
}

/// Build the authorization URL with PKCE and both required scopes.
pub fn authorization_url(config: &OAuthConfig, state: &str, challenge: &str) -> String {
    let scope = REQUIRED_SCOPES.join(",");
    format!(
        "{AUTHORIZE_URL}?client_id={}&redirect_uri={}&response_type=code&approval_prompt=auto&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        encode_component(&config.client_id),
        encode_component(&config.redirect_uri),
        encode_component(&scope),
        encode_component(state),
        encode_component(challenge),
    )
}

/// Pure OAuth reducer.
pub fn oauth_transition(state: OAuthState, event: OAuthEvent) -> (OAuthState, Vec<OAuthEffect>) {
    let mut effects = Vec::new();
    let next = match event {
        OAuthEvent::Begin {
            state: request_state,
            pkce,
            config,
        } => {
            if matches!(
                state,
                OAuthState::Authorizing { .. } | OAuthState::Exchanging { .. }
            ) {
                return (state, effects);
            }
            let url = authorization_url(&config, &request_state, &pkce.challenge);
            effects.push(OAuthEffect::OpenAuthorization { url });
            OAuthState::Authorizing {
                state: request_state,
                verifier: pkce.verifier,
                challenge: pkce.challenge,
            }
        }

        OAuthEvent::Redirected { code, state: got } => match state {
            OAuthState::Authorizing {
                state: expected,
                verifier,
                ..
            } if expected == got => {
                effects.push(OAuthEffect::ExchangeCode {
                    code,
                    verifier: verifier.clone(),
                });
                OAuthState::Exchanging { verifier }
            }
            OAuthState::Authorizing { .. } => OAuthState::Failed(SyncError::OAuthStateMismatch),
            // A redirect when no authorization is in flight is not part of this flow.
            _ => state,
        },

        OAuthEvent::Exchanged { tokens } => match state {
            OAuthState::Exchanging { .. } => {
                effects.push(OAuthEffect::PersistTokens(tokens));
                OAuthState::Connected
            }
            _ => state,
        },

        OAuthEvent::ExchangeFailed { error } => match state {
            OAuthState::Exchanging { .. } => OAuthState::Failed(error),
            _ => state,
        },

        OAuthEvent::Disconnect => {
            if matches!(state, OAuthState::Disconnected) {
                state
            } else {
                effects.push(OAuthEffect::ForgetTokens);
                OAuthState::Disconnected
            }
        }
    };

    (next, effects)
}

/// The asynchronous upload object Strava returns from `POST /uploads` and `GET /uploads/{id}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StravaUploadStatus {
    Processing,
    Ready { activity_id: u64 },
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StravaUpload {
    pub id: u64,
    pub status: StravaUploadStatus,
}

#[derive(Deserialize)]
struct RawStravaUpload {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    id_str: Option<String>,
    #[serde(default)]
    activity_id: Option<u64>,
    #[serde(default)]
    activity_id_str: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

/// Parse the upload object, mapping its three documented outcomes to one enum.
pub fn parse_upload(bytes: &[u8]) -> Result<StravaUpload, SyncError> {
    let raw: RawStravaUpload = parse_json(bytes)?;
    let id = raw
        .id
        .or_else(|| raw.id_str.and_then(|value| value.parse().ok()))
        .ok_or_else(|| SyncError::MalformedResponse {
            message: "strava upload has no id".to_owned(),
        })?;
    let status = if let Some(error) = raw.error.filter(|error| !error.is_empty()) {
        StravaUploadStatus::Failed { error }
    } else if let Some(activity_id) = raw
        .activity_id
        .or_else(|| raw.activity_id_str.and_then(|value| value.parse().ok()))
    {
        StravaUploadStatus::Ready { activity_id }
    } else if raw
        .status
        .as_deref()
        .is_some_and(|status| status.to_ascii_lowercase().contains("error"))
    {
        StravaUploadStatus::Failed {
            error: raw.status.unwrap_or_default(),
        }
    } else {
        StravaUploadStatus::Processing
    };
    Ok(StravaUpload { id, status })
}

pub struct StravaClient<T> {
    transport: T,
    access_token: String,
}

impl<T> StravaClient<T> {
    pub fn new(transport: T, access_token: impl Into<String>) -> Self {
        Self {
            transport,
            access_token: access_token.into(),
        }
    }

    fn authorize(&self, request: HttpRequest) -> HttpRequest {
        request.header("Authorization", bearer_authorization(&self.access_token))
    }
}

impl<T: HttpTransport> StravaClient<T> {
    /// POST the FIT currently on disk. Strava answers 201/202 with a processing object.
    pub fn submit_upload(&self, path: &Path) -> Result<StravaUpload, SyncError> {
        let bytes = std::fs::read(path).map_err(|error| SyncError::FitRead {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("activity.fit");
        let parts = [
            MultipartPart::text("data_type", "fit"),
            MultipartPart::file("file", filename, "application/octet-stream", bytes),
        ];
        let body = multipart_body(MULTIPART_BOUNDARY, &parts);
        let request = HttpRequest::post(UPLOAD_URL)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}"),
            )
            .body(body);
        let response = self.transport.send(self.authorize(request))?;
        check_status(&response)?;
        parse_upload(&response.body)
    }

    /// GET one upload. Poll until [StravaUploadStatus::Ready] or [StravaUploadStatus::Failed].
    pub fn poll_upload(&self, upload_id: u64) -> Result<StravaUpload, SyncError> {
        let url = format!("{UPLOAD_URL}/{upload_id}");
        let response = self.transport.send(self.authorize(HttpRequest::get(url)))?;
        check_status(&response)?;
        parse_upload(&response.body)
    }
}

impl<T> fmt::Debug for StravaClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StravaClient")
            .field("access_token", &"<redacted>")
            .finish()
    }
}
