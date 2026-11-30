package dev.rune

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Build
import android.os.IBinder
import android.system.Os
import java.io.File

/**
 * Foreground service that owns the Auuki session.
 *
 * The Rust cdylib does the work; this class only gives it a process Android will not reclaim
 * while the rider is mid-ride. [nativeStart] runs the session core on its own threads (the
 * clock, the loopback listener, the state machine); [nativeStop] shuts them down. The view
 * attaches over loopback, so it can be destroyed and recreated without ending the ride.
 */
class AuukiService : Service() {
    private external fun nativeStart(): Boolean

    private external fun nativeStop()

    override fun onCreate() {
        super.onCreate()
        // The UI and the service share this process; both read the loopback token path from
        // the environment. filesDir is private to this app's UID, so another app cannot read
        // the token even though the port is on loopback. The same directory holds the session
        // snapshot the Rust core restores after a process death, and the activity the core
        // writes when a ride stops.
        try {
            Os.setenv(TOKEN_PATH_ENV, File(filesDir, TOKEN_FILE).absolutePath, true)
            Os.setenv(STATE_PATH_ENV, File(filesDir, STATE_FILE).absolutePath, true)
            Os.setenv(FIT_PATH_ENV, File(filesDir, FIT_FILE).absolutePath, true)
            Os.setenv(CREDENTIALS_DIR_ENV, File(filesDir, CREDENTIALS_DIR).absolutePath, true)
            Os.setenv(WORKOUTS_DIR_ENV, File(filesDir, WORKOUTS_DIR).absolutePath, true)
        } catch (error: Exception) {
            android.util.Log.w("AuukiService", "token path not set: ${error.message}")
        }
        System.loadLibrary(LIBRARY)
        createChannel()
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(
                NOTIFICATION_ID,
                notification(),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification())
        }
        if (!nativeStart()) {
            stopSelf()
        }
    }

    override fun onStartCommand(
        intent: Intent?,
        flags: Int,
        startId: Int,
    ): Int {
        if (intent?.action == ACTION_STOP) {
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onDestroy() {
        nativeStop()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun createChannel() {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_ID, "Ride session", NotificationManager.IMPORTANCE_LOW),
        )
    }

    private fun notification(): Notification {
        val open =
            PendingIntent.getActivity(
                this,
                0,
                Intent(this, RuneActivity::class.java),
                PendingIntent.FLAG_IMMUTABLE,
            )
        val stop =
            PendingIntent.getService(
                this,
                1,
                Intent(this, AuukiService::class.java).setAction(ACTION_STOP),
                PendingIntent.FLAG_IMMUTABLE,
            )
        return Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("Auuki")
            .setContentText("Ride session running")
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setOngoing(true)
            .setContentIntent(open)
            .addAction(stopAction(stop))
            .build()
    }

    private fun stopAction(intent: PendingIntent): Notification.Action {
        val icon = Icon.createWithResource(this, android.R.drawable.ic_menu_close_clear_cancel)
        return Notification.Action.Builder(icon, "Stop", intent).build()
    }

    companion object {
        private const val LIBRARY = "auuki_android"
        private const val TOKEN_PATH_ENV = "AUUKI_TOKEN_PATH"
        private const val TOKEN_FILE = "auuki-rpc.token"
        private const val STATE_PATH_ENV = "AUUKI_STATE_PATH"
        private const val STATE_FILE = "auuki-session.json"
        private const val FIT_PATH_ENV = "AUUKI_FIT_PATH"
        private const val FIT_FILE = "auuki-activity.fit"
        private const val CREDENTIALS_DIR_ENV = "AUUKI_CREDENTIALS_DIR"
        private const val CREDENTIALS_DIR = "credentials"
        private const val WORKOUTS_DIR_ENV = "AUUKI_WORKOUTS_DIR"
        private const val WORKOUTS_DIR = "workouts"
        private const val CHANNEL_ID = "auuki-session"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_STOP = "dev.rune.auuki.action.STOP"

        /**
         * Start the service, or leave the running one alone. Starting a foreground service
         * from the background is refused on Android 12+; the system restarts a sticky service
         * by itself, so a refusal is only logged by the caller's process, never fatal.
         */
        fun start(context: Context) {
            val intent = Intent(context, AuukiService::class.java)
            try {
                context.startForegroundService(intent)
            } catch (error: IllegalStateException) {
                android.util.Log.w("AuukiService", "foreground start refused: ${error.message}")
            }
        }

        /** Stop the service and its Rust core. */
        fun stop(context: Context) {
            context.stopService(Intent(context, AuukiService::class.java))
        }
    }
}
