//! The screen-awake host rule.
//!
//! A device run proves the screen stays lit, but no test here can execute Kotlin. Following
//! the repo's host tests, these assertions read the host sources: the manifest needs no
//! wake-lock permission for FLAG_KEEP_SCREEN_ON, the application applies and clears the
//! flag on resume and pause, and the native side exports the bit Kotlin reads.

const SERVICE_RS: &str = include_str!("../src/service.rs");
const LIB_RS: &str = include_str!("../src/lib.rs");
const APPLICATION_KT: &str = include_str!("../kotlin/dev/rune/AuukiApplication.kt");
const WAKE_KT: &str = include_str!("../kotlin/dev/rune/AuukiWake.kt");
const MANIFEST: &str = include_str!("../AndroidManifest.xml");

#[test]
fn the_core_reports_the_recording_state_to_a_host_observer() {
    assert!(
        SERVICE_RS.contains("ObserveRecording"),
        "the service must install the host's recording observer"
    );
    assert!(
        SERVICE_RS.contains("SCREEN_AWAKE.store(active"),
        "the observer must record the state the Kotlin host polls"
    );
    assert!(
        SERVICE_RS.contains("pub fn recording_active()"),
        "the host needs a read-only accessor"
    );
}

#[test]
fn jni_exports_the_bit_the_kotlin_activity_reads() {
    assert!(
        LIB_RS.contains("Java_dev_rune_AuukiWake_nativeRecordingActive"),
        "the JNI symbol must match the Kotlin object and method"
    );
    assert!(
        LIB_RS.contains("crate::service::recording_active()"),
        "the JNI method must read the core's bit, never invent one"
    );
    assert!(
        WAKE_KT.contains("private external fun nativeRecordingActive(): Boolean"),
        "Kotlin must declare the mirrored native method"
    );
    assert!(
        WAKE_KT.contains("System.loadLibrary(\"auuki_android\")"),
        "reading the bit before the activity loads the view needs the library loaded here"
    );
}

#[test]
fn the_application_holds_and_releases_the_window_flag() {
    assert!(
        APPLICATION_KT.contains("FLAG_KEEP_SCREEN_ON"),
        "the screen-awake rule is the activity window flag"
    );
    assert!(
        APPLICATION_KT.contains("addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)"),
        "a recording ride must set the flag"
    );
    assert!(
        APPLICATION_KT.contains("clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)"),
        "a stopped or hidden activity must release it"
    );
    assert!(
        APPLICATION_KT.contains("ActivityLifecycleCallbacks"),
        "the flag must follow the activity's visibility"
    );
    assert!(
        APPLICATION_KT.contains("onActivityPaused"),
        "an activity leaving the foreground must clear the flag"
    );
    assert!(
        APPLICATION_KT.contains("AuukiWake.recordingActive()"),
        "the flag must follow the core's recording bit, not a local guess"
    );
}

#[test]
fn the_window_flag_needs_no_wake_lock_permission() {
    assert!(
        !MANIFEST.contains("android.permission.WAKE_LOCK"),
        "FLAG_KEEP_SCREEN_ON is the chosen mechanism; a wake lock would keep the CPU awake too"
    );
}
