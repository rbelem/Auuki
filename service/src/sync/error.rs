//! Typed failures for cloud sync.
//!
//! A sync call returns one of these instead of panicking or logging a status string. The
//! variants carry enough for the UI to choose a retry (a rate limit keeps the queued upload)
//! and for the service to keep the account connected after a failed upload.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;

/// How long a 429 asks the caller to wait, when the service said so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateLimit {
    /// Seconds from a `Retry-After` header.
    pub retry_after_s: Option<u64>,
    /// Absolute epoch seconds from Strava's `X-RateLimit-Reset`.
    pub reset_epoch_s: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    /// The credentials are missing, expired, or rejected with 401.
    Unauthorized,
    /// The account is authenticated but not allowed to perform this call.
    Forbidden,
    NotFound,
    /// The service asked the caller to slow down. The queued upload stays queued.
    RateLimited(RateLimit),
    /// A non-success response that is not one of the cases above.
    Http {
        status: u16,
        message: String,
    },
    /// The request never produced a response.
    Transport {
        message: String,
    },
    /// The response arrived but its body was not the shape the provider documents.
    MalformedResponse {
        message: String,
    },
    /// The FIT file was unreadable at upload time. Never fall back to cached bytes.
    FitRead {
        path: PathBuf,
        message: String,
    },
    /// The OAuth redirect carried a state value that does not match the request.
    OAuthStateMismatch,
    /// Strava accepted the file but its processing job reported an error.
    UploadProcessing {
        message: String,
    },
    /// The upload poll loop exhausted its attempts before a terminal status.
    ProcessingTimeout,
    /// OS entropy was unavailable while generating a PKCE verifier or state.
    Entropy {
        message: String,
    },
    /// A required OAuth setting (client id, secret or redirect URI) is missing.
    Configuration {
        message: String,
    },
    /// Protected credential storage failed. The message names a path, never a secret.
    Credential {
        message: String,
    },
    /// The event is not legal in the current state.
    InvalidState,
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::Unauthorized => write!(f, "credentials rejected"),
            SyncError::Forbidden => write!(f, "account is not allowed to perform this call"),
            SyncError::NotFound => write!(f, "remote object not found"),
            SyncError::RateLimited(limit) => match limit.retry_after_s {
                Some(seconds) => write!(f, "rate limited; retry after {seconds}s"),
                None => write!(f, "rate limited"),
            },
            SyncError::Http { status, message } => write!(f, "http {status}: {message}"),
            SyncError::Transport { message } => write!(f, "transport: {message}"),
            SyncError::MalformedResponse { message } => write!(f, "malformed response: {message}"),
            SyncError::FitRead { path, message } => {
                write!(f, "read FIT {}: {message}", path.display())
            }
            SyncError::OAuthStateMismatch => write!(f, "oauth state did not match the request"),
            SyncError::UploadProcessing { message } => {
                write!(f, "upload processing failed: {message}")
            }
            SyncError::ProcessingTimeout => write!(f, "upload did not finish processing in time"),
            SyncError::Entropy { message } => write!(f, "OS entropy unavailable: {message}"),
            SyncError::Configuration { message } => write!(f, "sync configuration: {message}"),
            SyncError::Credential { message } => write!(f, "credential storage: {message}"),
            SyncError::InvalidState => write!(f, "transition is not legal in this state"),
        }
    }
}

impl Error for SyncError {}

impl From<crate::sync::http::TransportError> for SyncError {
    fn from(error: crate::sync::http::TransportError) -> Self {
        SyncError::Transport {
            message: error.to_string(),
        }
    }
}
