package com.phonebridge.android

import android.Manifest
import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Environment
import android.os.FileObserver
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Telephony
import android.util.Log
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.phonebridge_ffi.AndroidAppItem
import uniffi.phonebridge_ffi.DesktopMediaInfo
import uniffi.phonebridge_ffi.IncomingEvent
import uniffi.phonebridge_ffi.PeerInfo
import uniffi.phonebridge_ffi.PhoneBridgeCore
import uniffi.phonebridge_ffi.PingResult
import uniffi.phonebridge_ffi.RemoteCommandSpecInfo
import uniffi.phonebridge_ffi.TransferInfo
import java.io.ByteArrayOutputStream
import java.io.File

data class PhoneMediaState(
    val playerName: String,
    val title: String,
    val artist: String,
    val playing: Boolean,
)

data class SyncedNotifSummary(
    val notifId: String,
    val appName: String,
    val title: String,
    val text: String,
)

data class BridgeUiState(
    val running: Boolean = false,
    val online: Boolean = false,
    val endpointId: String = "",
    val peers: List<PeerInfo> = emptyList(),
    val transfers: List<TransferInfo> = emptyList(),
    val desktopMedia: DesktopMediaInfo? = null,
    val phoneMedia: PhoneMediaState? = null,
    val recentNotifications: List<SyncedNotifSummary> = emptyList(),
    val remoteCommands: List<RemoteCommandSpecInfo> = emptyList(),
    val lastCommandFeedback: String = "",
    val shizukuRunning: Boolean = false,
    val shizukuGranted: Boolean = false,
    val batteryLevel: Int = -1,
    val batteryCharging: Boolean = false,
    val findPhoneRinging: Boolean = false,
    val mediaAudioTarget: String = "phone",
    val callAudioTarget: String = "phone",
    val btAudioConnected: Boolean = false,
    val btA2dpConnected: Boolean = false,
    val statusMessage: String = "Idle",
)

class PhoneBridgeService : Service() {
    companion object {
        private const val TAG = "PhoneBridgeService"
        private const val CHANNEL_ID = "phonebridge_service"
        private const val FILE_CHANNEL_ID = "phonebridge_files"
        private const val NOTIF_ID = 101

        private val _uiState = MutableStateFlow(BridgeUiState())
        val uiState: StateFlow<BridgeUiState> = _uiState.asStateFlow()

        @Volatile
        private var coreInstance: PhoneBridgeCore? = null

        @Volatile
        private var appContextRef: Context? = null

        @Volatile
        private var appInForeground: Boolean = false

        private sealed class InputAction {
            data class Move(val dx: Double, val dy: Double) : InputAction()
            data class Button(val button: UInt, val pressed: Boolean) : InputAction()
            data class Scroll(val vertical: Boolean, val delta: Double) : InputAction()
            data class SwipeThree(val dx: Double, val dy: Double) : InputAction()
            data class KeyLinux(val keycode: UInt, val pressed: Boolean) : InputAction()
            data class KeyText(val text: String) : InputAction()
            data object ReleaseAll : InputAction()
        }

        private val inputChannel = Channel<InputAction>(Channel.UNLIMITED)

        fun setAppForeground(inForeground: Boolean) {
            appInForeground = inForeground
        }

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
                refreshState()
                onDone(res)
            }
        }

        fun pingPeer(endpointId: String?, onDone: (Result<PingResult>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.pingPeer(endpointId) }
                refreshState()
                onDone(res)
            }
        }

        fun revokePeer(endpointId: String, onDone: (Result<Unit>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.revokePeer(endpointId) }
                refreshState()
                onDone(res)
            }
        }

        fun setCapability(endpointId: String, capability: String, enabled: Boolean, onDone: (Result<Unit>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.setCapability(endpointId, capability, enabled) }
                refreshState()
                if (res.isSuccess && enabled) {
                    appContextRef?.let { ctx ->
                        when (capability) {
                            "screen_mirror" -> syncAndroidApps(ctx)
                            "calls" -> syncContacts(ctx)
                            "sms" -> {
                                syncContacts(ctx)
                                syncSmsThreads(ctx, 40)
                            }
                        }
                    }
                }
                onDone(res)
            }
        }

        fun syncContactsNow(context: Context, onDone: (Result<Int>) -> Unit = {}) {
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { syncContacts(context) }
                onDone(res)
            }
        }

        fun scanCameraManifestNow(context: Context) {
            CoroutineScope(Dispatchers.IO).launch {
                runCatching { scanCameraManifest(context) }
            }
        }

        private fun scanCameraManifest(context: Context) {
            val core = coreInstance ?: return
            val granted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.READ_MEDIA_IMAGES,
            ) == PackageManager.PERMISSION_GRANTED ||
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                    ContextCompat.checkSelfPermission(
                        context,
                        Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
                    ) == PackageManager.PERMISSION_GRANTED)
            if (!granted) return
            val proj = arrayOf(
                MediaStore.Images.Media.DISPLAY_NAME,
                MediaStore.Images.Media.SIZE,
                MediaStore.Images.Media.DATE_MODIFIED,
            )
            val arr = org.json.JSONArray()
            runCatching {
                context.contentResolver.query(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    proj,
                    "${MediaStore.Images.Media.RELATIVE_PATH} LIKE ?",
                    arrayOf("DCIM/Camera%"),
                    "${MediaStore.Images.Media.DATE_MODIFIED} DESC",
                )?.use { c ->
                    var count = 0
                    while (c.moveToNext() && count < 5000) {
                        val name = c.getString(0) ?: continue
                        arr.put(
                            org.json.JSONObject().apply {
                                put("rel_path", name)
                                put("size", c.getLong(1))
                                put("mtime_ms", c.getLong(2) * 1000L)
                            },
                        )
                        count++
                    }
                }
            }
            runCatching { core.reportCameraManifestJson(arr.toString()) }
        }

        fun syncContacts(context: Context): Int {
            val core = coreInstance ?: return 0
            if (!_uiState.value.peers.any { !it.revoked && it.connected && (it.capabilities.calls || it.capabilities.sms) }) {
                return 0
            }
            val contacts = SmsContactsHelper.readContacts(context)
            core.sendContacts(contacts)
            return contacts.size
        }

        fun syncSmsThreads(context: Context, limit: Int = 40): Int {
            val core = coreInstance ?: return 0
            if (!_uiState.value.peers.any { !it.revoked && it.connected && it.capabilities.sms }) {
                return 0
            }
            val contacts = SmsContactsHelper.readContacts(context)
            val threads = SmsContactsHelper.readSmsThreads(context, contacts, limit)
            core.sendSmsThreads(threads)
            return threads.size
        }

        fun syncSmsMessages(context: Context, threadId: Long, limit: Int = 50): Int {
            val core = coreInstance ?: return 0
            if (!_uiState.value.peers.any { !it.revoked && it.connected && it.capabilities.sms }) {
                return 0
            }
            val msgs = SmsContactsHelper.readSmsMessages(context, threadId, limit)
            core.sendSmsMessages(threadId, msgs)
            return msgs.size
        }

        fun syncApps(context: Context, onDone: (Result<Int>) -> Unit) {
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { syncAndroidApps(context) }
                onDone(res)
            }
        }

        private fun drawableToPngBytes(drawable: Drawable, sizePx: Int = 96): ByteArray {
            val bmp = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(bmp)
            drawable.setBounds(0, 0, sizePx, sizePx)
            drawable.draw(canvas)
            val bos = ByteArrayOutputStream()
            bmp.compress(Bitmap.CompressFormat.PNG, 90, bos)
            bmp.recycle()
            val bytes = bos.toByteArray()
            return if (bytes.size <= 128 * 1024) bytes else ByteArray(0)
        }

        fun syncAndroidApps(context: Context): Int {
            val core = coreInstance ?: return 0
            if (!_uiState.value.peers.any { !it.revoked && it.connected && it.capabilities.screenMirror }) {
                return 0
            }
            val pm = context.packageManager
            val query = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
            val resolved = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.queryIntentActivities(query, PackageManager.ResolveInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.queryIntentActivities(query, 0)
            }
            val seen = HashSet<String>()
            val items = mutableListOf<AndroidAppItem>()
            for (ri in resolved) {
                val ai = ri.activityInfo ?: continue
                val pkg = ai.packageName ?: continue
                if (!seen.add(pkg)) continue
                val label = runCatching { ri.loadLabel(pm).toString() }
                    .getOrNull()
                    ?.takeIf { it.isNotBlank() } ?: pkg
                val iconPng = runCatching {
                    drawableToPngBytes(ri.loadIcon(pm))
                }.getOrDefault(ByteArray(0))
                items.add(AndroidAppItem(packageName = pkg, label = label, iconPng = iconPng))
            }
            items.sortBy { it.label.lowercase() }
            core.sendAndroidAppCatalog(items)
            return items.size
        }

        fun sendMediaCommand(endpointId: String?, action: String, onDone: (Result<Unit>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.sendMediaCommand(endpointId, action) }
                onDone(res)
            }
        }

        fun setAudioRouting(endpointId: String?, stream: String, target: String, onDone: (Result<Unit>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.setAudioRouting(endpointId, stream, target) }
                if (res.isSuccess) {
                    val prev = _uiState.value
                    _uiState.value = if (stream == "media") {
                        prev.copy(mediaAudioTarget = target)
                    } else {
                        prev.copy(callAudioTarget = target)
                    }
                }
                onDone(res)
            }
        }

        fun sendUri(context: Context, uri: Uri, endpointId: String?, onDone: (Result<String>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching {
                    val fileName = resolveDisplayName(context, uri)
                    val outDir = File(context.cacheDir, "outbound").apply { mkdirs() }
                    val tempFile = File(outDir, fileName)
                    context.contentResolver.openInputStream(uri)?.use { input ->
                        tempFile.outputStream().use { output -> input.copyTo(output) }
                    } ?: error("Failed to open selected file")
                    core.sendFile(endpointId, tempFile.absolutePath)
                }
                refreshState()
                onDone(res)
            }
        }

        fun postNotification(
            notifId: String,
            appName: String,
            title: String,
            text: String,
            postedAtMs: Long,
            canReply: Boolean,
            isOngoing: Boolean,
            context: Context? = null,
        ) {
            val summary = SyncedNotifSummary(notifId, appName, title, text)
            val prev = _uiState.value.recentNotifications.filterNot { it.notifId == notifId }
            _uiState.value = _uiState.value.copy(
                recentNotifications = (listOf(summary) + prev).take(15),
            )
            val core = coreInstance ?: return
            // Forward each distinct notification exactly once. Re-syncs of the
            // whole shade (listener connect, service start, peer connect) must
            // not re-notify the PC with everything already mirrored.
            if (context != null) {
                val dedupKey = "$notifId|$postedAtMs|${title.hashCode()}|${text.hashCode()}"
                if (!markForwarded(context, dedupKey)) return
            }
            CoroutineScope(Dispatchers.IO).launch {
                core.postNotification(notifId, appName, title, text, postedAtMs, canReply, isOngoing)
            }
        }

        private val forwardedLock = Any()

        /** Returns true if [key] was newly recorded, false if already forwarded. */
        private fun markForwarded(context: Context, key: String): Boolean {
            synchronized(forwardedLock) {
                val prefs = context.getSharedPreferences("forwarded_notifs", Context.MODE_PRIVATE)
                val set = (prefs.getStringSet("keys", emptySet()) ?: emptySet()).toMutableSet()
                if (key in set) return false
                set.add(key)
                if (set.size > 300) {
                    set.clear()
                    set.add(key)
                }
                prefs.edit().putStringSet("keys", set).apply()
                return true
            }
        }

        private fun clearForwarded(context: Context, notifId: String) {
            synchronized(forwardedLock) {
                val prefs = context.getSharedPreferences("forwarded_notifs", Context.MODE_PRIVATE)
                val set = (prefs.getStringSet("keys", emptySet()) ?: emptySet())
                    .filterNot { it.startsWith("$notifId|") }
                    .toMutableSet()
                prefs.edit().putStringSet("keys", set).apply()
            }
        }

        fun dismissNotification(notifId: String, context: Context? = null) {
            _uiState.value = _uiState.value.copy(
                recentNotifications = _uiState.value.recentNotifications.filterNot { it.notifId == notifId },
            )
            if (context != null) clearForwarded(context, notifId)
            val core = coreInstance ?: return
            CoroutineScope(Dispatchers.IO).launch {
                core.dismissNotification(notifId)
            }
        }

        fun sendMediaState(
            playerName: String,
            title: String,
            artist: String,
            album: String,
            playing: Boolean,
            positionMs: Long,
            durationMs: Long,
        ) {
            _uiState.value = _uiState.value.copy(
                phoneMedia = PhoneMediaState(playerName, title, artist, playing),
            )
            val core = coreInstance ?: return
            CoroutineScope(Dispatchers.IO).launch {
                core.sendMediaState(playerName, title, artist, album, playing, positionMs, durationMs)
            }
        }

        fun stopFindPhone() {
            FindPhonePlayer.stop()
            _uiState.value = _uiState.value.copy(findPhoneRinging = false)
        }

        fun syncClipboardNow(context: Context): Boolean {
            val core = coreInstance ?: return false
            val km = context.getSystemService(KeyguardManager::class.java)
            val foregroundUnlocked = appInForeground && (km?.isKeyguardLocked != true)
            val clip = ShizukuClipboardHelper.readCurrentClipboard(context, foregroundUnlocked) ?: return false
            return core.sendClipboard(clip.mimeType, clip.data, clip.sensitive)
        }

        fun sendClipboardText(text: String): Boolean {
            val core = coreInstance ?: return false
            if (text.isEmpty()) return false
            return core.sendClipboard("text/plain", text.toByteArray(Charsets.UTF_8), false)
        }

        fun sendPointerMove(dx: Double, dy: Double) {
            inputChannel.trySend(InputAction.Move(dx, dy))
        }

        fun sendPointerButton(button: UInt, pressed: Boolean) {
            inputChannel.trySend(InputAction.Button(button, pressed))
        }

        fun sendPointerScroll(vertical: Boolean, delta: Double) {
            inputChannel.trySend(InputAction.Scroll(vertical, delta))
        }

        fun sendSwipeThree(dx: Double, dy: Double) {
            inputChannel.trySend(InputAction.SwipeThree(dx, dy))
        }

        fun sendKeyLinux(keycode: UInt, pressed: Boolean) {
            inputChannel.trySend(InputAction.KeyLinux(keycode, pressed))
        }

        fun sendKeyText(text: String) {
            inputChannel.trySend(InputAction.KeyText(text))
        }

        fun releaseAllInput() {
            inputChannel.trySend(InputAction.ReleaseAll)
        }

        fun runRemoteCommand(commandId: String, onDone: (Result<Unit>) -> Unit) {
            val core = coreInstance ?: return onDone(Result.failure(IllegalStateException("Not started")))
            CoroutineScope(Dispatchers.IO).launch {
                val res = runCatching { core.runRemoteCommand(null, commandId) }
                onDone(res)
            }
        }

        fun refreshState() {
            val core = coreInstance ?: return
            _uiState.value = _uiState.value.copy(
                online = core.isOnline(),
                peers = core.listPeers(),
                transfers = core.listTransfers(),
                desktopMedia = core.desktopMedia(),
                remoteCommands = core.listRemoteCommands(),
                shizukuRunning = ShizukuClipboardHelper.isShizukuRunning(),
                shizukuGranted = ShizukuClipboardHelper.hasShizukuPermission(),
            )
        }

        private fun resolveDisplayName(context: Context, uri: Uri): String {
            var name: String? = null
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) name = c.getString(idx)
                }
            }
            val raw = (name ?: uri.lastPathSegment ?: "shared_file").substringAfterLast('/')
            return raw.replace(Regex("[^A-Za-z0-9._ -]"), "_").ifBlank { "shared_file" }
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mainHandler = Handler(Looper.getMainLooper())

    private val clipListener = ClipboardManager.OnPrimaryClipChangedListener {
        scope.launch {
            if (_uiState.value.peers.any { !it.revoked && it.capabilities.clipboard }) {
                syncClipboardNow(applicationContext)
            }
        }
    }

    private val batteryReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
            val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, 100).coerceAtLeast(1)
            val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
            val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
                status == BatteryManager.BATTERY_STATUS_FULL
            if (level >= 0) {
                val pct = (level * 100) / scale
                _uiState.value = _uiState.value.copy(batteryLevel = pct, batteryCharging = charging)
                scope.launch { coreInstance?.reportBattery(pct.toUInt(), charging) }
            }
        }
    }

    private var smsReceiverRegistered = false
    private val smsReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION) return
            scope.launch {
                delay(450L)
                syncSmsThreads(applicationContext, 40)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        appContextRef = applicationContext
        createNotificationChannels()
        val notif = buildNotification("Starting PhoneBridge node...")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        } else {
            startForeground(NOTIF_ID, notif)
        }

        registerReceiver(batteryReceiver, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        runCatching {
            ContextCompat.registerReceiver(
                this,
                smsReceiver,
                IntentFilter(Telephony.Sms.Intents.SMS_RECEIVED_ACTION),
                ContextCompat.RECEIVER_EXPORTED,
            )
            smsReceiverRegistered = true
        }
        mainHandler.post {
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            cm?.addPrimaryClipChangedListener(clipListener)
        }

        scope.launch {
            try {
                NativeBridge.ensureInitialized(applicationContext)
                if (coreInstance == null) {
                    val secret = IdentityStore.loadOrCreateSecretBlob(applicationContext)
                    val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
                    val stateDir = filesDir.resolve("rust_state").absolutePath
                    val dlDir = (getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: filesDir)
                        .resolve("PhoneBridge")
                        .apply { mkdirs() }
                        .absolutePath
                    val core = PhoneBridgeCore(secret, deviceName, stateDir, dlDir)
                    coreInstance = core
                    _uiState.value = _uiState.value.copy(
                        running = true,
                        endpointId = core.endpointId(),
                        statusMessage = "Connecting to iroh...",
                    )
                    core.start()
                    secret.fill(0)
                    val watcher = SyncFolderWatcher(File(dlDir)) {
                        runCatching { coreInstance?.notifySyncChanged() }
                    }
                    watcher.start()
                    syncWatcher = watcher
                }
                val core = coreInstance!!
                val snap = _uiState.value
                if (snap.batteryLevel >= 0) {
                    core.reportBattery(snap.batteryLevel.toUInt(), snap.batteryCharging)
                }
                _uiState.value = _uiState.value.copy(
                    running = true,
                    online = core.isOnline(),
                    endpointId = core.endpointId(),
                    peers = core.listPeers(),
                    transfers = core.listTransfers(),
                    statusMessage = "Online",
                )
                updateNotification("PhoneBridge active")
                PhoneBridgeNotificationListener.rebind(applicationContext)
                PhoneBridgeNotificationListener.syncNow()

                launch {
                    while (isActive) {
                        val first = inputChannel.receive()
                        if (first is InputAction.Move) {
                            var sumDx = first.dx
                            var sumDy = first.dy
                            var deferred: InputAction? = null
                            while (true) {
                                val next = inputChannel.tryReceive().getOrNull() ?: break
                                if (next is InputAction.Move) {
                                    sumDx += next.dx
                                    sumDy += next.dy
                                } else {
                                    deferred = next
                                    break
                                }
                            }
                            core.sendPointerMove(null, sumDx, sumDy)
                            if (deferred != null) dispatchInputAction(core, deferred)
                        } else {
                            dispatchInputAction(core, first)
                        }
                    }
                }

                var hadConnectedPeer = false
                var tick = 0
                while (isActive) {
                    handleIncomingEvents(core.drainEvents())
                    if (tick % 4 == 0) {
                        refreshState()
                        val st = _uiState.value
                        val hasPeer = st.peers.any { !it.revoked && it.connected }
                        if (hasPeer && !hadConnectedPeer) {
                            PhoneBridgeNotificationListener.rebind(applicationContext)
                            PhoneBridgeNotificationListener.syncNow()
                            if (st.peers.any { !it.revoked && it.connected && it.capabilities.screenMirror }) {
                                syncAndroidApps(applicationContext)
                            }
                            if (st.peers.any { !it.revoked && it.connected && (it.capabilities.calls || it.capabilities.sms) }) {
                                syncContacts(applicationContext)
                            }
                            if (st.peers.any { !it.revoked && it.connected && it.capabilities.sms }) {
                                syncSmsThreads(applicationContext, 40)
                            }
                            if (st.peers.any { !it.revoked && it.connected && it.capabilities.filesystemMount }) {
                                scanCameraManifestNow(applicationContext)
                            }
                        }
                        hadConnectedPeer = hasPeer
                        if (st.batteryLevel >= 0) {
                            core.reportBattery(st.batteryLevel.toUInt(), st.batteryCharging)
                        }
                    }
                    if (tick % 2 == 0) {
                        val st = _uiState.value
                        if (st.shizukuGranted && st.peers.any { !it.revoked && it.connected && it.capabilities.clipboard }) {
                            syncClipboardNow(applicationContext)
                        }
                    }
                    if (tick % 240 == 0) {
                        val st = _uiState.value
                        if (st.peers.any { !it.revoked && it.connected && it.capabilities.filesystemMount }) {
                            scanCameraManifestNow(applicationContext)
                        }
                    }
                    tick++
                    delay(500L)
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

    private fun dispatchInputAction(core: PhoneBridgeCore, action: InputAction) {
        when (action) {
            is InputAction.Move -> core.sendPointerMove(null, action.dx, action.dy)
            is InputAction.Button -> core.sendPointerButton(null, action.button, action.pressed)
            is InputAction.Scroll -> core.sendPointerScroll(null, action.vertical, action.delta)
            is InputAction.SwipeThree -> core.sendPointerSwipeThree(null, action.dx, action.dy)
            is InputAction.KeyLinux -> core.sendKeyLinux(null, action.keycode, action.pressed)
            is InputAction.KeyText -> core.sendKeyText(null, action.text)
            is InputAction.ReleaseAll -> core.releaseAllInput(null)
        }
    }

    private var syncWatcher: SyncFolderWatcher? = null

    private fun handleCameraPull(relPath: String) {
        val core = coreInstance ?: return
        val name = relPath.substringAfterLast('/')
        val uri = queryCameraUri(name) ?: return
        val dir = File(cacheDir, "camera-pull").apply { mkdirs() }
        val temp = File(dir, name)
        runCatching {
            contentResolver.openInputStream(uri)?.use { inp ->
                temp.outputStream().use { out -> inp.copyTo(out) }
            } ?: return
            core.sendFileWithRel(null, temp.absolutePath, "camera/$name")
        }
    }

    private fun queryCameraUri(displayName: String): Uri? {
        val proj = arrayOf(MediaStore.Images.Media._ID)
        contentResolver.query(
            MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
            proj,
            "${MediaStore.Images.Media.DISPLAY_NAME}=?",
            arrayOf(displayName),
            null,
        )?.use { c ->
            if (c.moveToFirst()) {
                return Uri.withAppendedPath(
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                    c.getLong(0).toString(),
                )
            }
        }
        return null
    }

    private fun handleIncomingEvents(events: List<IncomingEvent>) {
        for (ev in events) {
            when (ev) {
                is IncomingEvent.FindPhone -> {
                    if (ev.active) {
                        FindPhonePlayer.start(applicationContext)
                        _uiState.value = _uiState.value.copy(findPhoneRinging = true)
                    } else {
                        stopFindPhone()
                    }
                }
                is IncomingEvent.NotificationReply -> {
                    PhoneBridgeNotificationListener.sendReply(ev.notifId, ev.replyText)
                }
                is IncomingEvent.NotificationDismiss -> {
                    PhoneBridgeNotificationListener.dismiss(ev.notifId)
                }
                is IncomingEvent.MediaCommand -> {
                    PhoneBridgeNotificationListener.dispatchMediaCommand(ev.action)
                }
                is IncomingEvent.DesktopMediaUpdated -> {
                    _uiState.value = _uiState.value.copy(desktopMedia = ev.media)
                }
                is IncomingEvent.FileReceived -> {
                    exportToPublicDownloads(ev.fileName, File(ev.savedPath))
                    showFileNotification("File received", "Saved ${ev.fileName} to Downloads/PhoneBridge")
                }
                is IncomingEvent.ClipboardUpdated -> {
                    mainHandler.post {
                        runCatching {
                            ShizukuClipboardHelper.applyIncomingClipboard(
                                applicationContext,
                                ev.mimeType,
                                ev.data,
                            )
                        }
                    }
                }
                is IncomingEvent.RemoteCommandsUpdated -> {
                    _uiState.value = _uiState.value.copy(remoteCommands = ev.commands)
                }
                is IncomingEvent.RemoteCommandResult -> {
                    _uiState.value = _uiState.value.copy(
                        lastCommandFeedback = if (ev.ok) ev.message else "Rejected: ${ev.message}",
                        statusMessage = if (ev.ok) ev.message else "Command failed: ${ev.message}",
                    )
                }
                is IncomingEvent.AndroidAppsRequested -> {
                    scope.launch(Dispatchers.IO) {
                        runCatching {
                            val count = syncAndroidApps(applicationContext)
                            if (count > 0) {
                                _uiState.value = _uiState.value.copy(
                                    statusMessage = "Synced $count apps to PC",
                                )
                            }
                        }
                    }
                }
                is IncomingEvent.ContactsRequested -> {
                    scope.launch(Dispatchers.IO) {
                        runCatching { syncContacts(applicationContext) }
                    }
                }
                is IncomingEvent.SmsThreadsRequested -> {
                    scope.launch(Dispatchers.IO) {
                        runCatching { syncSmsThreads(applicationContext, ev.limit.toInt()) }
                    }
                }
                is IncomingEvent.SmsMessagesRequested -> {
                    scope.launch(Dispatchers.IO) {
                        runCatching { syncSmsMessages(applicationContext, ev.threadId, ev.limit.toInt()) }
                    }
                }
                is IncomingEvent.SmsSendRequested -> {
                    scope.launch(Dispatchers.IO) {
                        val (ok, msg) = SmsContactsHelper.sendSms(
                            applicationContext,
                            ev.requestId,
                            ev.address,
                            ev.body,
                        )
                        runCatching { coreInstance?.sendSmsResult(ev.requestId, ok, msg) }
                        if (ok) {
                            delay(500L)
                            runCatching { syncSmsThreads(applicationContext, 40) }
                        }
                    }
                }
                is IncomingEvent.CallAudioTargetChanged -> {
                    _uiState.value = _uiState.value.copy(callAudioTarget = ev.target)
                    SmsContactsHelper.applyCallAudioTarget(applicationContext, ev.target)
                }
                is IncomingEvent.AudioRoutingUpdated -> {
                    _uiState.value = _uiState.value.copy(
                        mediaAudioTarget = ev.mediaTarget,
                        callAudioTarget = ev.callTarget,
                        btAudioConnected = ev.bluetoothConnected,
                        btA2dpConnected = ev.a2dpConnected,
                    )
                }
                is IncomingEvent.CameraPullRequested -> {
                    val relPath = ev.relPath
                    scope.launch(Dispatchers.IO) { handleCameraPull(relPath) }
                }
                is IncomingEvent.SyncChanged -> {
                    // Daemon drives sync cycles; nothing to do on the phone.
                }
            }
        }
    }

    private fun exportToPublicDownloads(fileName: String, src: File) {
        if (!src.exists()) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, fileName)
                put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/PhoneBridge")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val resolver = contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return
            runCatching {
                resolver.openOutputStream(uri)?.use { out ->
                    src.inputStream().use { inp -> inp.copyTo(out) }
                }
                values.clear()
                values.put(MediaStore.Downloads.IS_PENDING, 0)
                resolver.update(uri, values, null, null)
            }
        }
    }

    private fun showFileNotification(title: String, body: String) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, FILE_CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        val notif = builder
            .setContentTitle(title)
            .setContentText(body)
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setAutoCancel(true)
            .build()
        nm.notify(202, notif)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = START_STICKY

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        super.onDestroy()
        unregisterReceiver(batteryReceiver)
        if (smsReceiverRegistered) {
            runCatching { unregisterReceiver(smsReceiver) }
        }
        mainHandler.post {
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            cm?.removePrimaryClipChangedListener(clipListener)
        }
        FindPhonePlayer.stop()
        scope.cancel()
        coreInstance?.stop()
    }

    private fun createNotificationChannels() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            nm?.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "PhoneBridge Connection", NotificationManager.IMPORTANCE_LOW)
            )
            nm?.createNotificationChannel(
                NotificationChannel(FILE_CHANNEL_ID, "PhoneBridge Transfers", NotificationManager.IMPORTANCE_DEFAULT)
            )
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

/** Recursively watches the sync folder (skipping sync-internal dirs) and
 *  debounces change bursts into a single callback. */
private class SyncFolderWatcher(
    private val root: File,
    private val onChange: () -> Unit,
) {
    private val handler = Handler(Looper.getMainLooper())
    private val watchers = mutableListOf<FileObserver>()
    private val pending = Runnable { onChange() }

    fun start() {
        root.mkdirs()
        addWatch(root)
    }

    private fun schedule() {
        handler.removeCallbacks(pending)
        handler.postDelayed(pending, 800)
    }

    private fun addWatch(dir: File) {
        if (!dir.isDirectory) return
        val name = dir.name
        if (name == ".partial" || name == ".phonebridge-trash" || name == ".phonebridge") return
        val observer = object : FileObserver(
            dir,
            CREATE or MODIFY or DELETE or MOVED_FROM or MOVED_TO or CLOSE_WRITE,
        ) {
            override fun onEvent(event: Int, path: String?) {
                schedule()
                if (path != null && event and CREATE != 0) {
                    val child = File(dir, path)
                    if (child.isDirectory) addWatch(child)
                }
            }
        }
        observer.startWatching()
        watchers.add(observer)
        dir.listFiles()?.forEach { child ->
            if (child.isDirectory) addWatch(child)
        }
    }
}
