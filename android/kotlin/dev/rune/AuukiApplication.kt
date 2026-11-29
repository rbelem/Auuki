package dev.rune

import android.app.Application

/**
 * Starts the session service with the process.
 *
 * The process is alive for the activity, so this is a foreground-context start in the normal
 * case. A ride therefore survives the activity being destroyed or the task being swiped away;
 * only the notification's Stop action (or the system) ends it.
 */
class AuukiApplication : Application() {

    override fun onCreate() {
        super.onCreate()
        AuukiService.start(this)
    }
}
