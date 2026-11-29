//! The Android host has no view logic of its own, so the useful assertions are about the
//! manifest that names Rune's activity, this crate's shared library and the foreground
//! session service. Rune validates the first two at startup; Android validates the service
//! declaration at install time.

const MANIFEST: &str = include_str!("../AndroidManifest.xml");

#[test]
fn the_manifest_declares_the_rune_activity_as_launcher() {
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.RuneActivity""#),
        "manifest must declare Rune's activity"
    );
    assert!(
        MANIFEST.contains("android.intent.category.LAUNCHER"),
        "activity must be launchable"
    );
    assert!(
        MANIFEST.contains(r#"android:exported="true""#),
        "launcher activity must be exported"
    );
}

#[test]
fn the_manifest_library_name_matches_this_crate() {
    let expected = env!("CARGO_PKG_NAME").replace('-', "_");
    assert_eq!(expected, "auuki_android", "crate name drifted");
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.lib_name""#),
        "manifest must set Rune's lib_name metadata"
    );
    assert!(
        MANIFEST.contains(&format!(r#"android:value="{expected}""#)),
        "lib_name metadata must name the cdylib this crate builds ({expected})"
    );
}

#[test]
fn the_manifest_targets_a_supported_api_level() {
    assert!(
        MANIFEST.contains(r#"android:minSdkVersion="26""#),
        "Rune's Android host requires API 26 or newer"
    );
    assert!(
        MANIFEST.contains(r#"android:label="Auuki""#),
        "the launcher label must be Auuki"
    );
}

#[test]
fn the_manifest_declares_the_session_foreground_service() {
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.AuukiService""#),
        "the service that owns the session must be declared"
    );
    assert!(
        MANIFEST.contains(r#"android:foregroundServiceType="specialUse""#),
        "a ride session uses the special-use FGS type, which needs no dangerous runtime permission"
    );
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.AuukiApplication""#),
        "the application starts the service with the process"
    );
    assert!(
        MANIFEST.contains(r#"android:exported="false""#),
        "the session service must not be reachable from other apps"
    );
    assert!(
        MANIFEST.contains(r#"android:stopWithTask="false""#),
        "swiping the task away must not end a ride"
    );
}

#[test]
fn the_manifest_declares_the_permissions_the_service_needs() {
    for permission in [
        "android.permission.INTERNET",
        "android.permission.FOREGROUND_SERVICE",
        "android.permission.FOREGROUND_SERVICE_CONNECTED_DEVICE",
        "android.permission.POST_NOTIFICATIONS",
    ] {
        assert!(
            MANIFEST.contains(permission),
            "manifest must request {permission}"
        );
    }
}
