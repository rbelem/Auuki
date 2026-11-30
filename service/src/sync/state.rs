//! Pure per-service sync state machine.
//!
//! Two facts are encoded structurally rather than left to the shell:
//!
//! * A service has exactly one auth state and one upload outcome. There is no boolean pair
//!   that can disagree.
//! * Starting an upload emits [Effect::UploadFit] carrying a *path*. The machine never holds
//!   FIT bytes, so it cannot send a cached copy. The retry after commit dbe6bc8 lives where
//!   the bytes are read: the provider rereads the path when it builds the request.
//!
//! The transition is pure: no I/O, no clock, no logging. A failed guard leaves the state
//! untouched and emits no effect, matching the other reducers in the service.

use std::path::PathBuf;

use auuki_protocol::{ServiceSync, SyncAuthState, SyncService, SyncSnapshot, SyncUploadState};

use crate::sync::error::SyncError;

/// The two services this slice understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    Strava,
    IntervalsIcu,
}

impl Service {
    pub fn label(self) -> &'static str {
        match self {
            Service::Strava => "Strava",
            Service::IntervalsIcu => "Intervals.icu",
        }
    }
}

impl From<Service> for SyncService {
    fn from(service: Service) -> Self {
        match service {
            Service::Strava => SyncService::Strava,
            Service::IntervalsIcu => SyncService::IntervalsIcu,
        }
    }
}

impl From<SyncService> for Service {
    fn from(service: SyncService) -> Self {
        match service {
            SyncService::Strava => Service::Strava,
            SyncService::IntervalsIcu => Service::IntervalsIcu,
        }
    }
}

/// Connection state of one service. `Failed` keeps the error, and the next
/// `ConnectRequested` is allowed, so a failure never strands the rider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AuthState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Failed(SyncError),
}

/// Outcome of the most recent upload to one service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UploadState {
    #[default]
    None,
    Loading,
    Success,
    Fail,
}

/// Everything the UI knows about one service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceSlot {
    pub auth: AuthState,
    pub upload: UploadState,
    /// A non-secret label for the connected account.
    pub account: Option<String>,
    /// The remote id returned by the last successful upload.
    pub remote_id: Option<String>,
}

/// Both services. One value so a snapshot cannot show a half-updated pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    pub strava: ServiceSlot,
    pub intervals_icu: ServiceSlot,
}

impl SyncState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn slot(&self, service: Service) -> &ServiceSlot {
        match service {
            Service::Strava => &self.strava,
            Service::IntervalsIcu => &self.intervals_icu,
        }
    }

    fn slot_mut(&mut self, service: Service) -> &mut ServiceSlot {
        match service {
            Service::Strava => &mut self.strava,
            Service::IntervalsIcu => &mut self.intervals_icu,
        }
    }
}

/// Inputs to the sync reducer. The upload event carries a path, never bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    ConnectRequested(Service),
    /// Credentials were recovered from protected storage at startup. No network call is
    /// needed, and no token crosses this event: only the non-secret account label.
    Restored {
        service: Service,
        account: String,
    },
    ConnectSucceeded {
        service: Service,
        account: String,
    },
    ConnectFailed {
        service: Service,
        error: SyncError,
    },
    /// A live connection lost its credentials, such as a rejected refresh. Unlike a failed
    /// first connect this arrives from `Connected`, and any in-flight upload fails with it.
    AuthFailed {
        service: Service,
        error: SyncError,
    },
    DisconnectRequested(Service),
    UploadRequested {
        service: Service,
        fit_path: PathBuf,
    },
    UploadSucceeded {
        service: Service,
        remote_id: String,
    },
    UploadFailed {
        service: Service,
        error: SyncError,
    },
    /// The provider accepted the FIT and is processing it asynchronously. The id is what
    /// the shell polls.
    UploadSubmitted {
        service: Service,
        upload_id: u64,
    },
    /// The backoff delay elapsed. Retry the queued upload while it stays `Loading`; unlike
    /// `UploadRequested`, this exists because the slot is already Loading.
    UploadRetry {
        service: Service,
        fit_path: PathBuf,
    },
    /// A poll found the upload still processing. The machine decides whether to poll again
    /// or give up; the shell only reports the observation.
    UploadProcessing {
        service: Service,
        upload_id: u64,
        attempt: u32,
    },
    UploadRateLimited {
        service: Service,
        retry_after_s: Option<u64>,
        /// The queued upload. Backoff retries this path, so the entry survives the delay.
        fit_path: PathBuf,
    },
}

/// Work the shell performs after a transition. `UploadFit` means "open this path now and
/// send what is on disk", which is the upload-race fix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Run the provider's connect flow (API-key check, OAuth handshake).
    Connect(Service),
    /// Forget stored credentials for this service.
    Disconnect(Service),
    /// Reread the FIT at this path at request time and upload it.
    UploadFit { service: Service, fit_path: PathBuf },
    /// Poll this asynchronous upload. The shell reports the result as `UploadSucceeded`,
    /// `UploadFailed`, or `UploadProcessing` for the next attempt.
    PollUpload {
        service: Service,
        upload_id: u64,
        attempt: u32,
    },
    /// Retry the same queued upload after the delay. The upload stays `Loading`.
    BackOff {
        service: Service,
        retry_after_s: u64,
        fit_path: PathBuf,
    },
}

/// Default wait when a 429 came without `Retry-After`.
pub const DEFAULT_BACKOFF_S: u64 = 30;

/// How many times one upload is polled before it counts as failed. Strava processes a FIT in
/// seconds; ten polls cover a slow queue without polling forever.
pub const MAX_UPLOAD_POLLS: u32 = 10;

/// Pure reducer: `transition(state, event) -> (state, effects)`.
pub fn transition(state: SyncState, event: Event) -> (SyncState, Vec<Effect>) {
    debug_assert!(
        invariants_hold(&state),
        "sync transition entered with an illegal state: {state:?}"
    );

    let mut next = state.clone();
    let mut effects = Vec::new();

    match &event {
        Event::ConnectRequested(service) => {
            let service = *service;
            let slot = next.slot_mut(service);
            if !matches!(slot.auth, AuthState::Connected | AuthState::Connecting) {
                *slot = ServiceSlot {
                    auth: AuthState::Connecting,
                    upload: UploadState::None,
                    account: None,
                    remote_id: None,
                };
                effects.push(Effect::Connect(service));
            }
        }

        Event::Restored { service, account } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if matches!(slot.auth, AuthState::Disconnected) {
                slot.auth = AuthState::Connected;
                slot.account = Some(account.clone());
            }
        }

        Event::ConnectSucceeded { service, account } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if matches!(slot.auth, AuthState::Connecting) {
                slot.auth = AuthState::Connected;
                slot.account = Some(account.clone());
            }
        }

        Event::ConnectFailed { service, error } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if matches!(slot.auth, AuthState::Connecting) {
                slot.auth = AuthState::Failed(error.clone());
                slot.account = None;
            }
        }

        Event::AuthFailed { service, error } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if matches!(slot.auth, AuthState::Connected | AuthState::Connecting) {
                slot.auth = AuthState::Failed(error.clone());
                slot.account = None;
                if slot.upload == UploadState::Loading {
                    slot.upload = UploadState::Fail;
                    slot.remote_id = None;
                }
            }
        }

        Event::DisconnectRequested(service) => {
            let service = *service;
            let slot = next.slot_mut(service);
            let already_gone = matches!(slot.auth, AuthState::Disconnected)
                && slot.upload == UploadState::None
                && slot.account.is_none()
                && slot.remote_id.is_none();
            if !already_gone {
                *slot = ServiceSlot::default();
                effects.push(Effect::Disconnect(service));
            }
        }

        Event::UploadRequested { service, fit_path } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if matches!(slot.auth, AuthState::Connected) && slot.upload != UploadState::Loading {
                slot.upload = UploadState::Loading;
                slot.remote_id = None;
                effects.push(Effect::UploadFit {
                    service,
                    fit_path: fit_path.clone(),
                });
            }
        }

        Event::UploadSucceeded { service, remote_id } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if slot.upload == UploadState::Loading {
                slot.upload = UploadState::Success;
                slot.remote_id = Some(remote_id.clone());
            }
        }

        Event::UploadFailed { service, .. } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if slot.upload == UploadState::Loading {
                slot.upload = UploadState::Fail;
                slot.remote_id = None;
            }
        }

        Event::UploadRetry { service, fit_path } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if matches!(slot.auth, AuthState::Connected) && slot.upload == UploadState::Loading {
                effects.push(Effect::UploadFit {
                    service,
                    fit_path: fit_path.clone(),
                });
            }
        }

        Event::UploadSubmitted { service, upload_id } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if slot.upload == UploadState::Loading {
                effects.push(Effect::PollUpload {
                    service,
                    upload_id: *upload_id,
                    attempt: 1,
                });
            }
        }

        Event::UploadProcessing {
            service,
            upload_id,
            attempt,
        } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if slot.upload == UploadState::Loading {
                if *attempt >= MAX_UPLOAD_POLLS {
                    slot.upload = UploadState::Fail;
                    slot.remote_id = None;
                } else {
                    effects.push(Effect::PollUpload {
                        service,
                        upload_id: *upload_id,
                        attempt: attempt.saturating_add(1),
                    });
                }
            }
        }

        Event::UploadRateLimited {
            service,
            retry_after_s,
            fit_path,
        } => {
            let service = *service;
            let slot = next.slot_mut(service);
            if slot.upload == UploadState::Loading {
                // Stay Loading: the queue entry survives the backoff.
                effects.push(Effect::BackOff {
                    service,
                    retry_after_s: retry_after_s.unwrap_or(DEFAULT_BACKOFF_S),
                    fit_path: fit_path.clone(),
                });
            }
        }
    }

    if next != state {
        debug_assert!(
            invariants_hold(&next),
            "sync transition produced an illegal state: {next:?} from {state:?} via {event:?}"
        );
    }

    (next, effects)
}

/// Every invariant the reducer promises. Tests assert it after arbitrary events.
pub fn invariants_hold(state: &SyncState) -> bool {
    fn slot_holds(slot: &ServiceSlot) -> bool {
        let loading_requires_connection =
            slot.upload != UploadState::Loading || matches!(slot.auth, AuthState::Connected);
        let account_requires_connection =
            slot.account.is_none() || matches!(slot.auth, AuthState::Connected);
        let remote_id_requires_success =
            slot.remote_id.is_none() || slot.upload == UploadState::Success;
        let disconnected_is_not_loading =
            !(matches!(slot.auth, AuthState::Disconnected) && slot.upload == UploadState::Loading);
        loading_requires_connection
            && account_requires_connection
            && remote_id_requires_success
            && disconnected_is_not_loading
    }

    slot_holds(&state.strava) && slot_holds(&state.intervals_icu)
}

fn auth_wire(auth: &AuthState) -> SyncAuthState {
    match auth {
        AuthState::Disconnected => SyncAuthState::Disconnected,
        AuthState::Connecting => SyncAuthState::Connecting,
        AuthState::Connected => SyncAuthState::Connected,
        AuthState::Failed(_) => SyncAuthState::Failed,
    }
}

fn upload_wire(upload: UploadState) -> SyncUploadState {
    match upload {
        UploadState::None => SyncUploadState::None,
        UploadState::Loading => SyncUploadState::Loading,
        UploadState::Success => SyncUploadState::Success,
        UploadState::Fail => SyncUploadState::Fail,
    }
}

fn slot_wire(slot: &ServiceSlot) -> ServiceSync {
    ServiceSync {
        auth: auth_wire(&slot.auth),
        upload: upload_wire(slot.upload),
        account: slot.account.clone(),
        remote_id: slot.remote_id.clone(),
    }
}

impl From<&SyncState> for SyncSnapshot {
    fn from(state: &SyncState) -> Self {
        SyncSnapshot {
            strava: slot_wire(&state.strava),
            intervals_icu: slot_wire(&state.intervals_icu),
        }
    }
}
