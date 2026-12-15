package com.phonebridge.android

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.Bundle
import android.provider.Settings
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import java.util.concurrent.ConcurrentHashMap

class PhoneBridgeNotificationListener : NotificationListenerService() {
    companion object {
        @Volatile
        private var instance: PhoneBridgeNotificationListener? = null

        private data class ReplyAction(
            val actionIntent: PendingIntent,
            val remoteInputs: Array<RemoteInput>,
            val resultKey: String,
        )

        private val replyActions = ConcurrentHashMap<String, ReplyAction>()

        fun isEnabled(context: Context): Boolean {
            val cn = ComponentName(context, PhoneBridgeNotificationListener::class.java)
            // Official API first: reading the secure setting directly returns
            // empty for third-party apps on some OEM builds (e.g. MIUI), which
            // made the app believe the listener was revoked and skip rebinds.
            val nm = context.getSystemService(NotificationManager::class.java)
            if (nm != null && runCatching { nm.isNotificationListenerAccessGranted(cn) }.getOrDefault(false)) {
                return true
            }
            val flat = Settings.Secure.getString(
                context.contentResolver,
                "enabled_notification_listeners",
            ) ?: return false
            val self = cn.flattenToString()
            return flat.split(':').any { it.equals(self, ignoreCase = true) }
        }

        fun isConnected(): Boolean = instance != null

        @Volatile
        private var lastToggleRebindMs: Long = 0L

        fun rebind(context: Context, forceToggle: Boolean = false) {
            if (!isEnabled(context)) return
            val cn = ComponentName(context, PhoneBridgeNotificationListener::class.java)
            runCatching {
                NotificationListenerService.requestRebind(cn)
            }
            if (isConnected()) return
            val now = System.currentTimeMillis()
            if (forceToggle || now - lastToggleRebindMs >= 30_000L) {
                lastToggleRebindMs = now
                runCatching {
                    val pm = context.packageManager
                    pm.setComponentEnabledSetting(
                        cn,
                        android.content.pm.PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                        android.content.pm.PackageManager.DONT_KILL_APP,
                    )
                    pm.setComponentEnabledSetting(
                        cn,
                        android.content.pm.PackageManager.COMPONENT_ENABLED_STATE_ENABLED,
                        android.content.pm.PackageManager.DONT_KILL_APP,
                    )
                    NotificationListenerService.requestRebind(cn)
                }
            }
        }

        fun sendReply(notifId: String, replyText: String) {
            val action = replyActions[notifId] ?: return
            val fillIn = Intent()
            val bundle = Bundle().apply {
                putCharSequence(action.resultKey, replyText)
            }
            RemoteInput.addResultsToIntent(action.remoteInputs, fillIn, bundle)
            runCatching {
                action.actionIntent.send(instance, 0, fillIn)
            }
        }

        fun dismiss(notifId: String) {
            runCatching {
                instance?.cancelNotification(notifId)
            }
            replyActions.remove(notifId)
        }

        fun dispatchMediaCommand(action: String) {
            instance?.handleMediaCommand(action)
        }

        fun syncNow() {
            instance?.syncAllActive()
        }
    }

    private var mediaSessionManager: MediaSessionManager? = null
    private var activeController: MediaController? = null

    private val sessionCallback = object : MediaController.Callback() {
        override fun onPlaybackStateChanged(state: PlaybackState?) {
            pushActiveMediaState()
        }

        override fun onMetadataChanged(metadata: MediaMetadata?) {
            pushActiveMediaState()
        }
    }

    private val sessionsChangedListener =
        MediaSessionManager.OnActiveSessionsChangedListener { controllers ->
            updateControllers(controllers.orEmpty())
        }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
        runCatching {
            val mgr = getSystemService(MediaSessionManager::class.java)
            mediaSessionManager = mgr
            val cn = ComponentName(this, PhoneBridgeNotificationListener::class.java)
            mgr?.addOnActiveSessionsChangedListener(sessionsChangedListener, cn)
            updateControllers(mgr?.getActiveSessions(cn).orEmpty())
        }
        syncAllActive()
    }

    private fun syncAllActive() {
        runCatching {
            activeNotifications?.forEach { onNotificationPosted(it) }
        }
        runCatching {
            val mgr = mediaSessionManager ?: getSystemService(MediaSessionManager::class.java)
            val cn = ComponentName(this, PhoneBridgeNotificationListener::class.java)
            updateControllers(mgr?.getActiveSessions(cn).orEmpty())
        }
    }

    override fun onListenerDisconnected() {
        super.onListenerDisconnected()
        runCatching {
            mediaSessionManager?.removeOnActiveSessionsChangedListener(sessionsChangedListener)
            activeController?.unregisterCallback(sessionCallback)
        }
        activeController = null
        instance = null
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        val item = sbn ?: return
        if (item.packageName == packageName) return
        val notif = item.notification ?: return
        if ((notif.flags and Notification.FLAG_GROUP_SUMMARY) != 0) return

        val extras = notif.extras ?: Bundle.EMPTY
        val title = (extras.getCharSequence(Notification.EXTRA_TITLE_BIG)
            ?: extras.getCharSequence(Notification.EXTRA_TITLE))?.toString().orEmpty()
        val text = (extras.getCharSequence(Notification.EXTRA_BIG_TEXT)
            ?: extras.getCharSequence(Notification.EXTRA_TEXT)
            ?: extras.getCharSequence(Notification.EXTRA_SUB_TEXT)
            ?: extras.getCharSequence(Notification.EXTRA_SUMMARY_TEXT))?.toString().orEmpty()
        if (title.isBlank() && text.isBlank()) return

        val appName = runCatching {
            val ai = packageManager.getApplicationInfo(item.packageName, 0)
            packageManager.getApplicationLabel(ai).toString()
        }.getOrElse { item.packageName }

        val replyCapable = extractReplyAction(notif)?.also {
            replyActions[item.key] = it
        } != null

        PhoneBridgeService.postNotification(
            notifId = item.key,
            appName = appName,
            title = title,
            text = text,
            postedAtMs = item.postTime,
            canReply = replyCapable,
            isOngoing = item.isOngoing,
            context = applicationContext,
        )
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        val item = sbn ?: return
        if (item.packageName == packageName) return
        replyActions.remove(item.key)
        PhoneBridgeService.dismissNotification(item.key, applicationContext)
    }

    private fun extractReplyAction(notif: Notification): ReplyAction? {
        val actions = notif.actions ?: return null
        for (act in actions) {
            val inputs = act.remoteInputs ?: continue
            val first = inputs.firstOrNull() ?: continue
            val pending = act.actionIntent ?: continue
            return ReplyAction(
                actionIntent = pending,
                remoteInputs = inputs,
                resultKey = first.resultKey,
            )
        }
        return null
    }

    private fun updateControllers(controllers: List<MediaController>) {
        activeController?.unregisterCallback(sessionCallback)
        activeController = controllers.firstOrNull {
            it.playbackState?.state == PlaybackState.STATE_PLAYING
        } ?: controllers.firstOrNull()
        activeController?.registerCallback(sessionCallback)
        pushActiveMediaState()
    }

    private fun pushActiveMediaState() {
        val ctrl = activeController ?: return
        val meta = ctrl.metadata
        val pb = ctrl.playbackState
        val title = meta?.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty()
        val artist = meta?.getString(MediaMetadata.METADATA_KEY_ARTIST).orEmpty()
        val album = meta?.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty()
        val dur = meta?.getLong(MediaMetadata.METADATA_KEY_DURATION) ?: 0L
        val playing = pb?.state == PlaybackState.STATE_PLAYING
        val pos = pb?.position ?: 0L

        PhoneBridgeService.sendMediaState(
            playerName = ctrl.packageName,
            title = title,
            artist = artist,
            album = album,
            playing = playing,
            positionMs = pos,
            durationMs = dur,
        )
    }

    private fun handleMediaCommand(action: String) {
        val ctrl = activeController ?: return
        val tc = ctrl.transportControls
        when (action) {
            "play" -> tc.play()
            "pause" -> tc.pause()
            "play_pause" -> {
                if (ctrl.playbackState?.state == PlaybackState.STATE_PLAYING) tc.pause() else tc.play()
            }
            "next" -> tc.skipToNext()
            "previous", "prev" -> tc.skipToPrevious()
            "stop" -> tc.stop()
        }
    }
}

