package com.phonebridge.android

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
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.phonebridge_ffi.PeerInfo
import uniffi.phonebridge_ffi.PhoneBridgeCore
import uniffi.phonebridge_ffi.PingResult

data class BridgeUiState(
    val running: Boolean = false,
    val online: Boolean = false,
    val endpointId: String = "",
    val peers: List<PeerInfo> = emptyList(),
    val statusMessage: String = "Idle",
)

class PhoneBridgeService : Service() {
    companion object {
        private const val TAG = "PhoneBridgeService"
        private const val CHANNEL_ID = "phonebridge_service"
        private const val NOTIF_ID = 101

        private val _uiState = MutableStateFlow(BridgeUiState())
        val uiState: StateFlow<BridgeUiState> = _uiState.asStateFlow()

        @Volatile
        private var coreInstance: PhoneBridgeCore? = null

        fun start(context: Context) {
            val intent = Intent(context, PhoneBridgeService::class.java)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun pairWithQr(qrJson: String, onDone: (Result<PeerInfo>) -> Unit) {
            val core = coreInstance
            if (core == null) {
                onDone(Result.failure(IllegalStateException("Service not started")))
                return
            }
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.pairWithQr(qrJson) }
                refreshPeers()
                onDone(res)
            }
        }

        fun pingPeer(endpointId: String?, onDone: (Result<PingResult>) -> Unit) {
            val core = coreInstance
            if (core == null) {
                onDone(Result.failure(IllegalStateException("Service not started")))
                return
            }
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.pingPeer(endpointId) }
                refreshPeers()
                onDone(res)
            }
        }

        fun revokePeer(endpointId: String, onDone: (Result<Unit>) -> Unit) {
            val core = coreInstance
            if (core == null) {
                onDone(Result.failure(IllegalStateException("Service not started")))
                return
            }
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.revokePeer(endpointId) }
                refreshPeers()
                onDone(res)
            }
        }

        fun refreshPeers() {
            val core = coreInstance ?: return
            val peers = core.listPeers()
            _uiState.value = _uiState.value.copy(
                online = core.isOnline(),
                peers = peers,
            )
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        val notif = buildNotification("Starting PhoneBridge node...")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        } else {
            startForeground(NOTIF_ID, notif)
        }

        scope.launch {
            try {
                NativeBridge.ensureInitialized(applicationContext)
                if (coreInstance == null) {
                    val secret = IdentityStore.loadOrCreateSecretBlob(applicationContext)
                    val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
                    val stateDir = filesDir.resolve("rust_state").absolutePath
                    val core = PhoneBridgeCore(secret, deviceName, stateDir)
                    coreInstance = core
                    _uiState.value = _uiState.value.copy(
                        running = true,
                        endpointId = core.endpointId(),
                        statusMessage = "Connecting to iroh...",
                    )
                    core.start()
                    secret.fill(0)
                }
                val core = coreInstance!!
                _uiState.value = _uiState.value.copy(
                    running = true,
                    online = core.isOnline(),
                    endpointId = core.endpointId(),
                    peers = core.listPeers(),
                    statusMessage = "Online",
                )
                updateNotification("PhoneBridge active")

                while (isActive) {
                    delay(3000L)
                    refreshPeers()
                }
            } catch (t: Throwable) {
                Log.e(TAG, "Core startup failed: ${t.message}")
                _uiState.value = _uiState.value.copy(
                    running = false,
                    online = false,
                    statusMessage = "Error: ${t.message}",
                )
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = START_STICKY

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        super.onDestroy()
        scope.cancel()
        coreInstance?.stop()
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            val ch = NotificationChannel(
                CHANNEL_ID,
                "PhoneBridge Connection",
                NotificationManager.IMPORTANCE_LOW,
            )
            nm?.createNotificationChannel(ch)
        }
    }

    private fun buildNotification(text: String): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        return builder
            .setContentTitle("PhoneBridge")
            .setContentText(text)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentIntent(openIntent)
            .setOngoing(true)
            .build()
    }

    private fun updateNotification(text: String) {
        val nm = getSystemService(NotificationManager::class.java)
        nm?.notify(NOTIF_ID, buildNotification(text))
    }
}

