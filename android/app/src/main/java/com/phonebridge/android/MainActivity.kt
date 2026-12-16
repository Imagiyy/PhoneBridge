package com.phonebridge.android

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.service.notification.NotificationListenerService
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.phonebridge_ffi.PeerInfo
import kotlin.math.min

class MainActivity : ComponentActivity() {
    private val pendingSharedUri = mutableStateOf<Uri?>(null)
    private val pendingSharedText = mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
        )
        PhoneBridgeService.start(applicationContext)
        handleIncomingShare(intent)

        setContent {
            PhoneBridgeTheme {
                PhoneBridgeApp(
                    sharedUri = pendingSharedUri.value,
                    sharedText = pendingSharedText.value,
                    onConsumeSharedUri = { pendingSharedUri.value = null },
                    onConsumeSharedText = { pendingSharedText.value = null },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIncomingShare(intent)
    }

    private fun handleIncomingShare(intent: Intent?) {
        if (intent?.action == Intent.ACTION_SEND) {
            val uri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
            } else {
                @Suppress("DEPRECATION")
                intent.getParcelableExtra(Intent.EXTRA_STREAM)
            }
            if (uri != null) {
                pendingSharedUri.value = uri
            } else {
                val txt = intent.getStringExtra(Intent.EXTRA_TEXT)
                if (!txt.isNullOrEmpty()) {
                    pendingSharedText.value = txt
                }
            }
        }
    }
}

private fun shortEndpointId(ep: String): String {
    if (ep.length <= 14) return ep
    return "${ep.take(6)}...${ep.takeLast(6)}"
}

private fun copyToClipboard(context: Context, text: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    cm.setPrimaryClip(ClipData.newPlainText("Endpoint ID", text))
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PhoneBridgeApp(
    sharedUri: Uri?,
    sharedText: String?,
    onConsumeSharedUri: () -> Unit,
    onConsumeSharedText: () -> Unit,
) {
    val context = LocalContext.current
    val state by PhoneBridgeService.uiState.collectAsState()
    var tab by remember { mutableIntStateOf(0) }
    var touchpadFullscreen by remember { mutableStateOf(false) }
    var feedback by remember { mutableStateOf("") }
    var showScanner by remember { mutableStateOf(false) }
    var showPasteDialog by remember { mutableStateOf(false) }
    var pastedQr by remember { mutableStateOf("") }
    var revokeTarget by remember { mutableStateOf<PeerInfo?>(null) }
    var cdmAssociated by remember { mutableStateOf(CdmHelper.hasAssociations(context)) }
    var notifEnabled by remember { mutableStateOf(PhoneBridgeNotificationListener.isEnabled(context)) }
    var notifPermGranted by remember {
        mutableStateOf(
            Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    var callsSmsPermGranted by remember {
        mutableStateOf(SmsContactsHelper.hasAllPermissions(context))
    }
    var mediaPermGranted by remember { mutableStateOf(hasMediaPermission(context)) }
    var btPermGranted by remember {
        mutableStateOf(RfcommTransport.hasConnectPermission(context))
    }

    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val obs = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                PhoneBridgeService.setAppForeground(true)
                cdmAssociated = CdmHelper.hasAssociations(context)
                val listenerOn = PhoneBridgeNotificationListener.isEnabled(context)
                notifEnabled = listenerOn
                notifPermGranted = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                    ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                    PackageManager.PERMISSION_GRANTED
                callsSmsPermGranted = SmsContactsHelper.hasAllPermissions(context)
                mediaPermGranted = hasMediaPermission(context)
                btPermGranted = RfcommTransport.hasConnectPermission(context)
                if (listenerOn) {
                    PhoneBridgeNotificationListener.rebind(context)
                }
                PhoneBridgeService.refreshState()
            } else if (event == Lifecycle.Event.ON_PAUSE) {
                PhoneBridgeService.setAppForeground(false)
            }
        }
        lifecycleOwner.lifecycle.addObserver(obs)
        onDispose { lifecycleOwner.lifecycle.removeObserver(obs) }
    }

    val activePeer = state.peers.firstOrNull { !it.revoked && it.active }
        ?: state.peers.firstOrNull { !it.revoked }

    if (sharedUri != null) {
        tab = 2
        val targetUri = sharedUri
        onConsumeSharedUri()
        feedback = "Sending shared file..."
        PhoneBridgeService.sendUri(context, targetUri, null) { res ->
            feedback = res.fold(
                onSuccess = { "Transfer started" },
                onFailure = { "Send failed: ${it.message}" },
            )
        }
    }

    if (sharedText != null) {
        val text = sharedText
        onConsumeSharedText()
        feedback = if (PhoneBridgeService.sendClipboardText(text)) {
            "Shared text synced to clipboard"
        } else {
            "Enable Clipboard capability first"
        }
    }

    val notifPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        notifPermGranted = granted
        feedback = if (granted) "Notification permission granted" else "Notification permission denied"
    }

    val cameraPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) showScanner = true else feedback = "Camera permission denied"
    }

    val mediaPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        mediaPermGranted = hasMediaPermission(context)
        if (granted) {
            PhoneBridgeService.scanCameraManifestNow(context)
            feedback = "Camera backup access granted"
        } else {
            feedback = "Camera permission denied — camera backup unavailable"
        }
    }

    val callsSmsPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { results ->
        val allGranted = SmsContactsHelper.hasAllPermissions(context)
        callsSmsPermGranted = allGranted
        feedback = if (allGranted) {
            PhoneBridgeService.syncContactsNow(context)
            "Contacts & SMS permissions granted"
        } else {
            val count = results.values.count { it }
            "Granted $count of ${results.size} Contacts/SMS permissions"
        }
    }

    val btPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        btPermGranted = RfcommTransport.hasConnectPermission(context)
        feedback = if (granted) "Bluetooth offline link enabled" else "Bluetooth permission denied"
    }

    val filePickerLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            feedback = "Starting transfer..."
            PhoneBridgeService.sendUri(context, uri, null) { res ->
                feedback = res.fold(
                    onSuccess = { "Transfer started" },
                    onFailure = { "Send failed: ${it.message}" },
                )
            }
        }
    }

    val cdmLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartIntentSenderForResult()
    ) {
        cdmAssociated = CdmHelper.hasAssociations(context)
        feedback = if (cdmAssociated) "Companion device linked" else "CDM cancelled"
    }

    val onRunRemoteCommand: (String) -> Unit = { cmdId ->
        PhoneBridgeService.runRemoteCommand(cmdId) { res ->
            res.fold(
                onSuccess = { feedback = "Triggered $cmdId" },
                onFailure = { feedback = "Failed: ${it.message}" },
            )
        }
    }

    Box(modifier = Modifier.fillMaxSize()) {
        Scaffold(
            containerColor = BridgePalette.Base,
        topBar = {
            Column {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = BridgePalette.Sidebar,
                        titleContentColor = BridgePalette.Ink,
                    ),
                    title = {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Box(
                                    modifier = Modifier
                                        .size(26.dp)
                                        .clip(RoundedCornerShape(7.dp))
                                        .background(BridgePalette.Accent),
                                )
                                Spacer(Modifier.width(10.dp))
                                Text(
                                    "PhoneBridge",
                                    fontWeight = FontWeight.Bold,
                                    fontSize = 18.sp,
                                    color = BridgePalette.Ink,
                                )
                            }
                            StatusPill(
                                connected = activePeer?.connected == true,
                                text = when {
                                    activePeer?.connected == true -> {
                                        val r = if (activePeer.linkKind.contains("Direct", ignoreCase = true)) {
                                            "Direct"
                                        } else {
                                            activePeer.linkKind.ifBlank { "Relay" }
                                        }
                                        "● Connected · $r"
                                    }
                                    state.online -> "● Ready"
                                    else -> "● Offline"
                                },
                            )
                        }
                    },
                )
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
            }
        },
        bottomBar = {
            Column {
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                NavigationBar(containerColor = BridgePalette.Sidebar) {
                    val items = listOf("Overview", "Activity", "Files", "Remote", "Devices")
                    items.forEachIndexed { idx, label ->
                        val selected = tab == idx
                        NavigationBarItem(
                            selected = selected,
                            onClick = { tab = idx },
                            icon = {
                                NavTabGlyph(
                                    index = idx,
                                    tint = if (selected) BridgePalette.AccentDarkInk else BridgePalette.MutedInk,
                                )
                            },
                            label = {
                                Text(
                                    label,
                                    fontSize = 11.sp,
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                )
                            },
                            colors = NavigationBarItemDefaults.colors(
                                selectedIconColor = BridgePalette.AccentDarkInk,
                                selectedTextColor = BridgePalette.AccentBright,
                                indicatorColor = BridgePalette.Accent,
                                unselectedIconColor = BridgePalette.MutedInk,
                                unselectedTextColor = BridgePalette.MutedInk,
                            ),
                        )
                    }
                }
            }
        },
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (state.findPhoneRinging) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = BridgePalette.Accent.copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, BridgePalette.Accent),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("Find My Phone is ringing", fontWeight = FontWeight.Bold, color = BridgePalette.AccentBright)
                        AccentButton("Stop") { PhoneBridgeService.stopFindPhone() }
                    }
                }
            }

            if (feedback.isNotEmpty()) {
                val isErr = feedback.contains("failed", ignoreCase = true) || feedback.contains("error", ignoreCase = true)
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = if (isErr) BridgePalette.Amber.copy(alpha = 0.16f) else BridgePalette.Accent.copy(alpha = 0.14f),
                    border = BorderStroke(
                        1.dp,
                        if (isErr) BridgePalette.Amber.copy(alpha = 0.50f) else BridgePalette.Accent.copy(alpha = 0.45f),
                    ),
                ) {
                    Text(
                        text = feedback,
                        color = if (isErr) BridgePalette.Amber else BridgePalette.AccentBright,
                        fontSize = 12.5.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    )
                }
            }

            when (tab) {
                0 -> OverviewTab(
                    state = state,
                    activePeer = activePeer,
                    cdmAssociated = cdmAssociated,
                    notifListenerEnabled = notifEnabled,
                    notifPermGranted = notifPermGranted,
                    callsSmsPermGranted = callsSmsPermGranted,
                    mediaPermGranted = mediaPermGranted,
                    btPermGranted = btPermGranted,
                    onGrantMedia = { mediaPermLauncher.launch(Manifest.permission.READ_MEDIA_IMAGES) },
                    onGrantBt = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                            btPermLauncher.launch(Manifest.permission.BLUETOOTH_CONNECT)
                        }
                    },
                    onScanQr = {
                        val hasCam = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
                        if (hasCam) showScanner = true else cameraPermLauncher.launch(Manifest.permission.CAMERA)
                    },
                    onPasteQr = { showPasteDialog = true },
                    onPing = { id ->
                        feedback = "Pinging..."
                        PhoneBridgeService.pingPeer(id) { res ->
                            feedback = res.fold(
                                onSuccess = { "Pong ${it.rttMs} ms via ${it.linkKind}" },
                                onFailure = { "Ping failed: ${it.message}" },
                            )
                        }
                    },
                    onCopyId = { ep ->
                        copyToClipboard(context, ep)
                        feedback = "Copied endpoint ID"
                    },
                    onAssociateCdm = {
                        CdmHelper.requestAssociation(
                            context = context,
                            onIntentSender = { cdmLauncher.launch(IntentSenderRequest.Builder(it).build()) },
                            onAssociated = {
                                cdmAssociated = true
                                feedback = "Companion device linked"
                            },
                            onError = { feedback = it },
                        )
                    },
                    onAllowNotifPerm = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                            notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                        }
                    },
                    onOpenNotifListener = {
                        if (notifEnabled && !state.notifListenerBound) {
                            PhoneBridgeNotificationListener.rebind(context, forceToggle = true)
                            feedback = "Rebinding notification listener (ensure Autostart is enabled on Xiaomi)"
                        } else {
                            context.startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                        }
                    },
                    onSyncClipboard = {
                        feedback = if (PhoneBridgeService.syncClipboardNow(context)) {
                            "Clipboard synced to PC"
                        } else {
                            "Nothing new to sync (or clipboard disabled)"
                        }
                    },
                    onGrantCallsSms = {
                        callsSmsPermLauncher.launch(SmsContactsHelper.REQUIRED_CALLS_SMS_PERMS)
                    },
                    onSetAudioRouting = { stream, target ->
                        PhoneBridgeService.setAudioRouting(activePeer?.endpointId, stream, target) { res ->
                            feedback = res.fold(
                                onSuccess = {
                                    val streamLabel = if (stream == "media") "Media" else "Call"
                                    val targetLabel = if (target == "laptop") "Laptop" else "Phone"
                                    "$streamLabel audio routed to $targetLabel"
                                },
                                onFailure = { it.message ?: "Failed updating audio routing" },
                            )
                        }
                    },
                )
                1 -> ActivityTab(
                    state = state,
                    onCommand = { action ->
                        PhoneBridgeService.sendMediaCommand(null, action) { res ->
                            res.onFailure { feedback = "Media error: ${it.message}" }
                        }
                    },
                )
                2 -> FilesTab(
                    state = state,
                    activePeer = activePeer,
                    onPickFile = { filePickerLauncher.launch(arrayOf("*/*")) },
                    onEnableFileTransfer = { id ->
                        PhoneBridgeService.setCapability(id, "file_transfer", true) { res ->
                            res.fold(
                                onSuccess = { feedback = "Enabled File transfer" },
                                onFailure = { feedback = "Failed: ${it.message}" },
                            )
                        }
                    },
                )
                3 -> RemoteTab(
                    state = state,
                    activePeer = activePeer,
                    onEnableInput = { id ->
                        PhoneBridgeService.setCapability(id, "remote_input", true) { res ->
                            res.onFailure { feedback = "Failed: ${it.message}" }
                        }
                    },
                    onEnableCommands = { id ->
                        PhoneBridgeService.setCapability(id, "remote_commands", true) { res ->
                            res.onFailure { feedback = "Failed: ${it.message}" }
                        }
                    },
                    onRunCommand = onRunRemoteCommand,
                    onExpandTouchpad = { touchpadFullscreen = true },
                )
                4 -> DevicesTab(
                    state = state,
                    onScanQr = {
                        val hasCam = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
                        if (hasCam) showScanner = true else cameraPermLauncher.launch(Manifest.permission.CAMERA)
                    },
                    onPasteQr = { showPasteDialog = true },
                    onPing = { id ->
                        feedback = "Pinging..."
                        PhoneBridgeService.pingPeer(id) { res ->
                            feedback = res.fold(
                                onSuccess = { "Pong ${it.rttMs} ms via ${it.linkKind}" },
                                onFailure = { "Ping failed: ${it.message}" },
                            )
                        }
                    },
                    onRevoke = { peer -> revokeTarget = peer },
                    onSetActive = { peer ->
                        feedback = "Switching to ${peer.name}..."
                        PhoneBridgeService.setActivePeer(peer.endpointId) { res ->
                            feedback = res.fold(
                                onSuccess = { "Active PC set to ${peer.name}" },
                                onFailure = { "Switch failed: ${it.message}" },
                            )
                        }
                    },
                    onToggleCap = { id, cap, enabled ->
                        PhoneBridgeService.setCapability(id, cap, enabled) { res ->
                            res.onFailure { feedback = "Failed: ${it.message}" }
                        }
                    },
                    onSyncContacts = {
                        feedback = "Syncing contacts to PC..."
                        PhoneBridgeService.syncContactsNow(context) { res ->
                            feedback = res.fold(
                                onSuccess = { n -> "Synced $n contacts to PC" },
                                onFailure = { "Contact sync failed: ${it.message}" },
                            )
                        }
                    },
                )
            }
        }
        }

        if (touchpadFullscreen) {
            TouchpadFullscreenOverlay(
                state = state,
                activePeer = activePeer,
                onEnableInput = { id ->
                    PhoneBridgeService.setCapability(id, "remote_input", true) { res ->
                        res.onFailure { feedback = "Failed: ${it.message}" }
                    }
                },
                onRunCommand = onRunRemoteCommand,
                onMinimize = { touchpadFullscreen = false },
            )
        }
    }

    if (revokeTarget != null) {
        val target = revokeTarget!!
        AlertDialog(
            containerColor = BridgePalette.Card,
            titleContentColor = BridgePalette.Ink,
            textContentColor = BridgePalette.MutedInk,
            onDismissRequest = { revokeTarget = null },
            title = { Text("Revoke ${target.name}?", fontWeight = FontWeight.Bold) },
            text = { Text("This closes the session and requires scanning a new QR code to reconnect.") },
            confirmButton = {
                TextButton(onClick = {
                    val id = target.endpointId
                    revokeTarget = null
                    PhoneBridgeService.revokePeer(id) { res ->
                        feedback = res.fold(
                            onSuccess = { "Revoked ${target.name}" },
                            onFailure = { "Revoke failed: ${it.message}" },
                        )
                    }
                }) { Text("Revoke", color = BridgePalette.Danger, fontWeight = FontWeight.Bold) }
            },
            dismissButton = {
                TextButton(onClick = { revokeTarget = null }) {
                    Text("Cancel", color = BridgePalette.Ink)
                }
            },
        )
    }

    if (showScanner) {
        AlertDialog(
            containerColor = BridgePalette.Card,
            titleContentColor = BridgePalette.Ink,
            textContentColor = BridgePalette.Ink,
            onDismissRequest = { showScanner = false },
            title = { Text("Pair a new PC", fontWeight = FontWeight.Bold) },
            text = {
                QrScannerPreview { raw ->
                    showScanner = false
                    feedback = "Pairing..."
                    PhoneBridgeService.pairWithQr(raw) { res ->
                        feedback = res.fold(
                            onSuccess = { "Paired with ${it.name}" },
                            onFailure = { "Pairing failed: ${it.message}" },
                        )
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { showScanner = false }) {
                    Text("Cancel", color = BridgePalette.AccentBright)
                }
            },
        )
    }

    if (showPasteDialog) {
        AlertDialog(
            containerColor = BridgePalette.Card,
            titleContentColor = BridgePalette.Ink,
            textContentColor = BridgePalette.Ink,
            onDismissRequest = { showPasteDialog = false },
            title = { Text("Paste QR JSON", fontWeight = FontWeight.Bold) },
            text = {
                OutlinedTextField(
                    value = pastedQr,
                    onValueChange = { pastedQr = it },
                    label = { Text("QR payload") },
                    maxLines = 5,
                    colors = bridgeTextFieldColors(),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    val raw = pastedQr.trim()
                    showPasteDialog = false
                    feedback = "Pairing..."
                    PhoneBridgeService.pairWithQr(raw) { res ->
                        feedback = res.fold(
                            onSuccess = { "Paired with ${it.name}" },
                            onFailure = { "Pairing failed: ${it.message}" },
                        )
                    }
                }) { Text("Pair", color = BridgePalette.AccentBright, fontWeight = FontWeight.Bold) }
            },
            dismissButton = {
                TextButton(onClick = { showPasteDialog = false }) {
                    Text("Cancel", color = BridgePalette.MutedInk)
                }
            },
        )
    }
}

@Composable
private fun NavTabGlyph(index: Int, tint: Color) {
    Canvas(modifier = Modifier.size(18.dp)) {
        val sw = 1.8.dp.toPx()
        val stroke = Stroke(width = sw, cap = StrokeCap.Round, join = StrokeJoin.Round)
        val w = size.width
        val h = size.height
        when (index) {
            0 -> { // Overview: house
                val p = Path().apply {
                    moveTo(w * 0.14f, h * 0.48f)
                    lineTo(w * 0.50f, h * 0.14f)
                    lineTo(w * 0.86f, h * 0.48f)
                    lineTo(w * 0.86f, h * 0.86f)
                    lineTo(w * 0.14f, h * 0.86f)
                    close()
                }
                drawPath(p, color = tint, style = stroke)
            }
            1 -> { // Activity: bell
                val p = Path().apply {
                    moveTo(w * 0.24f, h * 0.72f)
                    lineTo(w * 0.24f, h * 0.45f)
                    quadraticTo(w * 0.24f, h * 0.16f, w * 0.50f, h * 0.16f)
                    quadraticTo(w * 0.76f, h * 0.16f, w * 0.76f, h * 0.45f)
                    lineTo(w * 0.76f, h * 0.72f)
                    lineTo(w * 0.86f, h * 0.72f)
                    lineTo(w * 0.14f, h * 0.72f)
                    close()
                }
                drawPath(p, color = tint, style = stroke)
                drawLine(tint, Offset(w * 0.42f, h * 0.86f), Offset(w * 0.58f, h * 0.86f), sw, StrokeCap.Round)
            }
            2 -> { // Files: folder
                val p = Path().apply {
                    moveTo(w * 0.12f, h * 0.22f)
                    lineTo(w * 0.44f, h * 0.22f)
                    lineTo(w * 0.54f, h * 0.34f)
                    lineTo(w * 0.88f, h * 0.34f)
                    lineTo(w * 0.88f, h * 0.82f)
                    lineTo(w * 0.12f, h * 0.82f)
                    close()
                }
                drawPath(p, color = tint, style = stroke)
            }
            3 -> { // Remote: touchpad card
                drawRoundRect(
                    color = tint,
                    topLeft = Offset(w * 0.12f, h * 0.18f),
                    size = Size(w * 0.76f, h * 0.64f),
                    cornerRadius = CornerRadius(3.dp.toPx(), 3.dp.toPx()),
                    style = stroke,
                )
                drawLine(tint, Offset(w * 0.14f, h * 0.64f), Offset(w * 0.86f, h * 0.64f), sw * 0.85f)
                drawLine(tint, Offset(w * 0.50f, h * 0.64f), Offset(w * 0.50f, h * 0.80f), sw * 0.85f)
            }
            else -> { // Devices: phone + screen notch
                drawRoundRect(
                    color = tint,
                    topLeft = Offset(w * 0.26f, h * 0.12f),
                    size = Size(w * 0.48f, h * 0.76f),
                    cornerRadius = CornerRadius(3.dp.toPx(), 3.dp.toPx()),
                    style = stroke,
                )
                drawLine(tint, Offset(w * 0.43f, h * 0.74f), Offset(w * 0.57f, h * 0.74f), sw, StrokeCap.Round)
            }
        }
    }
}

@Composable
private fun BridgeCard(
    modifier: Modifier = Modifier,
    padding: PaddingValues = PaddingValues(16.dp),
    content: @Composable () -> Unit,
) {
    Card(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(12.dp),
        colors = CardDefaults.cardColors(containerColor = BridgePalette.Card, contentColor = BridgePalette.Ink),
        border = BorderStroke(1.dp, BridgePalette.CardBorder),
    ) {
        Column(modifier = Modifier.fillMaxWidth().padding(padding)) {
            content()
        }
    }
}

@Composable
private fun MicroHeader(text: String) {
    Text(
        text = text.uppercase(),
        fontSize = 11.sp,
        fontWeight = FontWeight.Bold,
        letterSpacing = 0.8.sp,
        color = BridgePalette.MutedInk,
    )
}

@Composable
private fun StatusPill(connected: Boolean, text: String) {
    val bg = if (connected) BridgePalette.Accent.copy(alpha = 0.16f) else BridgePalette.ButtonBg
    val border = if (connected) BridgePalette.Accent.copy(alpha = 0.52f) else BridgePalette.ButtonBorder
    val fg = if (connected) BridgePalette.AccentBright else BridgePalette.BodyInk
    Surface(
        shape = RoundedCornerShape(999.dp),
        color = bg,
        border = BorderStroke(1.dp, border),
    ) {
        Text(
            text = text,
            color = fg,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
        )
    }
}

@Composable
private fun SubtleButton(
    text: String,
    enabled: Boolean = true,
    horizontalPadding: Dp = 14.dp,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    OutlinedButton(
        modifier = modifier.defaultMinSize(minHeight = 36.dp),
        enabled = enabled,
        onClick = onClick,
        shape = RoundedCornerShape(8.dp),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = BridgePalette.ButtonBg,
            contentColor = BridgePalette.Ink,
            disabledContainerColor = BridgePalette.DisabledBg,
            disabledContentColor = BridgePalette.DisabledInk,
        ),
        border = BorderStroke(1.dp, if (enabled) BridgePalette.ButtonBorder else BridgePalette.DisabledBorder),
        contentPadding = PaddingValues(horizontal = horizontalPadding, vertical = 8.dp),
    ) {
        Text(
            text = text,
            fontSize = 12.5.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun AccentButton(
    text: String,
    enabled: Boolean = true,
    horizontalPadding: Dp = 14.dp,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Button(
        modifier = modifier.defaultMinSize(minHeight = 36.dp),
        enabled = enabled,
        onClick = onClick,
        shape = RoundedCornerShape(8.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = BridgePalette.Accent,
            contentColor = BridgePalette.AccentDarkInk,
            disabledContainerColor = BridgePalette.DisabledBg,
            disabledContentColor = BridgePalette.DisabledInk,
        ),
        contentPadding = PaddingValues(horizontal = horizontalPadding, vertical = 8.dp),
    ) {
        Text(
            text = text,
            fontSize = 12.5.sp,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun BatteryRing(level: Int, charging: Boolean) {
    val pct = if (level in 0..100) level else null
    Box(
        modifier = Modifier.size(82.dp),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxSize().padding(4.dp)) {
            val stroke = Stroke(width = 7.dp.toPx(), cap = StrokeCap.Round)
            drawArc(
                color = BridgePalette.Track,
                startAngle = 0f,
                sweepAngle = 360f,
                useCenter = false,
                style = stroke,
            )
            if (pct != null && pct > 0) {
                drawArc(
                    color = BridgePalette.Accent,
                    startAngle = -90f,
                    sweepAngle = 360f * (pct / 100f),
                    useCenter = false,
                    style = stroke,
                )
            }
        }
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                text = if (pct != null) "$pct%" else "—%",
                fontSize = 16.sp,
                fontWeight = FontWeight.Bold,
                color = BridgePalette.Ink,
            )
            Text(
                text = when {
                    pct == null -> "Unknown"
                    charging -> "Charging"
                    else -> "On battery"
                },
                fontSize = 9.5.sp,
                color = BridgePalette.MutedInk,
            )
        }
    }
}

@Composable
private fun OverviewTab(
    state: BridgeUiState,
    activePeer: PeerInfo?,
    cdmAssociated: Boolean,
    notifListenerEnabled: Boolean,
    notifPermGranted: Boolean,
    callsSmsPermGranted: Boolean,
    mediaPermGranted: Boolean,
    btPermGranted: Boolean,
    onGrantMedia: () -> Unit,
    onGrantBt: () -> Unit,
    onScanQr: () -> Unit,
    onPasteQr: () -> Unit,
    onPing: (String) -> Unit,
    onCopyId: (String) -> Unit,
    onAssociateCdm: () -> Unit,
    onAllowNotifPerm: () -> Unit,
    onOpenNotifListener: () -> Unit,
    onSyncClipboard: () -> Unit,
    onGrantCallsSms: () -> Unit,
    onSetAudioRouting: (String, String) -> Unit,
) {
    LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            BridgeCard {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    BatteryRing(state.batteryLevel, state.batteryCharging)
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = activePeer?.name ?: "No paired computer",
                            fontSize = 17.sp,
                            fontWeight = FontWeight.Bold,
                            color = BridgePalette.Ink,
                        )
                        Spacer(Modifier.height(2.dp))
                        Text(
                            text = when {
                                activePeer == null -> "Scan the QR code in PhoneBridge Desktop"
                                activePeer.connected -> {
                                    val label = if (activePeer.linkKind == "BluetoothRfcomm") {
                                        "Bluetooth RFCOMM"
                                    } else {
                                        activePeer.linkKind
                                    }
                                    "Connected via $label"
                                }
                                else -> "Offline · waiting for peer"
                            },
                            fontSize = 12.5.sp,
                            color = BridgePalette.MutedInk,
                        )
                        Spacer(Modifier.height(10.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            AccentButton("+ Pair QR", onClick = onScanQr)
                            if (activePeer != null) {
                                SubtleButton("Ping") { onPing(activePeer.endpointId) }
                                SubtleButton("Sync clip", onClick = onSyncClipboard)
                            } else {
                                SubtleButton("Paste", onClick = onPasteQr)
                            }
                        }
                    }
                }
            }
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Max),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(modifier = Modifier.weight(1f).fillMaxHeight()) {
                    BridgeCard(modifier = Modifier.fillMaxHeight()) {
                        MicroHeader("ROUTE")
                        Spacer(Modifier.height(6.dp))
                        Text(
                            text = when {
                                activePeer?.connected != true -> "Offline"
                                activePeer.linkKind.contains("Direct", ignoreCase = true) -> "Direct"
                                activePeer.linkKind == "BluetoothRfcomm" -> "Bluetooth"
                                else -> activePeer.linkKind.ifBlank { "Relay" }
                            },
                            fontSize = 20.sp,
                            fontWeight = FontWeight.Bold,
                            color = BridgePalette.Ink,
                        )
                        Spacer(Modifier.height(4.dp))
                        Text(
                            text = when {
                                activePeer?.connected != true -> "No active link"
                                activePeer.linkKind == "BluetoothRfcomm" -> "Offline Noise_IK"
                                else -> "Peer-to-peer"
                            },
                            fontSize = 12.sp,
                            color = BridgePalette.MutedInk,
                        )
                    }
                }
                Box(modifier = Modifier.weight(1f).fillMaxHeight()) {
                    BridgeCard(modifier = Modifier.fillMaxHeight()) {
                        MicroHeader("ENDPOINT ID")
                        Spacer(Modifier.height(6.dp))
                        val shownId = state.endpointId.ifEmpty { "—" }
                        Text(
                            text = shortEndpointId(shownId),
                            fontSize = 14.sp,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.Bold,
                            color = BridgePalette.Ink,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Spacer(Modifier.height(8.dp))
                        SubtleButton("Copy ID", enabled = state.endpointId.isNotEmpty(), horizontalPadding = 12.dp) {
                            onCopyId(state.endpointId)
                        }
                    }
                }
            }
        }

        item {
            BridgeCard(padding = PaddingValues(0.dp)) {
                Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp)) {
                    MicroHeader("BLUETOOTH AUDIO ROUTING")
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = if (state.btAudioConnected) {
                            "Bluetooth ready · Media: ${if (state.btA2dpConnected) "Laptop" else "Phone"} · Calls: ${state.callAudioTarget.replaceFirstChar { it.uppercase() }}"
                        } else {
                            "Defaults: Media -> ${state.mediaAudioTarget.replaceFirstChar { it.uppercase() }}, Calls -> ${state.callAudioTarget.replaceFirstChar { it.uppercase() }}"
                        },
                        fontSize = 12.sp,
                        color = BridgePalette.MutedInk,
                    )
                }
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                AudioRouteRow(
                    title = "Media audio",
                    subtitle = "Music, videos & app audio",
                    selectedTarget = state.mediaAudioTarget,
                    enabled = activePeer?.connected == true,
                    onSelect = { onSetAudioRouting("media", it) },
                )
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                AudioRouteRow(
                    title = "Call audio",
                    subtitle = "Voice calls via HFP",
                    selectedTarget = state.callAudioTarget,
                    enabled = activePeer?.connected == true,
                    onSelect = { onSetAudioRouting("call", it) },
                )
            }
        }

        item {
            BridgeCard(padding = PaddingValues(0.dp)) {
                Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp)) {
                    MicroHeader("ANDROID PERMISSIONS")
                }
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                PermissionRow(
                    title = "Notification listener",
                    subtitle = when {
                        notifListenerEnabled && state.notifListenerBound -> "Active · mirroring alerts & phone media"
                        notifListenerEnabled -> "Enabled, not bound by system · tap Rebind (allow Autostart)"
                        else -> "Needed for notification & media sync"
                    },
                    actionLabel = when {
                        notifListenerEnabled && state.notifListenerBound -> "Active"
                        notifListenerEnabled -> "Rebind"
                        else -> "Enable"
                    },
                    onAction = onOpenNotifListener,
                )
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                PermissionRow(
                    title = "Companion device (CDM)",
                    subtitle = if (cdmAssociated) "Associated · background exempt" else "Recommended for Android 15+",
                    actionLabel = if (cdmAssociated) "Linked" else "Associate",
                    enabled = !cdmAssociated,
                    onAction = onAssociateCdm,
                )
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                    PermissionRow(
                        title = "Post notifications",
                        subtitle = if (notifPermGranted) "Granted · alerts enabled" else "Required for foreground service & alerts",
                        actionLabel = if (notifPermGranted) "Granted" else "Grant",
                        enabled = !notifPermGranted,
                        onAction = onAllowNotifPerm,
                    )
                }
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                PermissionRow(
                    title = "Contacts & SMS permissions",
                    subtitle = if (callsSmsPermGranted) "Granted · caller ID & standard SMS enabled" else "Needed for caller names & SMS sync",
                    actionLabel = if (callsSmsPermGranted) "Granted" else "Grant",
                    enabled = !callsSmsPermGranted,
                    onAction = onGrantCallsSms,
                )
                HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                PermissionRow(
                    title = "Camera backup access",
                    subtitle = if (mediaPermGranted) "Granted · DCIM photos back up to PC" else "Needed to back up camera photos",
                    actionLabel = if (mediaPermGranted) "Granted" else "Grant",
                    enabled = !mediaPermGranted,
                    onAction = onGrantMedia,
                )
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                    PermissionRow(
                        title = "Bluetooth offline link",
                        subtitle = if (btPermGranted) "Granted · RFCOMM fallback active when offline" else "Needed for offline Bluetooth RFCOMM sync",
                        actionLabel = if (btPermGranted) "Granted" else "Grant",
                        enabled = !btPermGranted,
                        onAction = onGrantBt,
                    )
                }
            }
        }
    }
}

@Composable
private fun AudioRouteRow(
    title: String,
    subtitle: String,
    selectedTarget: String,
    enabled: Boolean,
    onSelect: (String) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = BridgePalette.Ink)
            Text(subtitle, fontSize = 12.5.sp, color = BridgePalette.MutedInk)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            if (selectedTarget != "laptop") {
                AccentButton("Phone", enabled = enabled, horizontalPadding = 10.dp, modifier = Modifier.width(84.dp)) {
                    onSelect("phone")
                }
                SubtleButton("Laptop", enabled = enabled, horizontalPadding = 10.dp, modifier = Modifier.width(84.dp)) {
                    onSelect("laptop")
                }
            } else {
                SubtleButton("Phone", enabled = enabled, horizontalPadding = 10.dp, modifier = Modifier.width(84.dp)) {
                    onSelect("phone")
                }
                AccentButton("Laptop", enabled = enabled, horizontalPadding = 10.dp, modifier = Modifier.width(84.dp)) {
                    onSelect("laptop")
                }
            }
        }
    }
}

private fun hasMediaPermission(context: Context): Boolean {
    if (ContextCompat.checkSelfPermission(context, Manifest.permission.READ_MEDIA_IMAGES) ==
        PackageManager.PERMISSION_GRANTED
    ) {
        return true
    }
    return Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
        ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
        ) == PackageManager.PERMISSION_GRANTED
}

@Composable
private fun PermissionRow(
    title: String,
    subtitle: String,
    actionLabel: String,
    enabled: Boolean = true,
    onAction: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = BridgePalette.Ink)
            Text(subtitle, fontSize = 12.5.sp, color = BridgePalette.MutedInk)
        }
        if (!enabled) {
            StatusPill(connected = true, text = actionLabel)
        } else {
            SubtleButton(actionLabel, enabled = true, onClick = onAction)
        }
    }
}

@Composable
private fun ActivityTab(state: BridgeUiState, onCommand: (String) -> Unit) {
    val media = state.desktopMedia
    LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            BridgeCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(54.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(BridgePalette.ArtBg),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text("♫", color = BridgePalette.AccentBright, fontSize = 20.sp, fontWeight = FontWeight.Bold)
                    }
                    Column(modifier = Modifier.weight(1f)) {
                        MicroHeader("DESKTOP MEDIA")
                        Spacer(Modifier.height(2.dp))
                        Text(
                            text = media?.title?.ifBlank { null } ?: "Nothing playing on desktop",
                            fontSize = 15.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = BridgePalette.Ink,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = media?.artist?.ifBlank { null } ?: media?.playerName?.ifBlank { null } ?: "MPRIS idle",
                            fontSize = 12.5.sp,
                            color = BridgePalette.MutedInk,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                Spacer(Modifier.height(10.dp))
                LinearProgressIndicator(
                    progress = { if (media?.playing == true) 0.45f else 0.0f },
                    modifier = Modifier.fillMaxWidth().height(5.dp).clip(RoundedCornerShape(999.dp)),
                    color = BridgePalette.Accent,
                    trackColor = BridgePalette.Track,
                )
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    SubtleButton("Prev", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { onCommand("previous") }
                    AccentButton(
                        text = if (media?.playing == true) "Pause" else "Play",
                        horizontalPadding = 6.dp,
                        modifier = Modifier.weight(1f),
                    ) {
                        onCommand("play_pause")
                    }
                    SubtleButton("Next", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { onCommand("next") }
                    SubtleButton("Stop", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { onCommand("stop") }
                }
            }
        }

        item {
            val pm = state.phoneMedia
            BridgeCard {
                MicroHeader("PHONE MEDIA (MIRRORED TO PC)")
                Spacer(Modifier.height(4.dp))
                Text(
                    text = pm?.title?.ifBlank { null } ?: "Nothing playing on phone",
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = BridgePalette.Ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = if (pm != null) {
                        val stLabel = if (pm.playing) "Playing" else "Paused"
                        "${pm.artist.ifBlank { pm.playerName }} · $stLabel"
                    } else {
                        "Grant Notification listener so phone media shows up here and on PC"
                    },
                    fontSize = 12.5.sp,
                    color = BridgePalette.MutedInk,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        item {
            MicroHeader("SYNCED NOTIFICATIONS")
        }

        if (state.recentNotifications.isEmpty()) {
            item {
                BridgeCard {
                    Text(
                        "No notifications mirrored yet. New alerts will appear here and on your PC.",
                        fontSize = 12.5.sp,
                        color = BridgePalette.MutedInk,
                    )
                }
            }
        } else {
            item {
                BridgeCard(padding = PaddingValues(0.dp)) {
                    state.recentNotifications.take(10).forEachIndexed { idx, n ->
                        if (idx > 0) HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                            Text(
                                text = if (n.title.isNotBlank()) "${n.appName} · ${n.title}" else n.appName,
                                fontSize = 13.5.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = BridgePalette.Ink,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (n.text.isNotBlank()) {
                                Text(
                                    text = n.text,
                                    fontSize = 12.sp,
                                    color = BridgePalette.BodyInk,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun FilesTab(
    state: BridgeUiState,
    activePeer: PeerInfo?,
    onPickFile: () -> Unit,
    onEnableFileTransfer: (String) -> Unit,
) {
    LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (activePeer != null && !activePeer.capabilities.fileTransfer) {
            item {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = BridgePalette.Amber.copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, BridgePalette.Amber.copy(alpha = 0.35f)),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "File transfer is off for ${activePeer.name}.",
                            color = BridgePalette.Amber,
                            fontSize = 12.5.sp,
                            modifier = Modifier.weight(1f).padding(end = 12.dp),
                        )
                        SubtleButton("Enable") { onEnableFileTransfer(activePeer.endpointId) }
                    }
                }
            }
        }

        item {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(BridgePalette.Recessed)
                    .border(1.dp, BridgePalette.ButtonBorder, RoundedCornerShape(12.dp))
                    .padding(horizontal = 20.dp, vertical = 24.dp),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(
                        text = if (activePeer != null) "Send files to ${activePeer.name}" else "Send files to paired PC",
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = BridgePalette.Ink,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = "Resumable chunks · BLAKE3 verified",
                        fontSize = 12.sp,
                        color = BridgePalette.MutedInk,
                    )
                    Spacer(Modifier.height(14.dp))
                    AccentButton("Choose file", onClick = onPickFile)
                }
            }
        }

        item {
            BridgeCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        MicroHeader("RECEIVED FILES GO TO")
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "Downloads/PhoneBridge",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 13.sp,
                            color = BridgePalette.Ink,
                        )
                    }
                    StatusPill(connected = true, text = "BLAKE3 verified")
                }
            }
        }

        item {
            MicroHeader("TRANSFERS")
        }

        if (state.transfers.isEmpty()) {
            item {
                BridgeCard {
                    Text("No transfers yet.", fontSize = 13.sp, color = BridgePalette.MutedInk)
                }
            }
        } else {
            item {
                BridgeCard {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        state.transfers.sortedByDescending { it.transferId }.take(12).forEach { t ->
                            val total = t.totalBytes.toLong().coerceAtLeast(1L)
                            val done = t.bytesDone.toLong().coerceIn(0L, total)
                            val pct = min(100, ((done * 100L) / total).toInt())
                            val sending = t.direction == "send"
                            val statusText = when (t.state) {
                                "completed" -> if (sending) "Sent · verified" else "Received · verified"
                                "failed", "rejected" -> t.error ?: t.state
                                else -> "${if (sending) "Sending" else "Receiving"} · $pct%"
                            }
                            val statusColor = when (t.state) {
                                "completed" -> BridgePalette.Accent
                                "failed", "rejected" -> BridgePalette.Danger
                                else -> BridgePalette.MutedInk
                            }
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Text(
                                        t.fileName,
                                        fontWeight = FontWeight.SemiBold,
                                        fontSize = 13.5.sp,
                                        color = BridgePalette.Ink,
                                        modifier = Modifier.weight(1f).padding(end = 12.dp),
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(statusText, fontSize = 12.sp, color = statusColor, fontWeight = FontWeight.SemiBold)
                                }
                                LinearProgressIndicator(
                                    progress = {
                                        if (t.state == "completed") 1f
                                        else (done.toFloat() / total.toFloat()).coerceIn(0f, 1f)
                                    },
                                    modifier = Modifier.fillMaxWidth().height(5.dp).clip(RoundedCornerShape(999.dp)),
                                    color = BridgePalette.Accent,
                                    trackColor = BridgePalette.Track,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TouchpadSurface(
    modifier: Modifier,
    onActiveFingersChange: (Int) -> Unit,
    onGestureNote: (String) -> Unit,
) {
    val hostView = LocalView.current
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(12.dp))
            .background(BridgePalette.Recessed)
            .border(1.dp, BridgePalette.ButtonBorder, RoundedCornerShape(12.dp))
            .pointerInput(Unit) {
                awaitEachGesture {
                    hostView.parent?.requestDisallowInterceptTouchEvent(true)
                    val firstDown = awaitFirstDown(requireUnconsumed = false)
                    firstDown.consume()
                    val startTime = System.currentTimeMillis()
                    var maxPointers = 1
                    onActiveFingersChange(1)
                    var totalMotion = 0.0
                    var swipeDx = 0.0
                    var swipeDy = 0.0
                    var swipeFired = false
                    try {
                        while (true) {
                            val event = awaitPointerEvent()
                            val pressed = event.changes.filter { it.pressed }
                            if (pressed.isEmpty()) break
                            onActiveFingersChange(pressed.size)
                            if (pressed.size > maxPointers) maxPointers = pressed.size
                            var meanDx = 0.0
                            var meanDy = 0.0
                            pressed.forEach {
                                val c = it.positionChange()
                                meanDx += c.x
                                meanDy += c.y
                                it.consume()
                            }
                            meanDx /= pressed.size
                            meanDy /= pressed.size
                            val stepDist = kotlin.math.hypot(meanDx, meanDy)
                            if (stepDist > 0.2) {
                                totalMotion += stepDist
                                when {
                                    maxPointers >= 3 -> {
                                        swipeDx += meanDx
                                        swipeDy += meanDy
                                        if (!swipeFired && kotlin.math.hypot(swipeDx, swipeDy) >= 55.0) {
                                            swipeFired = true
                                            onGestureNote(
                                                if (kotlin.math.abs(swipeDx) >= kotlin.math.abs(swipeDy)) {
                                                    if (swipeDx < 0) "3-finger swipe Left → Next workspace" else "3-finger swipe Right → Prev workspace"
                                                } else {
                                                    if (swipeDy < 0) "3-finger swipe Up → Window switcher" else "3-finger swipe Down → Launcher"
                                                },
                                            )
                                            PhoneBridgeService.sendSwipeThree(swipeDx, swipeDy)
                                        }
                                    }
                                    maxPointers == 2 -> {
                                        if (kotlin.math.abs(meanDy) >= kotlin.math.abs(meanDx)) {
                                            PhoneBridgeService.sendPointerScroll(true, -meanDy * 0.9)
                                        } else {
                                            PhoneBridgeService.sendPointerScroll(false, -meanDx * 0.9)
                                        }
                                    }
                                    totalMotion >= 4.0 -> {
                                        PhoneBridgeService.sendPointerMove(meanDx * 1.65, meanDy * 1.65)
                                    }
                                }
                            }
                        }
                        val elapsed = System.currentTimeMillis() - startTime
                        if (totalMotion < 14.0 && elapsed < 280L) {
                            val btn = when {
                                maxPointers >= 3 -> 274u
                                maxPointers == 2 -> 273u
                                else -> 272u
                            }
                            PhoneBridgeService.sendPointerButton(btn, true)
                            PhoneBridgeService.sendPointerButton(btn, false)
                        }
                    } finally {
                        onActiveFingersChange(0)
                        hostView.parent?.requestDisallowInterceptTouchEvent(false)
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("1-finger move · 2-finger scroll · 3-finger swipe", color = BridgePalette.Ink, fontSize = 12.5.sp, fontWeight = FontWeight.Medium)
            Text("3-finger L/R = workspace · U/D = switcher/launcher", color = BridgePalette.MutedInk, fontSize = 11.sp)
        }
    }
}

@Composable
private fun TouchpadControls(onRunCommand: (String) -> Unit) {
    val tapMouse: (UInt) -> Unit = { btn ->
        PhoneBridgeService.sendPointerButton(btn, true)
        PhoneBridgeService.sendPointerButton(btn, false)
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        SubtleButton("Left", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapMouse(272u) }
        SubtleButton("Mid", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapMouse(274u) }
        SubtleButton("Right", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapMouse(273u) }
        SubtleButton("▲", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { PhoneBridgeService.sendPointerScroll(true, -15.0) }
        SubtleButton("▼", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { PhoneBridgeService.sendPointerScroll(true, 15.0) }
    }
    Spacer(Modifier.height(8.dp))
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        SubtleButton("◀ WS", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { PhoneBridgeService.sendSwipeThree(120.0, 0.0) }
        SubtleButton("WS ▶", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { PhoneBridgeService.sendSwipeThree(-120.0, 0.0) }
        SubtleButton("Switch", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { PhoneBridgeService.sendSwipeThree(0.0, -120.0) }
        SubtleButton("Launch", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { PhoneBridgeService.sendSwipeThree(0.0, 120.0) }
    }
    Spacer(Modifier.height(8.dp))
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        SubtleButton("Full", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { onRunCommand("window_fullscreen") }
        SubtleButton("Max", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { onRunCommand("window_maximize") }
        SubtleButton("Min", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { onRunCommand("window_minimize") }
        SubtleButton("Restore", horizontalPadding = 4.dp, modifier = Modifier.weight(1f)) { onRunCommand("window_restore_minimized") }
    }
}

@Composable
private fun TouchpadFullscreenOverlay(
    state: BridgeUiState,
    activePeer: PeerInfo?,
    onEnableInput: (String) -> Unit,
    onRunCommand: (String) -> Unit,
    onMinimize: () -> Unit,
) {
    var activeFingers by remember { mutableIntStateOf(0) }
    var gestureNote by remember { mutableStateOf("") }

    BackHandler { onMinimize() }

    Surface(
        modifier = Modifier.fillMaxSize(),
        color = BridgePalette.Base,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                MicroHeader(
                    if (activeFingers > 0) {
                        "TOUCHPAD · $activeFingers FINGER${if (activeFingers > 1) "S" else ""}"
                    } else {
                        "TOUCHPAD · FULLSCREEN"
                    },
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SubtleButton("Release", horizontalPadding = 10.dp) { PhoneBridgeService.releaseAllInput() }
                    AccentButton("Minimize", horizontalPadding = 12.dp) { onMinimize() }
                }
            }

            if (activePeer != null && !activePeer.capabilities.remoteInput) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = BridgePalette.Amber.copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, BridgePalette.Amber.copy(alpha = 0.35f)),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "Remote input is off for ${activePeer.name}.",
                            color = BridgePalette.Amber,
                            fontSize = 12.sp,
                            modifier = Modifier.weight(1f).padding(end = 12.dp),
                        )
                        SubtleButton("Enable", horizontalPadding = 10.dp) { onEnableInput(activePeer.endpointId) }
                    }
                }
            }

            if (gestureNote.isNotEmpty() || state.lastCommandFeedback.isNotEmpty()) {
                val msg = state.lastCommandFeedback.ifEmpty { gestureNote }
                val isErr = msg.startsWith("Rejected:")
                Text(
                    text = msg,
                    color = if (isErr) BridgePalette.Amber else BridgePalette.AccentBright,
                    fontSize = 11.5.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            TouchpadSurface(
                modifier = Modifier.fillMaxWidth().weight(1f),
                onActiveFingersChange = { activeFingers = it },
                onGestureNote = { gestureNote = it },
            )

            TouchpadControls(onRunCommand = onRunCommand)
        }
    }
}

@Composable
private fun RemoteTab(
    state: BridgeUiState,
    activePeer: PeerInfo?,
    onEnableInput: (String) -> Unit,
    onEnableCommands: (String) -> Unit,
    onRunCommand: (String) -> Unit,
    onExpandTouchpad: () -> Unit,
) {
    var typedText by remember { mutableStateOf("") }
    var activeFingers by remember { mutableIntStateOf(0) }
    var gestureNote by remember { mutableStateOf("") }

    DisposableEffect(Unit) {
        onDispose { PhoneBridgeService.releaseAllInput() }
    }

    LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (activePeer != null && !activePeer.capabilities.remoteInput) {
            item {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = BridgePalette.Amber.copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, BridgePalette.Amber.copy(alpha = 0.35f)),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "Remote input is off for ${activePeer.name}.",
                            color = BridgePalette.Amber,
                            fontSize = 12.5.sp,
                            modifier = Modifier.weight(1f).padding(end = 12.dp),
                        )
                        SubtleButton("Enable") { onEnableInput(activePeer.endpointId) }
                    }
                }
            }
        }

        if (state.lastCommandFeedback.isNotEmpty()) {
            item {
                val isErr = state.lastCommandFeedback.startsWith("Rejected:")
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = (if (isErr) BridgePalette.Amber else BridgePalette.Accent).copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, (if (isErr) BridgePalette.Amber else BridgePalette.Accent).copy(alpha = 0.35f)),
                ) {
                    Text(
                        text = state.lastCommandFeedback,
                        color = if (isErr) BridgePalette.Amber else BridgePalette.AccentBright,
                        fontSize = 12.5.sp,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    )
                }
            }
        }

        item {
            BridgeCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(Modifier.weight(1f).padding(end = 12.dp)) {
                        MicroHeader(if (activeFingers > 0) "TOUCHPAD · $activeFingers FINGER${if (activeFingers > 1) "S" else ""}" else "TOUCHPAD")
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        SubtleButton("Release", horizontalPadding = 10.dp) { PhoneBridgeService.releaseAllInput() }
                        SubtleButton("Fullscreen", horizontalPadding = 10.dp) { onExpandTouchpad() }
                    }
                }
                Spacer(Modifier.height(10.dp))
                TouchpadSurface(
                    modifier = Modifier.fillMaxWidth().height(195.dp),
                    onActiveFingersChange = { activeFingers = it },
                    onGestureNote = { gestureNote = it },
                )
                Spacer(Modifier.height(10.dp))
                TouchpadControls(onRunCommand = onRunCommand)
                if (gestureNote.isNotEmpty()) {
                    Spacer(Modifier.height(6.dp))
                    Text(gestureNote, color = BridgePalette.AccentBright, fontSize = 11.5.sp)
                }
            }
        }

        item {
            BridgeCard {
                MicroHeader("KEYBOARD")
                Spacer(Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = typedText,
                        onValueChange = { typedText = it },
                        placeholder = { Text("Type text to send...", fontSize = 13.sp) },
                        singleLine = true,
                        colors = bridgeTextFieldColors(),
                        modifier = Modifier.weight(1f),
                    )
                    AccentButton("Send") {
                        val txt = typedText
                        if (txt.isNotEmpty()) {
                            typedText = ""
                            PhoneBridgeService.sendKeyText(txt)
                        }
                    }
                }
                Spacer(Modifier.height(10.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val tapKey = { code: UInt ->
                        PhoneBridgeService.sendKeyLinux(code, true)
                        PhoneBridgeService.sendKeyLinux(code, false)
                    }
                    SubtleButton("Esc", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(1u) }
                    SubtleButton("Tab", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(15u) }
                    SubtleButton("Bksp", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(14u) }
                    SubtleButton("Enter", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(28u) }
                }
                Spacer(Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val tapKey = { code: UInt ->
                        PhoneBridgeService.sendKeyLinux(code, true)
                        PhoneBridgeService.sendKeyLinux(code, false)
                    }
                    SubtleButton("←", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(105u) }
                    SubtleButton("↑", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(103u) }
                    SubtleButton("↓", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(108u) }
                    SubtleButton("→", horizontalPadding = 6.dp, modifier = Modifier.weight(1f)) { tapKey(106u) }
                }
            }
        }

        if (activePeer != null && !activePeer.capabilities.remoteCommands) {
            item {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = BridgePalette.Amber.copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, BridgePalette.Amber.copy(alpha = 0.35f)),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "Remote commands are off for ${activePeer.name}.",
                            color = BridgePalette.Amber,
                            fontSize = 12.5.sp,
                            modifier = Modifier.weight(1f).padding(end = 12.dp),
                        )
                        SubtleButton("Enable") { onEnableCommands(activePeer.endpointId) }
                    }
                }
            }
        }

        item {
            BridgeCard {
                MicroHeader("ALLOWLISTED COMMANDS")
                if (state.lastCommandFeedback.isNotEmpty()) {
                    Spacer(Modifier.height(4.dp))
                    Text(state.lastCommandFeedback, color = BridgePalette.AccentBright, fontSize = 12.sp)
                }
                Spacer(Modifier.height(8.dp))
                if (state.remoteCommands.isEmpty()) {
                    Text(
                        "No commands received yet. Enable 'Remote commands' under Devices on BOTH your Phone and Desktop GUI.",
                        color = BridgePalette.MutedInk,
                        fontSize = 12.5.sp,
                    )
                } else {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        state.remoteCommands.forEach { cmd ->
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                                    Text(cmd.label, color = BridgePalette.Ink, fontWeight = FontWeight.SemiBold, fontSize = 13.5.sp)
                                    Text(cmd.commandId, fontFamily = FontFamily.Monospace, color = BridgePalette.MutedInk, fontSize = 11.sp)
                                }
                                SubtleButton("Run") { onRunCommand(cmd.commandId) }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun DevicesTab(
    state: BridgeUiState,
    onScanQr: () -> Unit,
    onPasteQr: () -> Unit,
    onPing: (String) -> Unit,
    onRevoke: (PeerInfo) -> Unit,
    onSetActive: (PeerInfo) -> Unit,
    onToggleCap: (String, String, Boolean) -> Unit,
    onSyncContacts: () -> Unit,
) {
    LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Devices", fontSize = 20.sp, fontWeight = FontWeight.Bold, color = BridgePalette.Ink)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SubtleButton("Paste", onClick = onPasteQr)
                    AccentButton("+ Pair QR", onClick = onScanQr)
                }
            }
        }

        if (state.peers.isEmpty()) {
            item {
                BridgeCard {
                    Text("No paired devices yet.", color = BridgePalette.Ink, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.height(4.dp))
                    Text(
                        "Tap '+ Pair QR' to scan the QR code, or 'Paste' to enter the pairing code from PhoneBridge Desktop.",
                        color = BridgePalette.MutedInk,
                        fontSize = 12.5.sp,
                    )
                }
            }
        } else {
            items(state.peers, key = { it.endpointId }) { peer ->
                BridgeCard {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                            Text(peer.name, fontSize = 16.sp, fontWeight = FontWeight.Bold, color = BridgePalette.Ink)
                            Text(
                                shortEndpointId(peer.endpointId),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.sp,
                                color = BridgePalette.MutedInk,
                            )
                            if (!peer.revoked) {
                                Spacer(Modifier.height(3.dp))
                                val statusText = when {
                                    peer.active && peer.connected -> "Active · Connected (${peer.linkKind})"
                                    peer.active -> "Active · Waiting for connection"
                                    else -> "Standby · Disconnected"
                                }
                                Text(
                                    statusText,
                                    fontSize = 11.5.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    color = if (peer.active && peer.connected) BridgePalette.AccentBright else BridgePalette.MutedInk,
                                )
                            }
                        }
                        if (!peer.revoked) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                if (peer.active) {
                                    SubtleButton("Ping") { onPing(peer.endpointId) }
                                } else {
                                    AccentButton("Connect") { onSetActive(peer) }
                                }
                                OutlinedButton(
                                    onClick = { onRevoke(peer) },
                                    shape = RoundedCornerShape(8.dp),
                                    colors = ButtonDefaults.outlinedButtonColors(
                                        containerColor = BridgePalette.DangerBg,
                                        contentColor = BridgePalette.Danger,
                                    ),
                                    border = BorderStroke(1.dp, BridgePalette.DangerBorder.copy(alpha = 0.65f)),
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                ) {
                                    Text("Revoke", fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold)
                                }
                            }
                        } else {
                            Text("Revoked", color = BridgePalette.Danger, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                        }
                    }
                }

                if (!peer.revoked && peer.active) {
                    Spacer(Modifier.height(10.dp))
                    BridgeCard(padding = PaddingValues(0.dp)) {
                        CapabilityRow(
                            title = "File transfer",
                            subtitle = "Send and receive files",
                            checked = peer.capabilities.fileTransfer,
                        ) { onToggleCap(peer.endpointId, "file_transfer", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Notifications",
                            subtitle = "Mirror phone alerts to PC",
                            checked = peer.capabilities.notifications,
                        ) { onToggleCap(peer.endpointId, "notifications", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Media control",
                            subtitle = "Play, pause and skip",
                            checked = peer.capabilities.mediaControl,
                        ) { onToggleCap(peer.endpointId, "media_control", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Find my phone",
                            subtitle = "Allow PC to ring this phone",
                            checked = peer.capabilities.findPhone,
                        ) { onToggleCap(peer.endpointId, "find_phone", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Clipboard sync",
                            subtitle = "Share text and images",
                            checked = peer.capabilities.clipboard,
                        ) { onToggleCap(peer.endpointId, "clipboard", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Remote input",
                            subtitle = "Touchpad & keyboard control PC",
                            checked = peer.capabilities.remoteInput,
                        ) { onToggleCap(peer.endpointId, "remote_input", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Remote commands",
                            subtitle = "Allowlisted commands only",
                            checked = peer.capabilities.remoteCommands,
                        ) { onToggleCap(peer.endpointId, "remote_commands", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Calls & Contacts",
                            subtitle = "Caller names, dial & HFP audio routing",
                            checked = peer.capabilities.calls,
                        ) { onToggleCap(peer.endpointId, "calls", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "SMS messaging",
                            subtitle = "Standard SMS threads & send (RCS via notification reply)",
                            checked = peer.capabilities.sms,
                        ) { onToggleCap(peer.endpointId, "sms", it) }
                        HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                        CapabilityRow(
                            title = "Filesystem mount & sync",
                            subtitle = "Mount phone folder on PC + two-way folder sync",
                            checked = peer.capabilities.filesystemMount,
                        ) { onToggleCap(peer.endpointId, "filesystem_mount", it) }
                        if (peer.capabilities.calls || peer.capabilities.sms) {
                            HorizontalDivider(color = BridgePalette.CardBorder, thickness = 1.dp)
                            Row(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    "Contact names & numbers",
                                    fontSize = 13.sp,
                                    color = BridgePalette.MutedInk,
                                    modifier = Modifier.weight(1f).padding(end = 12.dp),
                                )
                                SubtleButton("Sync contacts") { onSyncContacts() }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CapabilityRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = BridgePalette.Ink)
            Text(subtitle, fontSize = 12.5.sp, color = BridgePalette.MutedInk)
        }
        Switch(
            checked = checked,
            onCheckedChange = onChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = BridgePalette.Ink,
                checkedTrackColor = BridgePalette.Accent,
                uncheckedThumbColor = BridgePalette.Ink,
                uncheckedTrackColor = BridgePalette.Track,
                uncheckedBorderColor = BridgePalette.TrackBorder,
            ),
        )
    }
}
