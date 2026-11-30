//! Protected credential storage: private permissions, crash-safe writes, fresh-process
//! recovery, and redacted debug output.

mod common;

use std::fs;

use auuki_service::sync::credentials::{
    CredentialError, CredentialStore, Credentials, FileCredentialStore, MemoryCredentialStore,
};
use auuki_service::sync::strava::TokenBundle;
use auuki_service::sync::Service;
use common::ScratchDir;

fn tokens() -> TokenBundle {
    TokenBundle {
        access_token: "access-secret".to_owned(),
        refresh_token: Some("refresh-secret".to_owned()),
        expires_at: Some(1_800_000_000),
        account: Some("Rider One".to_owned()),
    }
}

#[test]
fn a_saved_bundle_is_readable_by_a_new_store() {
    let scratch = ScratchDir::new("credentials");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::Strava { tokens: tokens() })
        .expect("save");

    let reopened = FileCredentialStore::new(&scratch.path);
    let loaded = reopened.load(Service::Strava).expect("load");
    assert_eq!(loaded, Some(Credentials::Strava { tokens: tokens() }));
    assert_eq!(reopened.load(Service::IntervalsIcu).expect("load"), None);
}

#[test]
fn the_file_is_0600_and_the_directory_is_0700() {
    let scratch = ScratchDir::new("credentials-mode");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::IntervalsIcu {
            athlete_id: "i42".to_owned(),
            api_key: "key-secret".to_owned(),
        })
        .expect("save");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = scratch.path.join("intervals-icu.credentials");
        let mode = fs::metadata(&file).expect("file").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = fs::metadata(&scratch.path)
            .expect("dir")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }
}

#[test]
fn a_world_readable_file_is_refused() {
    let scratch = ScratchDir::new("credentials-permissions");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::Strava { tokens: tokens() })
        .expect("save");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = scratch.path.join("strava.credentials");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("chmod");
        let error = store.load(Service::Strava).expect_err("insecure file");
        assert!(matches!(
            error,
            CredentialError::InsecurePermissions { mode: 0o644, .. }
        ));
    }
}

#[test]
fn a_malformed_file_is_an_error_not_a_panic() {
    let scratch = ScratchDir::new("credentials-malformed");
    let store = FileCredentialStore::new(&scratch.path);
    store
        .save(&Credentials::Strava { tokens: tokens() })
        .expect("save");
    let file = scratch.path.join("strava.credentials");
    fs::write(&file, b"not json").expect("overwrite");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod");
    }

    assert!(matches!(
        store.load(Service::Strava),
        Err(CredentialError::Malformed { .. })
    ));
}

#[test]
fn forget_removes_the_file_and_a_missing_file_is_not_an_error() {
    let scratch = ScratchDir::new("credentials-forget");
    let store = FileCredentialStore::new(scratch.path.join("private"));
    store
        .save(&Credentials::Strava { tokens: tokens() })
        .expect("save");

    store.forget(Service::Strava).expect("forget");
    assert_eq!(store.load(Service::Strava).expect("load"), None);
    store.forget(Service::Strava).expect("forget twice");
}

#[test]
fn debug_never_prints_a_secret() {
    let credentials = Credentials::Strava { tokens: tokens() };
    let debug = format!("{credentials:?}");
    assert!(!debug.contains("access-secret"));
    assert!(!debug.contains("refresh-secret"));
    assert!(debug.contains("<redacted>"));

    let intervals = Credentials::IntervalsIcu {
        athlete_id: "i42".to_owned(),
        api_key: "key-secret".to_owned(),
    };
    let debug = format!("{intervals:?}");
    assert!(!debug.contains("key-secret"));
    assert!(debug.contains("i42"));
}

#[test]
fn the_memory_store_round_trips_both_services() {
    let store = MemoryCredentialStore::new();
    store
        .save(&Credentials::IntervalsIcu {
            athlete_id: "i42".to_owned(),
            api_key: "key-secret".to_owned(),
        })
        .expect("save");
    store
        .save(&Credentials::Strava { tokens: tokens() })
        .expect("save");

    assert_eq!(
        store
            .load(Service::IntervalsIcu)
            .expect("load")
            .and_then(|c| c.intervals_key().map(|(a, k)| (a.to_owned(), k.to_owned()))),
        Some(("i42".to_owned(), "key-secret".to_owned()))
    );
    assert!(store.load(Service::Strava).expect("load").is_some());
}
