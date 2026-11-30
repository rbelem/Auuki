//! ZWO import wiring on Android.
//!
//! The rider picks a document through the Storage Access Framework, which Rune
//! exposes as `Tx::pick_file` over `FileHandle`. The app declares no broad storage
//! permission: the picker's per-URI grant is the whole authority. Nothing on the
//! host can execute, so the contract is asserted against the sources, the same way
//! the export wiring is asserted.

const MANIFEST: &str = include_str!("../AndroidManifest.xml");
const WORKOUTS_RS: &str = include_str!("../../ui/src/workouts.rs");
const SERVICE_KT: &str = include_str!("../kotlin/dev/rune/AuukiService.kt");

#[test]
fn the_ui_imports_through_the_host_file_picker() {
    assert!(
        WORKOUTS_RS.contains("pick_file"),
        "the import surface is the platform-neutral picker, not a path dialog"
    );
    assert!(
        WORKOUTS_RS.contains(r#"filter("ZWO workout", &["zwo"])"#),
        "the picker must offer only ZWO documents"
    );
    assert!(
        WORKOUTS_RS.contains("import_answer"),
        "the picker's answer is applied in one place, so cancel is testable"
    );
}

#[test]
fn the_app_requests_no_broad_storage_permission() {
    for permission in [
        "READ_EXTERNAL_STORAGE",
        "WRITE_EXTERNAL_STORAGE",
        "MANAGE_EXTERNAL_STORAGE",
    ] {
        assert!(
            !MANIFEST.contains(permission),
            "import must use the picker's per-URI grant, not {permission}"
        );
    }
    assert!(
        MANIFEST.contains(r#"android:name="dev.rune.RuneActivity""#),
        "SAF needs Rune's activity, which forwards the picker result"
    );
}

#[test]
fn the_host_keeps_the_workout_library_in_private_storage() {
    assert!(
        SERVICE_KT.contains(r#"WORKOUTS_DIR_ENV = "AUUKI_WORKOUTS_DIR""#),
        "the host must tell the service where the library lives"
    );
    assert!(
        SERVICE_KT.contains("File(filesDir, WORKOUTS_DIR)"),
        "the library stays under filesDir; the picker copies one file into it"
    );
}
