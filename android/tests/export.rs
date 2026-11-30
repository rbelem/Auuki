//! Export wiring for the finished FIT.
//!
//! The rider saves through Android's Storage Access Framework (`ACTION_CREATE_DOCUMENT`) via
//! Rune's `Tx::pick_save_file`; the app declares no FileProvider and no share intent
//! (docs/adr/0003). Rune's precompiled host owns the intent, so the seams this crate can check
//! are the save request the UI builds and the manifest/host shape that keeps the activity
//! private.

const MANIFEST: &str = include_str!("../AndroidManifest.xml");
const SERVICE_KT: &str = include_str!("../kotlin/dev/rune/AuukiService.kt");
const EXPORT_RS: &str = include_str!("../../ui/src/export.rs");

#[test]
fn the_ui_asks_for_a_fit_save_with_a_filename_and_mime_type() {
    assert!(
        EXPORT_RS.contains(r#"pub const FILE_NAME: &str = "auuki-activity.fit""#),
        "the picker must suggest a FIT file name"
    );
    assert!(
        EXPORT_RS.contains(r#"pub const MIME_TYPE: &str = "application/vnd.garmin.fit""#),
        "the picker must declare the FIT MIME type"
    );
    assert!(
        EXPORT_RS.contains("pick_save_file"),
        "the host surface is SAF ACTION_CREATE_DOCUMENT, reached through pick_save_file"
    );
    assert!(
        !EXPORT_RS.contains("directory:"),
        "the private FIT directory must never be offered to the picker"
    );
}

#[test]
fn the_host_keeps_the_activity_private_and_ships_no_share_provider() {
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.RuneActivity""#),
        "SAF needs Rune's activity, which forwards the picker result"
    );
    assert!(
        !MANIFEST.contains("FileProvider"),
        "the chosen surface is SAF; a FileProvider would widen the private path"
    );
    assert!(
        !MANIFEST.contains("ACTION_SEND"),
        "the app ships no share intent"
    );
    assert!(
        SERVICE_KT.contains("AUUKI_FIT_PATH"),
        "the host must keep telling the service where the private activity lives"
    );
    assert!(
        SERVICE_KT.contains("filesDir"),
        "the activity stays under app-private storage until the rider saves it"
    );
}
