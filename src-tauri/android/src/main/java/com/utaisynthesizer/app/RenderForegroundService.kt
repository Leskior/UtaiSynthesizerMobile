package com.utaisynthesizer.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import app.tauri.plugin.Invoke
import java.util.Locale

/** Keeps the process eligible to run while an already-started vocal render owns the service. */
class RenderForegroundService : Service() {
    private var token: String? = null
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val requestToken = intent?.getStringExtra(EXTRA_TOKEN)
        try {
            val notification = notification()
            when {
                Build.VERSION.SDK_INT >= 35 -> startForeground(NOTIFICATION_ID, notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROCESSING)
                Build.VERSION.SDK_INT >= 29 -> startForeground(NOTIFICATION_ID, notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
                else -> startForeground(NOTIFICATION_ID, notification)
            }
            val request = pending?.takeIf { it.token == requestToken }
            if (request == null) {
                if (token == null) stopSelf(startId)
                return START_NOT_STICKY
            }
            val power = getSystemService(PowerManager::class.java)
            wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "$packageName:voice-render").apply {
                setReferenceCounted(false)
                acquire(6 * 60 * 60 * 1000L)
            }
            token = request.token
            active = this
            pending = null
            Log.i(TAG, "Vocal render foreground service started")
            request.invoke.resolve()
        } catch (error: Exception) {
            pending?.takeIf { it.token == requestToken }?.invoke?.reject(error.message ?: "Cannot protect vocal render")
            if (pending?.token == requestToken) pending = null
            stopSelf(startId)
        }
        return START_NOT_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "Android foreground-service time limit reached during vocal render")
        stopSelf(startId)
    }

    override fun onDestroy() {
        if (active === this) active = null
        wakeLock?.let { if (it.isHeld) it.release() }
        wakeLock = null
        token = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        Log.i(TAG, "Vocal render foreground service stopped")
        super.onDestroy()
    }

    private fun notification(): Notification {
        val (title, text) = when (Locale.getDefault().language) {
            "zh" -> "正在渲染人声" to "点按返回 UtaiSynthesizer 查看进度或取消。"
            "ja" -> "歌声をレンダリング中" to "タップして UtaiSynthesizer で進捗の確認や中止ができます。"
            else -> "Rendering vocals" to "Tap to return to UtaiSynthesizer to view progress or cancel."
        }
        val builder = if (Build.VERSION.SDK_INT >= 26) {
            val manager = getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(NotificationChannel(CHANNEL, title, NotificationManager.IMPORTANCE_LOW))
            Notification.Builder(this, CHANNEL)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        packageManager.getLaunchIntentForPackage(packageName)?.let { launch ->
            builder.setContentIntent(PendingIntent.getActivity(this, 0, launch,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE))
        }
        return builder.setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(title).setContentText(text).setOngoing(true).setOnlyAlertOnce(true).build()
    }

    companion object {
        private const val TAG = "UtaiRenderService"
        private const val CHANNEL = "vocal_render"
        private const val NOTIFICATION_ID = 6814
        private const val EXTRA_TOKEN = "token"

        private data class Request(val token: String, val invoke: Invoke)

        // Plugin commands and Service lifecycle callbacks both run on the main thread.
        private var pending: Request? = null
        private var active: RenderForegroundService? = null

        fun begin(context: Context, token: String, invoke: Invoke) {
            if (pending != null || active != null) {
                invoke.reject("Vocal render foreground service is busy")
                return
            }
            pending = Request(token, invoke)
            val intent = Intent(context, RenderForegroundService::class.java).putExtra(EXTRA_TOKEN, token)
            try {
                if (Build.VERSION.SDK_INT >= 26) context.startForegroundService(intent)
                else context.startService(intent)
            } catch (error: Exception) {
                pending = null
                invoke.reject(error.message ?: "Cannot start vocal render foreground service")
            }
        }

        fun end(token: String) {
            pending?.takeIf { it.token == token }?.let {
                pending = null
                it.invoke.reject("Vocal render stopped before foreground service started")
            }
            active?.takeIf { it.token == token }?.let { service ->
                active = null
                service.stopSelf()
            }
        }
    }
}
