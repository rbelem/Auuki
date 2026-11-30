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
fn the_manifest_keeps_protected_credentials_out_of_backups() {
    assert!(
        MANIFEST.contains(r#"android:allowBackup="false""#),
        "cloud-sync tokens live in private files and must not reach a device backup"
    );
}

#[test]
fn the_manifest_declares_the_session_foreground_service() {
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.AuukiService""#),
        "the service that owns the session must be declared"
    );
    assert!(
        MANIFEST.contains(r#"android:foregroundServiceType="dataSync""#),
        "a ride session uses the data-sync FGS type, which needs no dangerous runtime permission"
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
fn the_manifest_declares_the_transparent_notification_permission_activity() {
    let activity = element(MANIFEST, "dev.rune.AuukiPermissionActivity")
        .expect("the notification permission activity must be declared");
    assert!(
        activity.contains(r#"android:exported="false""#),
        "the permission activity must not be reachable from other apps"
    );
    assert!(
        activity.contains("@android:style/Theme.Translucent.NoTitleBar"),
        "the permission activity must be invisible; it only hosts the system dialog"
    );
    assert!(
        activity.contains(r#"android:excludeFromRecents="true""#),
        "the permission activity must not appear as a recent task"
    );
}

/// The element that declares `name`, from its opening `<` to the next `/>`. Self-closing
/// elements are enough for the assertions here.
fn element<'a>(manifest: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!(r#"android:name="{name}""#);
    let at = manifest.find(&needle)?;
    let start = manifest[..at].rfind('<')?;
    let end = manifest[start..].find("/>")? + start;
    Some(&manifest[start..end])
}

#[test]
fn the_manifest_is_debuggable_so_verification_can_read_private_storage() {
    assert!(
        MANIFEST.contains(r#"android:debuggable="true""#),
        "scripts/verify-android-ui.sh reads the ride through run-as, which needs a debuggable build"
    );
}

#[test]
fn the_manifest_declares_the_permissions_the_service_needs() {
    for permission in [
        "android.permission.INTERNET",
        "android.permission.FOREGROUND_SERVICE",
        "android.permission.FOREGROUND_SERVICE_CONNECTED_DEVICE",
        "android.permission.POST_NOTIFICATIONS",
        "android.permission.BLUETOOTH_CONNECT",
        "android.permission.BLUETOOTH_SCAN",
        "android.permission.ACCESS_FINE_LOCATION",
    ] {
        assert!(
            MANIFEST.contains(permission),
            "manifest must request {permission}"
        );
    }
}
