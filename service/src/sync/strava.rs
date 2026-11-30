//! Strava OAuth, token refresh and the asynchronous upload object.
//!
//! The machine owns the parts that must not be retried on a guess:
//!
//! * **PKCE and state.** [crate::sync::pkce] produces the verifier/challenge pair and the CSRF
//!   state; the machine accepts them and refuses a redirect whose state does not match.
//! * **Token exchange and refresh.** [StravaOAuth] turns an authorization code plus verifier
//!   into a [TokenBundle], and turns a refresh token into a fresh bundle. The shell persists
//!   the bundle through [crate::sync::credentials].
//! * **Asynchronous upload.** Strava answers a submit with a processing object. The caller
//!   polls until [StravaUploadStatus::Ready] or [StravaUploadStatus::Failed]; the sync machine
//!   owns that loop (see crate::sync::state), this module only speaks to the endpoint.
//!
//! Scopes are `activity:write` and `activity:read_all`. The PWA only requested
//! `activity:write`, which is why it could never download a completed ride.

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::sync::error::SyncError;
use crate::sync::http::{
    bearer_authorization, check_status, encode_component, multipart_body, parse_json, HttpRequest,
    HttpTransport, MultipartPart,
};

pub use crate::sync::pkce::PkcePair;

pub const AUTHORIZE_URL: &str = "https://www.strava.com/oauth/authorize";
pub const TOKEN_URL: &str = "https://www.strava.com/oauth/token";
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

/// The tokens an exchange or refresh returns. Debug never prints them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenBundle {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// A non-secret label for the connected athlete, when the response carried one.
    #[serde(default)]
    pub account: Option<String>,
}

impl fmt::Debug for TokenBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenBundle")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("account", &self.account)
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
    Refreshing,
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
    /// A stored bundle was found on startup, before any token is used.
    Restored,
    /// The access token is missing or expired; the shell reloads the refresh token.
    RefreshRequested,
    Refreshed {
        tokens: TokenBundle,
    },
    RefreshFailed {
        error: SyncError,
    },
    /// The rider cancelled, or the provider returned an OAuth error instead of a code.
    /// No token request is built, and the next connect may start a fresh authorization.
    Cancelled,
    Disconnect,
}

/// Work the shell performs. Secrets in an effect are redacted by its `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub enum OAuthEffect {
    /// Open this URL in the platform browser.
    OpenAuthorization { url: String },
    /// POST the code and verifier to Strava's token endpoint.
    ExchangeCode { code: String, verifier: String },
    /// POST the stored refresh token to Strava's token endpoint. The token is loaded from
    /// protected storage, not carried in this effect.
    RefreshTokens,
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
            OAuthEffect::RefreshTokens => f.write_str("RefreshTokens"),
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

        // A bundle was loaded from protected storage. Nothing to send; the shell can now
        // refresh it or use its access token.
        OAuthEvent::Restored => match state {
            OAuthState::Disconnected => OAuthState::Connected,
            _ => state,
        },

        OAuthEvent::RefreshRequested => match state {
            OAuthState::Connected => {
                effects.push(OAuthEffect::RefreshTokens);
                OAuthState::Refreshing
            }
            _ => state,
        },

        OAuthEvent::Refreshed { tokens } => match state {
            OAuthState::Refreshing => {
                effects.push(OAuthEffect::PersistTokens(tokens));
                OAuthState::Connected
            }
            _ => state,
        },

        OAuthEvent::RefreshFailed { error } => match state {
            OAuthState::Refreshing => OAuthState::Failed(error),
            _ => state,
        },

        OAuthEvent::Cancelled => match state {
            OAuthState::Authorizing { .. } | OAuthState::Exchanging { .. } => {
                OAuthState::Disconnected
            }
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

/// The parts of a Strava app registration the token endpoint needs. The client secret is
/// redacted in Debug: it is a credential even when the mobile app ships it.
#[derive(Clone, PartialEq, Eq)]
pub struct StravaOAuthSettings {
    pub config: OAuthConfig,
    pub client_secret: String,
}

impl StravaOAuthSettings {
    pub fn new(config: OAuthConfig, client_secret: impl Into<String>) -> Self {
        Self {
            config,
            client_secret: client_secret.into(),
        }
    }
}

impl fmt::Debug for StravaOAuthSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StravaOAuthSettings")
            .field("config", &self.config)
            .field("client_secret", &"<redacted>")
            .finish()
    }
}

/// Calls Strava's token endpoint. One instance per exchange or refresh; the access token it
/// returns goes straight to protected storage through the shell.
pub struct StravaOAuth<T> {
    transport: T,
    settings: StravaOAuthSettings,
}

impl<T> StravaOAuth<T> {
    pub fn new(transport: T, settings: StravaOAuthSettings) -> Self {
        Self {
            transport,
            settings,
        }
    }
}

impl<T: HttpTransport> StravaOAuth<T> {
    /// Exchange an authorization code plus the PKCE verifier for a token bundle.
    pub fn exchange_code(&self, code: &str, verifier: &str) -> Result<TokenBundle, SyncError> {
        let pairs = [
            ("client_id", self.settings.config.client_id.as_str()),
            ("client_secret", self.settings.client_secret.as_str()),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier),
        ];
        self.post_form(&pairs)
    }

    /// Exchange a stored refresh token for a fresh bundle.
    pub fn refresh(&self, refresh_token: &str) -> Result<TokenBundle, SyncError> {
        let pairs = [
            ("client_id", self.settings.config.client_id.as_str()),
            ("client_secret", self.settings.client_secret.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        self.post_form(&pairs)
    }

    fn post_form(&self, pairs: &[(&str, &str)]) -> Result<TokenBundle, SyncError> {
        let body = form_body(pairs);
        let request = HttpRequest::post(TOKEN_URL)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body);
        let response = self.transport.send(request)?;
        check_status(&response)?;
        parse_tokens(&response.body)
    }
}

impl<T> fmt::Debug for StravaOAuth<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StravaOAuth")
            .field("settings", &self.settings)
            .finish()
    }
}

#[derive(Deserialize)]
struct RawTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_at: Option<u64>,
    #[serde(default)]
    athlete: Option<RawAthlete>,
}

#[derive(Deserialize)]
struct RawAthlete {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    firstname: Option<String>,
    #[serde(default)]
    lastname: Option<String>,
}

/// Parse the token endpoint's response into the bundle the store persists.
pub fn parse_tokens(bytes: &[u8]) -> Result<TokenBundle, SyncError> {
    let raw: RawTokenResponse = parse_json(bytes)?;
    let account = raw.athlete.and_then(|athlete| {
        let name = [athlete.firstname, athlete.lastname]
            .into_iter()
            .flatten()
            .map(|part| part.trim().to_owned())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !name.is_empty() {
            Some(name)
        } else {
            athlete.id.map(|id| id.to_string())
        }
    });
    Ok(TokenBundle {
        access_token: raw.access_token,
        refresh_token: raw.refresh_token,
        expires_at: raw.expires_at,
        account,
    })
}

fn form_body(pairs: &[(&str, &str)]) -> Vec<u8> {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", encode_component(name), encode_component(value)))
        .collect::<Vec<_>>()
        .join("&")
        .into_bytes()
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
