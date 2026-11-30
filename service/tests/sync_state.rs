//! Pure sync transitions: per-service auth, upload status, rate-limit backoff, and the
//! structural upload-race fix (the event carries a path, never bytes).

use std::path::PathBuf;

use auuki_protocol::{SyncAuthState, SyncSnapshot, SyncUploadState};
use auuki_service::sync::{
    transition, AuthState, Effect, Event, Service, SyncError, SyncState, UploadState,
};

fn connected(service: Service) -> SyncState {
    let (state, effects) = transition(SyncState::new(), Event::ConnectRequested(service));
    assert!(matches!(effects.as_slice(), [Effect::Connect(_)]));
    let (state, effects) = transition(
        state,
        Event::ConnectSucceeded {
            service,
            account: "rider".to_owned(),
        },
    );
    assert!(effects.is_empty());
    assert!(matches!(state.slot(service).auth, AuthState::Connected));
    state
}

fn loading(service: Service) -> SyncState {
    let (state, effects) = transition(
        connected(service),
        Event::UploadRequested {
            service,
            fit_path: PathBuf::from("/rides/today.fit"),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::UploadFit { .. }]));
    state
}

#[test]
fn connect_moves_through_connecting_to_connected() {
    let initial = SyncState::new();
    assert!(matches!(
        initial.slot(Service::IntervalsIcu).auth,
        AuthState::Disconnected
    ));

    let (connecting, effects) = transition(initial, Event::ConnectRequested(Service::IntervalsIcu));
    assert_eq!(
        connecting.slot(Service::IntervalsIcu).auth,
        AuthState::Connecting
    );
    assert_eq!(effects, vec![Effect::Connect(Service::IntervalsIcu)]);

    let (ready, effects) = transition(
        connecting,
        Event::ConnectSucceeded {
            service: Service::IntervalsIcu,
            account: "i42".to_owned(),
        },
    );
    let slot = ready.slot(Service::IntervalsIcu);
    assert_eq!(slot.auth, AuthState::Connected);
    assert_eq!(slot.account.as_deref(), Some("i42"));
    assert!(effects.is_empty());
}

#[test]
fn a_failed_connection_is_retryable() {
    let (connecting, _) = transition(SyncState::new(), Event::ConnectRequested(Service::Strava));
    let (failed, effects) = transition(
        connecting,
        Event::ConnectFailed {
            service: Service::Strava,
            error: SyncError::Unauthorized,
        },
    );
    assert!(matches!(
        failed.slot(Service::Strava).auth,
        AuthState::Failed(SyncError::Unauthorized)
    ));
    assert!(effects.is_empty());

    let (retrying, effects) = transition(failed, Event::ConnectRequested(Service::Strava));
    assert_eq!(retrying.slot(Service::Strava).auth, AuthState::Connecting);
    assert_eq!(effects, vec![Effect::Connect(Service::Strava)]);
}

#[test]
fn an_upload_without_a_connection_is_ignored() {
    let (state, effects) = transition(
        SyncState::new(),
        Event::UploadRequested {
            service: Service::Strava,
            fit_path: PathBuf::from("/rides/today.fit"),
        },
    );
    assert_eq!(state, SyncState::new());
    assert!(effects.is_empty());
}

#[test]
fn upload_request_emits_the_path_and_never_carries_bytes() {
    let path = PathBuf::from("/rides/today.fit");
    let (state, effects) = transition(
        connected(Service::Strava),
        Event::UploadRequested {
            service: Service::Strava,
            fit_path: path.clone(),
        },
    );

    assert_eq!(state.slot(Service::Strava).upload, UploadState::Loading);
    assert_eq!(state.slot(Service::Strava).remote_id, None);
    assert_eq!(
        effects,
        vec![Effect::UploadFit {
            service: Service::Strava,
            fit_path: path,
        }]
    );
}

#[test]
fn upload_success_records_the_remote_id() {
    let (state, effects) = transition(
        loading(Service::IntervalsIcu),
        Event::UploadSucceeded {
            service: Service::IntervalsIcu,
            remote_id: "i123458".to_owned(),
        },
    );

    let slot = state.slot(Service::IntervalsIcu);
    assert_eq!(slot.upload, UploadState::Success);
    assert_eq!(slot.remote_id.as_deref(), Some("i123458"));
    assert!(effects.is_empty());
}

#[test]
fn upload_failure_keeps_the_account_connected_for_a_retry() {
    let (failed, _) = transition(
        loading(Service::Strava),
        Event::UploadFailed {
            service: Service::Strava,
            error: SyncError::Http {
                status: 500,
                message: "upstream".to_owned(),
            },
        },
    );

    let slot = failed.slot(Service::Strava);
    assert_eq!(slot.upload, UploadState::Fail);
    assert_eq!(slot.remote_id, None);
    assert_eq!(slot.auth, AuthState::Connected);

    let (retrying, effects) = transition(
        failed,
        Event::UploadRequested {
            service: Service::Strava,
            fit_path: PathBuf::from("/rides/retry.fit"),
        },
    );
    assert_eq!(retrying.slot(Service::Strava).upload, UploadState::Loading);
    assert_eq!(effects.len(), 1);
}

#[test]
fn a_rate_limit_backs_off_without_dropping_the_queue() {
    let (state, effects) = transition(
        loading(Service::IntervalsIcu),
        Event::UploadRateLimited {
            service: Service::IntervalsIcu,
            retry_after_s: Some(12),
        },
    );

    assert_eq!(
        state.slot(Service::IntervalsIcu).upload,
        UploadState::Loading
    );
    assert_eq!(
        effects,
        vec![Effect::BackOff {
            service: Service::IntervalsIcu,
            retry_after_s: 12,
        }]
    );
}

#[test]
fn a_rate_limit_without_a_header_uses_the_default_backoff() {
    let (state, effects) = transition(
        loading(Service::Strava),
        Event::UploadRateLimited {
            service: Service::Strava,
            retry_after_s: None,
        },
    );

    assert_eq!(state.slot(Service::Strava).upload, UploadState::Loading);
    assert_eq!(
        effects,
        vec![Effect::BackOff {
            service: Service::Strava,
            retry_after_s: auuki_service::sync::state::DEFAULT_BACKOFF_S,
        }]
    );
}

#[test]
fn disconnect_clears_the_slot_and_forgets_credentials() {
    let (success, _) = transition(
        loading(Service::Strava),
        Event::UploadSucceeded {
            service: Service::Strava,
            remote_id: "987654321".to_owned(),
        },
    );

    let (gone, effects) = transition(success, Event::DisconnectRequested(Service::Strava));
    assert_eq!(gone.slot(Service::Strava), &Default::default());
    assert_eq!(effects, vec![Effect::Disconnect(Service::Strava)]);
}

#[test]
fn a_connect_request_while_connected_is_ignored() {
    let uploading = loading(Service::Strava);
    let (same, effects) = transition(uploading.clone(), Event::ConnectRequested(Service::Strava));

    assert_eq!(same, uploading);
    assert!(effects.is_empty());
}

#[test]
fn the_wire_snapshot_keeps_states_and_hides_errors() {
    let state = loading(Service::IntervalsIcu);
    let snapshot = SyncSnapshot::from(&state);

    assert_eq!(snapshot.intervals_icu.auth, SyncAuthState::Connected);
    assert_eq!(snapshot.intervals_icu.upload, SyncUploadState::Loading);
    assert_eq!(snapshot.strava.auth, SyncAuthState::Disconnected);
    assert_eq!(snapshot.strava.upload, SyncUploadState::None);
    assert!(!format!("{snapshot:?}").contains("sekret"));
}

#[test]
fn no_event_breaks_an_invariant_from_any_reachable_state() {
    let failed = transition(
        transition(SyncState::new(), Event::ConnectRequested(Service::Strava)).0,
        Event::ConnectFailed {
            service: Service::Strava,
            error: SyncError::Unauthorized,
        },
    )
    .0;
    let succeeded = transition(
        loading(Service::Strava),
        Event::UploadSucceeded {
            service: Service::Strava,
            remote_id: "1".to_owned(),
        },
    )
    .0;
    let upload_failed = transition(
        loading(Service::Strava),
        Event::UploadFailed {
            service: Service::Strava,
            error: SyncError::Unauthorized,
        },
    )
    .0;

    let seeds = [
        SyncState::new(),
        connected(Service::Strava),
        connected(Service::IntervalsIcu),
        loading(Service::Strava),
        succeeded,
        upload_failed,
        failed,
    ];
    let services = [Service::Strava, Service::IntervalsIcu];
    let mut events = vec![];
    for service in services {
        events.extend([
            Event::ConnectRequested(service),
            Event::ConnectSucceeded {
                service,
                account: "rider".to_owned(),
            },
            Event::ConnectFailed {
                service,
                error: SyncError::Unauthorized,
            },
            Event::DisconnectRequested(service),
            Event::UploadRequested {
                service,
                fit_path: PathBuf::from("/rides/today.fit"),
            },
            Event::UploadSucceeded {
                service,
                remote_id: "9".to_owned(),
            },
            Event::UploadFailed {
                service,
                error: SyncError::Unauthorized,
            },
            Event::UploadRateLimited {
                service,
                retry_after_s: Some(5),
            },
        ]);
    }

    for seed in &seeds {
        assert!(auuki_service::sync::state::invariants_hold(seed));
        for event in &events {
            let (next, _) = transition(seed.clone(), event.clone());
            assert!(
                auuki_service::sync::state::invariants_hold(&next),
                "{event:?} from {seed:?} broke an invariant: {next:?}"
            );
        }
    }
}
