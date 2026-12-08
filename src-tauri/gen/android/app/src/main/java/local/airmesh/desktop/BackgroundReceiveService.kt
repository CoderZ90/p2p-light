package local.airmesh.desktop

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

class BackgroundReceiveService : Service() {
    private var multicastLock: WifiManager.MulticastLock? = null
    private var postedOffer: String? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP || !requested || !canNotify(this)) {
            stopListening()
            return START_NOT_STICKY
        }
        if (running == this) return START_NOT_STICKY

        val stop = PendingIntent.getService(this, LISTENING_ID,
            Intent(this, BackgroundReceiveService::class.java).setAction(STOP),
            PendingIntent.FLAG_IMMUTABLE)
        val notification = NotificationCompat.Builder(this, LISTENING_CHANNEL)
            .setSmallIcon(R.drawable.ic_receive_notification)
            .setContentTitle(getString(R.string.background_listening_title))
            .setContentText(getString(R.string.background_listening_detail))
            .setContentIntent(openAirpeer())
            .setOngoing(true)
            .setSilent(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(0, getString(R.string.background_listening_stop), stop)
            .build()
        try {
            ServiceCompat.startForeground(this, LISTENING_ID, notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        } catch (error: RuntimeException) {
            Log.w("Airpeer", "Could not start background receiving", error)
            stopListening()
            return START_NOT_STICKY
        }

        running = this
        try {
            multicastLock = applicationContext.getSystemService(WifiManager::class.java)
                ?.createMulticastLock("Airpeer background receiving")?.apply { acquire() }
        } catch (error: RuntimeException) {
            Log.w("Airpeer", "Could not enable background Wi-Fi multicast", error)
        }
        updateNotification()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        if (running == this) {
            running = null
            requested = false
        }
        multicastLock?.let { if (it.isHeld) it.release() }
        getSystemService(NotificationManager::class.java).cancel(INCOMING_ID)
        super.onDestroy()
    }

    private fun stopListening() {
        requested = false
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun openAirpeer(): PendingIntent = PendingIntent.getActivity(this, INCOMING_ID,
        Intent(this, MainActivity::class.java).setAction(REVIEW)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP),
        PendingIntent.FLAG_IMMUTABLE)

    private fun updateNotification() {
        val offer = pendingOffer.takeUnless { appVisible || !requested }
        if (offer == postedOffer) return
        val manager = getSystemService(NotificationManager::class.java)
        postedOffer = null
        if (offer == null) {
            manager.cancel(INCOMING_ID)
            return
        }
        if (!canNotify(this)) {
            stopListening()
            return
        }
        val notification = NotificationCompat.Builder(this, INCOMING_CHANNEL)
            .setSmallIcon(R.drawable.ic_receive_notification)
            .setContentTitle(getString(R.string.incoming_transfer_title))
            .setContentText(getString(R.string.incoming_transfer_detail))
            .setContentIntent(openAirpeer())
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .build()
        try {
            manager.notify(INCOMING_ID, notification)
            postedOffer = offer
        } catch (_: SecurityException) {
            stopListening()
        }
    }

    companion object {
        internal const val REVIEW = "local.airmesh.desktop.REVIEW_INCOMING"
        private const val STOP = "local.airmesh.desktop.STOP_LISTENING"
        private const val LISTENING_CHANNEL = "background_receiving"
        private const val INCOMING_CHANNEL = "incoming_transfers"
        private const val LISTENING_ID = 101
        private const val INCOMING_ID = 102

        // Activity, Service, and plugin callbacks all update this state on the main thread.
        private var running: BackgroundReceiveService? = null
        private var requested = false
        private var appVisible = false
        private var pendingOffer: String? = null

        internal val enabled: Boolean get() = requested

        internal fun setVisible(visible: Boolean) {
            appVisible = visible
            running?.updateNotification()
        }

        internal fun setOffer(id: String?) {
            pendingOffer = id
            running?.updateNotification()
        }

        internal fun canNotify(context: Context): Boolean {
            if (!NotificationManagerCompat.from(context).areNotificationsEnabled()) return false
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return true
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(NotificationChannel(LISTENING_CHANNEL,
                context.getString(R.string.background_listening_channel), NotificationManager.IMPORTANCE_LOW))
            manager.createNotificationChannel(NotificationChannel(INCOMING_CHANNEL,
                context.getString(R.string.incoming_transfer_channel), NotificationManager.IMPORTANCE_HIGH))
            return listOf(LISTENING_CHANNEL, INCOMING_CHANNEL).all {
                manager.getNotificationChannel(it).importance != NotificationManager.IMPORTANCE_NONE
            }
        }

        internal fun setEnabled(context: Context, enabled: Boolean) {
            if (enabled == requested) return
            val intent = Intent(context, BackgroundReceiveService::class.java)
            requested = enabled
            if (!enabled) {
                running?.updateNotification()
                context.stopService(intent)
                return
            }
            try {
                ContextCompat.startForegroundService(context, intent)
            } catch (error: RuntimeException) {
                requested = false
                throw error
            }
        }
    }
}
