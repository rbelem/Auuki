package dev.rune

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle

/**
 * Transparent, no-UI activity that asks for the runtime permissions the service needs:
 * notifications on API 33+ and Bluetooth scan/connect on API 31+. It then starts
 * [AuukiService] and finishes.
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
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!needsPermission(this)) {
            finish()
            return
        }
        val permissions = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            permissions.add(Manifest.permission.POST_NOTIFICATIONS)
        }
        // Samsung's BLE scanner withholds results without fine location.
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            permissions.add(Manifest.permission.ACCESS_FINE_LOCATION)
        }
        if (Build.VERSION.SDK_INT >= 31) {
            if (checkSelfPermission(Manifest.permission.BLUETOOTH_SCAN) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                permissions.add(Manifest.permission.BLUETOOTH_SCAN)
            }
            if (checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                permissions.add(Manifest.permission.BLUETOOTH_CONNECT)
            }
        }
        if (permissions.isEmpty()) {
            finish()
            return
        }
        requestPermissions(permissions.toTypedArray(), REQUEST_PERMISSIONS)
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQUEST_PERMISSIONS) {
            finish()
        }
    }

    companion object {
        private const val REQUEST_PERMISSIONS = 1

        /** True until every runtime permission the service needs has been granted. */
        fun needsPermission(context: Context): Boolean {
            if (context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                return true
            }
            if (Build.VERSION.SDK_INT >= 33 &&
                context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                return true
            }
            if (Build.VERSION.SDK_INT >= 31) {
                if (context.checkSelfPermission(Manifest.permission.BLUETOOTH_SCAN) !=
                    PackageManager.PERMISSION_GRANTED
                ) {
                    return true
                }
                if (context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) !=
                    PackageManager.PERMISSION_GRANTED
                ) {
                    return true
                }
            }
            return false
        }

        /** Best-effort permission request. The service is already running. */
        fun requestOnly(context: Context) {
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
            }
        }
    }
}
