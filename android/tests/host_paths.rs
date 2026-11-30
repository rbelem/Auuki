//! The Kotlin host and the Rust service agree on where a ride is written.
//!
//! The service reads its destinations from the environment, and `AuukiService.onCreate`
//! sets them before the library starts. Nothing on the host can execute Kotlin, so the
//! contract is asserted against the host source, the same way `manifest.rs` asserts the
//! manifest: a destination the host forgets is exactly the bug this file exists to catch.

const SERVICE_KT: &str = include_str!("../kotlin/dev/rune/AuukiService.kt");
const SERVICE_RS: &str = include_str!("../src/service.rs");

const FIT_PATH_ENV: &str = "AUUKI_FIT_PATH";

#[test]
fn the_host_supplies_the_activity_destination_the_service_reads() {
    assert!(
        SERVICE_RS.contains(&format!("\"{FIT_PATH_ENV}\"")),
        "the Rust service must read {FIT_PATH_ENV}"
    );
    assert!(
        SERVICE_KT.contains(&format!("\"{FIT_PATH_ENV}\"")),
        "AuukiService must export {FIT_PATH_ENV}, or a ride is never written on device"
    );
}

#[test]
fn the_activity_destination_is_in_private_storage() {
    assert!(
        SERVICE_KT.contains("Os.setenv(FIT_PATH_ENV, File(filesDir, FIT_FILE).absolutePath, true)"),
        "the activity must be written under filesDir, not shared storage"
    );
    assert!(
        SERVICE_KT.contains(r#"FIT_FILE = "auuki-activity.fit""#),
        "the host and the verification script must agree on the activity's name"
    );
}
