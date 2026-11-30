//! Cloud sync: pure per-service state machines plus the provider HTTP seam.
//!
//! The slice keeps three layers apart:
//!
//! * [state] is pure. It turns connect, upload and rate-limit events into effects and never
//!   holds FIT bytes, so the upload race from commit dbe6bc8 is structurally absent.
//! * [http] is the only boundary. A provider builds a typed request; a test transport replays
//!   fixtures. Authorization headers and body bytes are redacted in `Debug`.
//! * [intervals] implements the full Intervals.icu download and upload path with API-key
//!   auth. [strava] is the OAuth and upload-object scaffold; PKCE generation, token exchange
//!   and the async poll loop are documented follow-up work in that module.

pub mod error;
pub mod http;
pub mod intervals;
pub mod state;
pub mod strava;

pub use error::{RateLimit, SyncError};
pub use state::{
    transition, AuthState, Effect, Event, Service, ServiceSlot, SyncState, UploadState,
};
