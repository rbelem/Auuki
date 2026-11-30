package dev.rune

/**
 * The native recording bit the screen-awake rule follows.
 *
 * The Rust core owns the recording state and reports it through an observer; this object
 * only reads that atomic. It is a separate class so the activity can hold FLAG_KEEP_SCREEN_ON
 * without depending on the service class, which is created lazily by the platform.
 */
object AuukiWake {
    @Volatile
    private var loaded = false

    init {
        try {
            System.loadLibrary("auuki_android")
            loaded = true
        } catch (error: Throwable) {
            android.util.Log.w("AuukiWake", "native library not loaded: ${error.message}")
        }
    }

    /** True while a ride is started or paused. False before the core reports. */
    fun recordingActive(): Boolean =
        try {
            loaded && nativeRecordingActive()
        } catch (error: Throwable) {
            android.util.Log.w("AuukiWake", "recording state unavailable: ${error.message}")
            false
        }

    private external fun nativeRecordingActive(): Boolean
}
