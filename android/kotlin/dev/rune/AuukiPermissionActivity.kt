package dev.rune

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle

/**
 * Transparent, no-UI activity that asks for the notification permission the ongoing-ride
 * notification needs on API 33+, then starts [AuukiService] and finishes.
 *
 * RuneActivity is supplied precompiled and cannot be subclassed here, so the request lives in
 * its own activity. The manifest declares it non-exported and translucent; the launcher
 * activity is unchanged. [AuukiApplication] routes the process start through
 * [requestThenStart] instead of starting the service directly.
 *
 * Known risk: the platform only allows an activity start from the background on Android 10+.
 * The launcher start is a foreground start, which is the common case. A sticky-service restart
 * is performed by the system for the service itself, so the ride service still starts; if the
 * platform refuses this launch in any other case, [requestThenStart] falls back to starting
 * the service immediately.
 */
class AuukiPermissionActivity : Activity() {

    private var handled = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!needsPermission(this)) {
            startServiceAndFinish()
            return
        }
        requestPermissions(
            arrayOf(Manifest.permission.POST_NOTIFICATIONS),
            REQUEST_POST_NOTIFICATIONS,
        )
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQUEST_POST_NOTIFICATIONS) {
            startServiceAndFinish()
        }
    }

    override fun onDestroy() {
        // A destroyed request must not leave the ride service unstarted.
        startServiceAndFinish()
        super.onDestroy()
    }

    private fun startServiceAndFinish() {
        if (handled) return
        handled = true
        AuukiService.start(this)
        finish()
    }

    companion object {
        private const val REQUEST_POST_NOTIFICATIONS = 1

        /** True on API 33+ until the rider grants the notification permission. */
        fun needsPermission(context: Context): Boolean =
            Build.VERSION.SDK_INT >= 33 &&
                context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED

        /**
         * Ask for the notification permission when it is needed, otherwise start the service
         * now. A refused activity launch is not fatal: the session service is what matters.
         */
        fun requestThenStart(context: Context) {
            if (!needsPermission(context)) {
                AuukiService.start(context)
                return
            }
            try {
                context.startActivity(
                    Intent(context, AuukiPermissionActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            } catch (error: Exception) {
                android.util.Log.w(
                    "AuukiPermission",
                    "permission activity refused: ${error.message}",
                )
                AuukiService.start(context)
            }
        }
    }
}
