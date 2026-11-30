package dev.rune

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.WindowManager

/**
 * Starts the session service with the process.
 *
 * The process is alive for the activity, so this is a foreground-context start in the normal
 * case. A ride therefore survives the activity being destroyed or the task being swiped away;
 * only the notification's Stop action (or the system) ends it.
 *
 * This class also owns the screen-awake rule. The Rust core reports whether a ride is open
 * through an observer; while it is, the visible activity holds FLAG_KEEP_SCREEN_ON. The flag
 * is cleared when the ride stops and when the activity leaves the foreground, and re-applied
 * on resume so a ride that resumes while the screen was off stays awake.
 *
 * API 33+ needs a runtime notification permission before the ongoing-ride notification is
 * visible, so the start goes through [AuukiPermissionActivity] instead of calling the service
 * directly. That activity is transparent and finishes as soon as the permission is answered.
 */
class AuukiApplication :
    Application(),
    Application.ActivityLifecycleCallbacks {
    private var currentActivity: Activity? = null
    private val handler = Handler(Looper.getMainLooper())
    private val poll: Runnable =
        object : Runnable {
            override fun run() {
                currentActivity?.let { applyWake(it) }
                handler.postDelayed(this, WAKE_POLL_MS)
            }
        }

    override fun onCreate() {
        super.onCreate()
        registerActivityLifecycleCallbacks(this)
        // The session core must start even if the notification permission dialog
        // cannot be shown (locked device, background-start restriction). Request the
        // permission as a separate best-effort step; the service does not wait for it.
        AuukiService.start(this)
        if (AuukiPermissionActivity.needsPermission(this)) {
            AuukiPermissionActivity.requestOnly(this)
        }
    }

    override fun onActivityResumed(activity: Activity) {
        currentActivity = activity
        applyWake(activity)
        handler.removeCallbacks(poll)
        handler.postDelayed(poll, WAKE_POLL_MS)
    }

    override fun onActivityPaused(activity: Activity) {
        if (currentActivity === activity) {
            setKeepScreenOn(activity, false)
            currentActivity = null
        }
        handler.removeCallbacks(poll)
    }

    private fun applyWake(activity: Activity) {
        setKeepScreenOn(activity, AuukiWake.recordingActive())
    }

    private fun setKeepScreenOn(
        activity: Activity,
        on: Boolean,
    ) {
        if (on) {
            activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    override fun onActivityCreated(
        activity: Activity,
        savedInstanceState: Bundle?,
    ) = Unit

    override fun onActivityStarted(activity: Activity) = Unit

    override fun onActivityStopped(activity: Activity) = Unit

    override fun onActivitySaveInstanceState(
        activity: Activity,
        outState: Bundle,
    ) = Unit

    override fun onActivityDestroyed(activity: Activity) = Unit

    companion object {
        private const val WAKE_POLL_MS = 1000L
    }
}
