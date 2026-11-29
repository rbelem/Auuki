package dev.rune

import android.app.Application

/**
 * Starts the session service with the process.
 *
 * The process is alive for the activity, so this is a foreground-context start in the normal
 * case. A ride therefore survives the activity being destroyed or the task being swiped away;
 * only the notification's Stop action (or the system) ends it.
 *
 * API 33+ needs a runtime notification permission before the ongoing-ride notification is
 * visible, so the start goes through [AuukiPermissionActivity] instead of calling the service
 * directly. That activity is transparent and finishes as soon as the permission is answered.
 */
class AuukiApplication : Application() {

    override fun onCreate() {
        super.onCreate()
        // The session core must start even if the notification permission dialog
        // cannot be shown (locked device, background-start restriction). Request the
        // permission as a separate best-effort step; the service does not wait for it.
        AuukiService.start(this)
        if (AuukiPermissionActivity.needsPermission(this)) {
            AuukiPermissionActivity.requestOnly(this)
        }
    }
}
