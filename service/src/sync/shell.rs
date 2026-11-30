//! Synchronous driver for the sync machine: it performs the effects and feeds the results
//! back as events.
//!
//! The machine is pure; this module is the one place that touches the network, the clock and
//! protected storage. It is deliberately transport-agnostic: production passes a TLS
//! transport, tests pass fixtures, and neither knows about the other.
//!
//! Three loops live here because they need I/O:
//!
//! * the OAuth handshake (browser open, code exchange, refresh),
//! * the asynchronous upload poll, up to [crate::sync::state::MAX_UPLOAD_POLLS] attempts, and
//! * the rate-limit backoff, which retries the same queued FIT path after the provider's
//!   delay.
//!
//! Errors are recorded in the machine as `Failed` / `Fail` states before a method returns,
//! so a failed request never leaves an upload `Loading` forever.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::sync::credentials::{CredentialError, CredentialStore, Credentials};
use crate::sync::http::HttpTransport;
use crate::sync::intervals::{ActivityQuery, IntervalsClient, IntervalsEvent, PlannedQuery};
use crate::sync::pkce::{self, PkcePair};
use crate::sync::state::{transition, Effect, Event, Service, SyncState};
use crate::sync::strava::{
    oauth_transition, OAuthEffect, OAuthEvent, OAuthState, StravaClient, StravaOAuth,
    StravaOAuthSettings, StravaUploadStatus, TokenBundle,
};
use crate::sync::SyncError;

/// How long the shell waits between upload polls.
pub const POLL_INTERVAL_S: u64 = 5;

/// Refuse an effect loop that did not settle. A correct machine terminates well below this.
const MAX_EFFECTS: u32 = 100;

/// The platform browser handoff. The shell builds the URL; opening it is the host's job.
pub trait Browser {
    fn open(&self, url: &str) -> Result<(), SyncError>;
}

/// Delay between retries. Tests use an instant sleeper; production waits.
pub trait Sleeper {
    fn sleep(&self, seconds: u64);
}

/// Owns the sync state and performs its effects.
pub struct SyncShell<T, C, B, S> {
    transport: T,
    credentials: C,
    browser: B,
    sleeper: S,
    state: SyncState,
    oauth: OAuthState,
    strava: Option<StravaOAuthSettings>,
}

impl<T, C, B, S> SyncShell<T, C, B, S> {
    pub fn new(
        transport: T,
        credentials: C,
        browser: B,
        sleeper: S,
        strava: Option<StravaOAuthSettings>,
    ) -> Self {
        Self {
            transport,
            credentials,
            browser,
            sleeper,
            state: SyncState::new(),
            oauth: OAuthState::Disconnected,
            strava,
        }
    }

    pub fn state(&self) -> &SyncState {
        &self.state
    }

    pub fn oauth_state(&self) -> &OAuthState {
        &self.oauth
    }
}

impl<T, C, B, S> SyncShell<T, C, B, S>
where
    T: HttpTransport,
    C: CredentialStore,
    B: Browser,
    S: Sleeper,
{
    /// Restore stored credentials, then leave the shell ready to upload. No network call and
    /// no token in the state: only the account label and a Connected slot.
    pub fn start(&mut self) -> Result<(), SyncError> {
        for service in [Service::Strava, Service::IntervalsIcu] {
            let Some(credentials) = self.credentials.load(service).map_err(credential_error)?
            else {
                continue;
            };
            let account = match &credentials {
                Credentials::Strava { tokens } => {
                    self.oauth = oauth_transition(self.oauth.clone(), OAuthEvent::Restored).0;
                    tokens
                        .account
                        .clone()
                        .unwrap_or_else(|| Service::Strava.label().to_owned())
                }
                Credentials::IntervalsIcu { athlete_id, .. } => athlete_id.clone(),
            };
            let effects = self.step(Event::Restored { service, account });
            self.run(effects)?;
        }
        Ok(())
    }

    /// Begin a connection. Strava starts the OAuth handshake; Intervals.icu validates the
    /// stored API key with one read.
    pub fn connect(&mut self, service: Service) -> Result<(), SyncError> {
        let effects = self.step(Event::ConnectRequested(service));
        self.run(effects)
    }

    /// Feed the authorization redirect back in. The machine refuses a mismatched state before
    /// any token request is built.
    pub fn strava_redirect(&mut self, code: &str, state: &str) -> Result<(), SyncError> {
        let effects = self.oauth_step(OAuthEvent::Redirected {
            code: code.to_owned(),
            state: state.to_owned(),
        });
        let sync_effects = self.run_oauth(effects)?;
        self.run(sync_effects)?;
        if let OAuthState::Failed(error) = self.oauth.clone() {
            let effects = self.step(Event::ConnectFailed {
                service: Service::Strava,
                error: error.clone(),
            });
            self.run(effects)?;
            return Err(error);
        }
        Ok(())
    }

    /// Record a failure the shell learned of before an effect could run, such as the rider
    /// cancelling the browser flow. A Strava authorization is reset so the next connect may
    /// start a fresh one instead of reusing the abandoned verifier.
    pub fn fail_connect(&mut self, service: Service, error: SyncError) -> Result<(), SyncError> {
        if service == Service::Strava {
            self.oauth = oauth_transition(self.oauth.clone(), OAuthEvent::Cancelled).0;
        }
        let effects = self.step(Event::ConnectFailed { service, error });
        self.run(effects)
    }

    /// Refresh the stored Strava bundle. On success the new bundle is persisted and the
    /// access token replaced; a failure is a value, not a panic.
    pub fn refresh_strava(&mut self) -> Result<(), SyncError> {
        if matches!(self.oauth, OAuthState::Disconnected) {
            self.start()?;
        }
        let effects = self.oauth_step(OAuthEvent::RefreshRequested);
        let sync_effects = self.run_oauth(effects)?;
        self.run(sync_effects)?;
        match self.oauth.clone() {
            OAuthState::Connected => Ok(()),
            OAuthState::Failed(error) => {
                let effects = self.step(Event::AuthFailed {
                    service: Service::Strava,
                    error: error.clone(),
                });
                self.run(effects)?;
                Err(error)
            }
            _ => Err(SyncError::InvalidState),
        }
    }

    /// Drop the service's credentials and connection.
    pub fn disconnect(&mut self, service: Service) -> Result<(), SyncError> {
        let effects = self.step(Event::DisconnectRequested(service));
        self.credentials.forget(service).map_err(credential_error)?;
        if service == Service::Strava {
            let oauth_effects = self.oauth_step(OAuthEvent::Disconnect);
            let _ = self.run_oauth(oauth_effects)?;
        }
        self.run(effects)
    }

    /// Queue one FIT upload and drive it to a terminal state.
    pub fn upload(&mut self, service: Service, fit_path: PathBuf) -> Result<(), SyncError> {
        let effects = self.step(Event::UploadRequested { service, fit_path });
        self.run(effects)
    }

    /// Fetch the Intervals.icu calendar around today. The caller owns the date window so a
    /// test can pin it.
    pub fn planned_workouts(&self, query: &PlannedQuery) -> Result<Vec<IntervalsEvent>, SyncError> {
        let (athlete_id, api_key) = self.load_intervals_key()?;
        IntervalsClient::new(&self.transport, athlete_id, api_key).planned_workouts(query)
    }

    fn step(&mut self, event: Event) -> Vec<Effect> {
        let (state, effects) = transition(self.state.clone(), event);
        self.state = state;
        effects
    }

    fn oauth_step(&mut self, event: OAuthEvent) -> Vec<OAuthEffect> {
        let (state, effects) = oauth_transition(self.oauth.clone(), event);
        self.oauth = state;
        effects
    }

    fn run(&mut self, effects: Vec<Effect>) -> Result<(), SyncError> {
        let mut queue: VecDeque<Effect> = effects.into();
        let mut count = 0;
        while let Some(effect) = queue.pop_front() {
            count += 1;
            if count > MAX_EFFECTS {
                return Err(SyncError::InvalidState);
            }
            let produced = self.execute(effect)?;
            queue.extend(produced);
        }
        Ok(())
    }

    fn execute(&mut self, effect: Effect) -> Result<Vec<Effect>, SyncError> {
        match effect {
            Effect::Connect(Service::Strava) => {
                if let Err(error) = self.begin_strava() {
                    let effects = self.step(Event::ConnectFailed {
                        service: Service::Strava,
                        error: error.clone(),
                    });
                    self.run(effects)?;
                    return Err(error);
                }
                Ok(Vec::new())
            }
            Effect::Connect(Service::IntervalsIcu) => {
                let effects = self.connect_intervals();
                Ok(effects)
            }
            Effect::Disconnect(_service) => Ok(Vec::new()),
            Effect::UploadFit { service, fit_path } => Ok(self.submit_upload(service, &fit_path)),
            Effect::PollUpload {
                service,
                upload_id,
                attempt,
            } => {
                self.sleeper.sleep(POLL_INTERVAL_S);
                Ok(self.poll_upload(service, upload_id, attempt))
            }
            Effect::BackOff {
                service,
                retry_after_s,
                fit_path,
            } => {
                self.sleeper.sleep(retry_after_s);
                // The queue entry is still Loading, so this is a retry, not a new request.
                Ok(self.step(Event::UploadRetry { service, fit_path }))
            }
        }
    }

    fn begin_strava(&mut self) -> Result<(), SyncError> {
        let settings = self.strava.clone().ok_or(SyncError::Configuration {
            message: "Strava client id and secret are required".to_owned(),
        })?;
        let pair = PkcePair::generate()?;
        let state = pkce::state()?;
        let effects = self.oauth_step(OAuthEvent::Begin {
            state,
            pkce: pair,
            config: settings.config,
        });
        let sync_effects = self.run_oauth(effects)?;
        self.run(sync_effects)?;
        Ok(())
    }

    fn connect_intervals(&mut self) -> Vec<Effect> {
        let (athlete_id, api_key) = match self.load_intervals_key() {
            Ok(pair) => pair,
            Err(error) => {
                return self.step(Event::ConnectFailed {
                    service: Service::IntervalsIcu,
                    error,
                });
            }
        };
        let client = IntervalsClient::new(&self.transport, athlete_id.clone(), api_key);
        match client.list_activities(&ActivityQuery::default()) {
            Ok(_) => self.step(Event::ConnectSucceeded {
                service: Service::IntervalsIcu,
                account: athlete_id,
            }),
            Err(error) => self.step(Event::ConnectFailed {
                service: Service::IntervalsIcu,
                error,
            }),
        }
    }

    fn submit_upload(&mut self, service: Service, fit_path: &std::path::Path) -> Vec<Effect> {
        match service {
            Service::Strava => {
                let token = match self.strava_access_token() {
                    Ok(token) => token,
                    Err(error) => return self.step(Event::UploadFailed { service, error }),
                };
                let client = StravaClient::new(&self.transport, token.access_token);
                match client.submit_upload(fit_path) {
                    Ok(upload) => match upload.status {
                        StravaUploadStatus::Processing => self.step(Event::UploadSubmitted {
                            service,
                            upload_id: upload.id,
                        }),
                        StravaUploadStatus::Ready { activity_id } => {
                            self.step(Event::UploadSucceeded {
                                service,
                                remote_id: activity_id.to_string(),
                            })
                        }
                        StravaUploadStatus::Failed { error } => self.step(Event::UploadFailed {
                            service,
                            error: SyncError::UploadProcessing { message: error },
                        }),
                    },
                    Err(error) => self.upload_error(service, error, fit_path),
                }
            }
            Service::IntervalsIcu => {
                let (athlete_id, api_key) = match self.load_intervals_key() {
                    Ok(pair) => pair,
                    Err(error) => return self.step(Event::UploadFailed { service, error }),
                };
                let client = IntervalsClient::new(&self.transport, athlete_id, api_key);
                match client.upload_fit(fit_path) {
                    Ok(activity) => self.step(Event::UploadSucceeded {
                        service,
                        remote_id: activity.id,
                    }),
                    Err(error) => self.upload_error(service, error, fit_path),
                }
            }
        }
    }

    fn poll_upload(&mut self, service: Service, upload_id: u64, attempt: u32) -> Vec<Effect> {
        if service != Service::Strava {
            return Vec::new();
        }
        let token = match self.strava_access_token() {
            Ok(token) => token,
            Err(error) => return self.step(Event::UploadFailed { service, error }),
        };
        let client = StravaClient::new(&self.transport, token.access_token);
        match client.poll_upload(upload_id) {
            Ok(upload) => match upload.status {
                StravaUploadStatus::Processing => self.step(Event::UploadProcessing {
                    service,
                    upload_id,
                    attempt,
                }),
                StravaUploadStatus::Ready { activity_id } => self.step(Event::UploadSucceeded {
                    service,
                    remote_id: activity_id.to_string(),
                }),
                StravaUploadStatus::Failed { error } => self.step(Event::UploadFailed {
                    service,
                    error: SyncError::UploadProcessing { message: error },
                }),
            },
            Err(error) => self.step(Event::UploadFailed { service, error }),
        }
    }

    /// A 429 keeps the queue entry and schedules a retry; every other failure is terminal for
    /// this attempt.
    fn upload_error(
        &mut self,
        service: Service,
        error: SyncError,
        fit_path: &std::path::Path,
    ) -> Vec<Effect> {
        match error {
            SyncError::RateLimited(limit) => {
                let retry_after_s = limit.retry_after_s.or_else(|| {
                    limit
                        .reset_epoch_s
                        .map(|reset| reset.saturating_sub(now_epoch_s()))
                        .filter(|seconds| *seconds > 0)
                });
                self.step(Event::UploadRateLimited {
                    service,
                    retry_after_s,
                    fit_path: fit_path.to_path_buf(),
                })
            }
            other => self.step(Event::UploadFailed {
                service,
                error: other,
            }),
        }
    }

    fn load_strava_tokens(&self) -> Result<TokenBundle, SyncError> {
        match self
            .credentials
            .load(Service::Strava)
            .map_err(credential_error)?
        {
            Some(Credentials::Strava { tokens }) => Ok(tokens),
            _ => Err(SyncError::Unauthorized),
        }
    }

    fn load_intervals_key(&self) -> Result<(String, String), SyncError> {
        match self
            .credentials
            .load(Service::IntervalsIcu)
            .map_err(credential_error)?
        {
            Some(Credentials::IntervalsIcu {
                athlete_id,
                api_key,
            }) => Ok((athlete_id, api_key)),
            _ => Err(SyncError::Unauthorized),
        }
    }

    /// Return a usable access token, refreshing an expired one first when a refresh token is
    /// stored. A bundle without a refresh token is returned as-is so the provider decides.
    fn strava_access_token(&mut self) -> Result<TokenBundle, SyncError> {
        let tokens = self.load_strava_tokens()?;
        if !needs_refresh(&tokens) {
            return Ok(tokens);
        }
        self.refresh_strava()?;
        self.load_strava_tokens()
    }

    fn run_oauth(&mut self, effects: Vec<OAuthEffect>) -> Result<Vec<Effect>, SyncError> {
        let mut queue: VecDeque<OAuthEffect> = effects.into();
        let mut sync_effects = Vec::new();
        let mut count = 0;
        while let Some(effect) = queue.pop_front() {
            count += 1;
            if count > MAX_EFFECTS {
                return Err(SyncError::InvalidState);
            }
            match effect {
                OAuthEffect::OpenAuthorization { url } => self.browser.open(&url)?,
                OAuthEffect::ExchangeCode { code, verifier } => {
                    let settings = self.strava.clone().ok_or(SyncError::Configuration {
                        message: "Strava client id and secret are required".to_owned(),
                    })?;
                    let client = StravaOAuth::new(&self.transport, settings);
                    match client.exchange_code(&code, &verifier) {
                        Ok(tokens) => {
                            queue.extend(self.oauth_step(OAuthEvent::Exchanged { tokens }))
                        }
                        Err(error) => {
                            queue.extend(self.oauth_step(OAuthEvent::ExchangeFailed {
                                error: error.clone(),
                            }));
                            sync_effects.extend(self.step(Event::ConnectFailed {
                                service: Service::Strava,
                                error: error.clone(),
                            }));
                            return Err(error);
                        }
                    }
                }
                OAuthEffect::RefreshTokens => {
                    let tokens = match self.load_strava_tokens() {
                        Ok(tokens) => tokens,
                        Err(error) => {
                            let _ = self.oauth_step(OAuthEvent::RefreshFailed {
                                error: error.clone(),
                            });
                            return Err(error);
                        }
                    };
                    let Some(refresh_token) = tokens.refresh_token.clone() else {
                        let error = SyncError::Unauthorized;
                        self.oauth_step(OAuthEvent::RefreshFailed {
                            error: error.clone(),
                        });
                        return Err(error);
                    };
                    let settings = self.strava.clone().ok_or(SyncError::Configuration {
                        message: "Strava client id and secret are required".to_owned(),
                    })?;
                    let client = StravaOAuth::new(&self.transport, settings);
                    match client.refresh(&refresh_token) {
                        Ok(tokens) => {
                            queue.extend(self.oauth_step(OAuthEvent::Refreshed { tokens }))
                        }
                        Err(error) => {
                            self.oauth_step(OAuthEvent::RefreshFailed {
                                error: error.clone(),
                            });
                            sync_effects.extend(self.step(Event::AuthFailed {
                                service: Service::Strava,
                                error: error.clone(),
                            }));
                            return Err(error);
                        }
                    }
                }
                OAuthEffect::PersistTokens(tokens) => {
                    self.credentials
                        .save(&Credentials::Strava {
                            tokens: tokens.clone(),
                        })
                        .map_err(credential_error)?;
                    let account = tokens
                        .account
                        .clone()
                        .unwrap_or_else(|| Service::Strava.label().to_owned());
                    sync_effects.extend(self.step(Event::ConnectSucceeded {
                        service: Service::Strava,
                        account,
                    }));
                }
                OAuthEffect::ForgetTokens => {
                    self.credentials
                        .forget(Service::Strava)
                        .map_err(credential_error)?;
                }
            }
        }
        Ok(sync_effects)
    }
}

fn needs_refresh(tokens: &TokenBundle) -> bool {
    tokens.refresh_token.is_some()
        && tokens
            .expires_at
            .is_some_and(|expires_at| expires_at <= now_epoch_s().saturating_add(60))
}

fn now_epoch_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn credential_error(error: CredentialError) -> SyncError {
    SyncError::Credential {
        message: error.to_string(),
    }
}
