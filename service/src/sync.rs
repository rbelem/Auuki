//! Cloud sync: pure per-service state machines plus the provider HTTP seam.
//!
//! The slice keeps three layers apart:
//!
//! * [state] is pure. It turns connect, upload and rate-limit events into effects and never
//!   holds FIT bytes, so the upload race from commit dbe6bc8 is structurally absent.
//! * [http] is the only boundary. A provider builds a typed request; a test transport replays
//!   fixtures. Authorization headers and body bytes are redacted in `Debug`.
//! * [intervals] implements the full Intervals.icu download and upload path with API-key
//!   auth. [strava] owns the OAuth machine, PKCE exchange, token refresh and the asynchronous
//!   upload object.
//! * [credentials] is the only module that reads or writes a secret, and [shell] is the only
//!   module that performs the machine's effects. The upload poll and the rate-limit backoff
//!   both run in the shell and terminate in the machine.
//! * [tls] is the production transport, [platform] the browser and clock adapters,
//!   [callback] the Strava loopback redirect, and [runtime] the worker that owns the shell for
//!   the life of the service.

pub mod callback;
pub mod credentials;
pub mod error;
pub mod http;
pub mod intervals;
pub mod pkce;
pub mod platform;
pub mod runtime;
pub mod shell;
pub mod state;
pub mod strava;
pub mod tls;

pub use credentials::{
    CredentialError, CredentialStore, Credentials, FileCredentialStore, MemoryCredentialStore,
};
pub use error::{RateLimit, SyncError};
pub use platform::{SystemBrowser, ThreadSleeper};
pub use runtime::{Link, Request};
pub use shell::{Browser, Sleeper, SyncShell};
pub use state::{
    transition, AuthState, Effect, Event, Service, ServiceSlot, SyncState, UploadState,
};
pub use tls::TlsTransport;
