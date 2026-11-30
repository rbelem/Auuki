//! Wire types for cloud sync with Strava and Intervals.icu.
//!
//! The service owns the authoritative sync state; these are the values a UI mirrors. They
//! live in their own module so the sync slice can land without changing the session envelope.
//! The protocol crate stays additive: nothing here renames or removes an existing wire type.
//!
//! Wire names are snake_case. A service is either connected or not, and its last upload has
//! exactly one of four outcomes, so the UI never has to interpret a status string.

use serde::{Deserialize, Serialize};

/// A remote service rides can be downloaded from and uploaded to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncService {
    Strava,
    IntervalsIcu,
}

/// The user-facing connection state of one service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncAuthState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

/// The outcome of the most recent upload to one service. It is deliberately separate from
/// the connection state: an upload can fail while the account stays connected for a retry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncUploadState {
    #[default]
    None,
    Loading,
    Success,
    Fail,
}

impl SyncUploadState {
    /// True while a request is in flight. A rate-limited upload keeps this set, so the queue
    /// entry is never dropped by the UI.
    pub fn is_loading(self) -> bool {
        self == Self::Loading
    }
}

/// The sync state of one service, as the UI draws it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceSync {
    pub auth: SyncAuthState,
    pub upload: SyncUploadState,
    /// A label the rider recognizes (a Strava athlete name, an Intervals.icu athlete id).
    /// Never a token.
    #[serde(default)]
    pub account: Option<String>,
    /// The remote activity id from the last successful upload.
    #[serde(default)]
    pub remote_id: Option<String>,
}

/// Both services at once. The service sends this as one snapshot so a view cannot show a
/// half-updated pair.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSnapshot {
    pub strava: ServiceSync,
    pub intervals_icu: ServiceSync,
}

/// Client to service for the cloud-sync slice.
///
/// The service owns the sync shell, so these only ask it to act. A redirect carries the
/// authorization code the platform browser handed back; the service checks it against the
/// state it generated before exchanging it for tokens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncCommand {
    /// Start the provider's connect flow. Strava opens the browser; Intervals.icu checks the
    /// stored API key.
    Connect { service: SyncService },
    /// Drop the stored credentials and the connection for this service.
    Disconnect { service: SyncService },
    /// Complete a Strava authorization with the redirect the browser returned. Ignored for
    /// any other service.
    StravaRedirect { code: String, state: String },
    /// Fetch the Intervals.icu calendar around today again. Ignored when the service is
    /// not connected to Intervals.icu.
    RefreshPlanned,
}

impl SyncSnapshot {
    pub fn service(&self, service: SyncService) -> &ServiceSync {
        match service {
            SyncService::Strava => &self.strava,
            SyncService::IntervalsIcu => &self.intervals_icu,
        }
    }
}

/// One completed activity downloaded from a service. The metrics are what the source
/// reported; a missing sensor value stays None rather than becoming zero.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadedActivity {
    pub service: SyncService,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub distance_m: Option<f64>,
    #[serde(default)]
    pub moving_time_s: Option<u64>,
    #[serde(default)]
    pub average_heart_rate_bpm: Option<u32>,
    #[serde(default)]
    pub max_heart_rate_bpm: Option<u32>,
}
