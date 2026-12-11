package com.phonebridge.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat

class MainActivity : ComponentActivity() {
    private val pendingSharedUri = mutableStateOf<Uri?>(null)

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
                    onConsumeSharedUri = { pendingSharedUri.value = null },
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
            if (uri != null) pendingSharedUri.value = uri
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PhoneBridgeApp(sharedUri: Uri?, onConsumeSharedUri: () -> Unit) {
    val context = LocalContext.current
    val state by PhoneBridgeService.uiState.collectAsState()
    var tab by remember { mutableIntStateOf(0) }
    var feedback by remember { mutableStateOf("") }
    var showScanner by remember { mutableStateOf(false) }
    var showPasteDialog by remember { mutableStateOf(false) }
    var pastedQr by remember { mutableStateOf("") }
    var cdmAssociated by remember { mutableStateOf(CdmHelper.hasAssociations(context)) }
    val notifEnabled = PhoneBridgeNotificationListener.isEnabled(context)

    if (sharedUri != null) {
        tab = 2
        val targetUri = sharedUri
        onConsumeSharedUri()
        feedback = "Sending shared file..."
        PhoneBridgeService.sendUri(context, targetUri, null) { res ->
            feedback = res.fold(
                onSuccess = { "Transfer started: $it" },
                onFailure = { "Send failed: ${it.message}" },
            )
        }
    }

    val notifPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { }

    val cameraPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) showScanner = true else feedback = "Camera permission denied"
    }

    val filePickerLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            feedback = "Starting transfer..."
            PhoneBridgeService.sendUri(context, uri, null) { res ->
                feedback = res.fold(
                    onSuccess = { "Transfer started: $it" },
                    onFailure = { "Send failed: ${it.message}" },
                )
            }
        }
    }

    val cdmLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartIntentSenderForResult()
    ) {
        cdmAssociated = CdmHelper.hasAssociations(context)
        feedback = if (cdmAssociated) "CompanionDeviceManager associated" else "CDM cancelled"
    }

    Scaffold(
        containerColor = BridgePalette.Base,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = BridgePalette.Card,
                    titleContentColor = BridgePalette.Ink,
                ),
                title = {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(end = 12.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("PhoneBridge", fontWeight = FontWeight.SemiBold)
                        Text(
                            text = if (state.online) "ONLINE" else "OFFLINE",
                            color = if (state.online) BridgePalette.Accent else BridgePalette.MutedInk,
                            style = MaterialTheme.typography.labelMedium,
                        )
                    }
                },
            )
        },
        bottomBar = {
            NavigationBar(containerColor = BridgePalette.Card) {
                listOf("Home", "Media", "Files", "Devices").forEachIndexed { idx, label ->
                    NavigationBarItem(
                        selected = tab == idx,
                        onClick = { tab = idx },
                        icon = { Text(label.take(1), fontWeight = FontWeight.Bold) },
                        label = { Text(label) },
                        colors = NavigationBarItemDefaults.colors(
                            selectedIconColor = BridgePalette.Base,
                            selectedTextColor = BridgePalette.Accent,
                            indicatorColor = BridgePalette.Accent,
                            unselectedIconColor = BridgePalette.MutedInk,
                            unselectedTextColor = BridgePalette.MutedInk,
                        ),
                    )
                }
            }
        },
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (state.findPhoneRinging) {
                BridgeCard(accentBorder = true) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("Find My Phone ringing", fontWeight = FontWeight.Bold, color = BridgePalette.Accent)
                        Button(
                            onClick = { PhoneBridgeService.stopFindPhone() },
                            colors = ButtonDefaults.buttonColors(containerColor = BridgePalette.Accent, contentColor = BridgePalette.Base),
                        ) { Text("Stop") }
                    }
                }
            }

            if (feedback.isNotEmpty()) {
                Text(feedback, color = BridgePalette.Accent, style = MaterialTheme.typography.bodyMedium)
            }

            when (tab) {
                0 -> HomeTab(
                    state = state,
                    cdmAssociated = cdmAssociated,
                    notifListenerEnabled = notifEnabled,
                    onScanQr = {
                        val hasCam = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
                        if (hasCam) showScanner = true else cameraPermLauncher.launch(Manifest.permission.CAMERA)
                    },
                    onPasteQr = { showPasteDialog = true },
                    onAssociateCdm = {
                        CdmHelper.requestAssociation(
                            context = context,
                            onIntentSender = { cdmLauncher.launch(IntentSenderRequest.Builder(it).build()) },
                            onAssociated = {
                                cdmAssociated = true
                                feedback = "CompanionDeviceManager associated"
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
                        context.startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                    },
                )
                1 -> MediaTab(
                    state = state,
                    onCommand = { action ->
                        PhoneBridgeService.sendMediaCommand(null, action) { res ->
                            res.onFailure { feedback = "Media error: ${it.message}" }
                        }
                    },
                )
                2 -> FilesTab(
                    state = state,
                    onPickFile = { filePickerLauncher.launch(arrayOf("*/*")) },
                )
                3 -> DevicesTab(
                    state = state,
                    onPing = { id ->
                        feedback = "Pinging..."
                        PhoneBridgeService.pingPeer(id) { res ->
                            feedback = res.fold(
                                onSuccess = { "Pong from ${it.deviceName}: ${it.rttMs}ms (${it.linkKind})" },
                                onFailure = { "Ping failed: ${it.message}" },
                            )
                        }
                    },
                    onRevoke = { id ->
                        PhoneBridgeService.revokePeer(id) { res ->
                            feedback = res.fold(
                                onSuccess = { "Revoked peer" },
                                onFailure = { "Revoke failed: ${it.message}" },
                            )
                        }
                    },
                    onToggleCap = { id, cap, enabled ->
                        PhoneBridgeService.setCapability(id, cap, enabled) { res ->
                            res.onFailure { feedback = "Failed: ${it.message}" }
                        }
                    },
                )
            }
        }
    }

    if (showScanner) {
        AlertDialog(
            containerColor = BridgePalette.Card,
            titleContentColor = BridgePalette.Ink,
            textContentColor = BridgePalette.Ink,
            onDismissRequest = { showScanner = false },
            title = { Text("Scan Laptop Pairing QR") },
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
                    Text("Cancel", color = BridgePalette.Accent)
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
            title = { Text("Paste QR Payload JSON") },
            text = {
                OutlinedTextField(
                    value = pastedQr,
                    onValueChange = { pastedQr = it },
                    label = { Text("QR JSON") },
                    maxLines = 5,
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
                }) { Text("Pair", color = BridgePalette.Accent) }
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
private fun BridgeCard(accentBorder: Boolean = false, content: @Composable () -> Unit) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(containerColor = BridgePalette.Card, contentColor = BridgePalette.Ink),
        border = BorderStroke(1.dp, if (accentBorder) BridgePalette.Accent else BridgePalette.Accent.copy(alpha = 0.25f)),
    ) {
        Column(modifier = Modifier.padding(14.dp)) {
            content()
        }
    }
}

@Composable
private fun HomeTab(
    state: BridgeUiState,
    cdmAssociated: Boolean,
    notifListenerEnabled: Boolean,
    onScanQr: () -> Unit,
    onPasteQr: () -> Unit,
    onAssociateCdm: () -> Unit,
    onAllowNotifPerm: () -> Unit,
    onOpenNotifListener: () -> Unit,
) {
    BridgeCard {
        Text("Node Status: ${state.statusMessage}", style = MaterialTheme.typography.titleMedium)
        Spacer(Modifier.height(4.dp))
        Text(
            text = "Battery: ${if (state.batteryLevel >= 0) "${state.batteryLevel}%${if (state.batteryCharging) " (Charging)" else ""}" else "..."}",
            color = BridgePalette.MutedInk,
            style = MaterialTheme.typography.bodyMedium,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            text = "Endpoint ID: ${state.endpointId.ifEmpty { "..." }}",
            fontFamily = FontFamily.Monospace,
            color = BridgePalette.MutedInk,
            style = MaterialTheme.typography.bodySmall,
        )
    }

    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Button(
            onClick = onScanQr,
            colors = ButtonDefaults.buttonColors(containerColor = BridgePalette.Accent, contentColor = BridgePalette.Base),
        ) { Text("Scan Pairing QR") }
        OutlinedButton(
            onClick = onPasteQr,
            border = BorderStroke(1.dp, BridgePalette.Accent),
        ) { Text("Paste JSON", color = BridgePalette.Accent) }
    }

    BridgeCard {
        Text("Android Permissions", style = MaterialTheme.typography.titleSmall)
        Spacer(Modifier.height(8.dp))
        Text(
            text = "Notification Sync: ${if (notifListenerEnabled) "Enabled" else "Off — required for notifications & media"}",
            color = if (notifListenerEnabled) BridgePalette.Accent else BridgePalette.MutedInk,
            style = MaterialTheme.typography.bodySmall,
        )
        Text(
            text = "CDM Association: ${if (cdmAssociated) "Active" else "Not associated"}",
            color = BridgePalette.MutedInk,
            style = MaterialTheme.typography.bodySmall,
        )
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onOpenNotifListener) {
                Text("Notif Access", color = BridgePalette.Ink)
            }
            OutlinedButton(onClick = onAssociateCdm) {
                Text("Associate CDM", color = BridgePalette.Ink)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                OutlinedButton(onClick = onAllowNotifPerm) {
                    Text("Post Notif", color = BridgePalette.Ink)
                }
            }
        }
    }
}

@Composable
private fun MediaTab(state: BridgeUiState, onCommand: (String) -> Unit) {
    val media = state.desktopMedia
    BridgeCard {
        Text("Desktop Media (MPRIS)", style = MaterialTheme.typography.titleMedium)
        Spacer(Modifier.height(6.dp))
        if (media == null) {
            Text("No active desktop player reported.", color = BridgePalette.MutedInk)
        } else {
            Text(media.title.ifBlank { "Untitled" }, fontWeight = FontWeight.SemiBold)
            Text("${media.artist} • ${media.playerName}", color = BridgePalette.MutedInk, style = MaterialTheme.typography.bodySmall)
            Text(if (media.playing) "Playing" else "Paused", color = BridgePalette.Accent, style = MaterialTheme.typography.labelMedium)
        }
        Spacer(Modifier.height(10.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("previous" to "Prev", "play_pause" to "Play/Pause", "next" to "Next", "stop" to "Stop").forEach { (cmd, label) ->
                Button(
                    onClick = { onCommand(cmd) },
                    colors = ButtonDefaults.buttonColors(containerColor = BridgePalette.Accent, contentColor = BridgePalette.Base),
                ) { Text(label) }
            }
        }
    }
}

@Composable
private fun FilesTab(state: BridgeUiState, onPickFile: () -> Unit) {
    Button(
        onClick = onPickFile,
        colors = ButtonDefaults.buttonColors(containerColor = BridgePalette.Accent, contentColor = BridgePalette.Base),
    ) { Text("Pick & Send File to Laptop") }

    Text(
        "Tip: Enable 'File Transfer' in the Devices tab on both devices first.",
        color = BridgePalette.MutedInk,
        style = MaterialTheme.typography.bodySmall,
    )

    LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        items(state.transfers, key = { it.transferId }) { t ->
            BridgeCard {
                Text("${t.direction.uppercase()} • ${t.fileName}", fontWeight = FontWeight.SemiBold)
                Text("${t.bytesDone} / ${t.totalBytes} bytes • ${t.state}", color = BridgePalette.MutedInk, style = MaterialTheme.typography.bodySmall)
                if (t.totalBytes > 0uL) {
                    Spacer(Modifier.height(6.dp))
                    LinearProgressIndicator(
                        progress = { (t.bytesDone.toFloat() / t.totalBytes.toFloat()).coerceIn(0f, 1f) },
                        modifier = Modifier.fillMaxWidth(),
                        color = BridgePalette.Accent,
                        trackColor = BridgePalette.Base,
                    )
                }
                if (!t.error.isNullOrBlank()) {
                    Text("Error: ${t.error}", color = BridgePalette.MutedInk, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

@Composable
private fun DevicesTab(
    state: BridgeUiState,
    onPing: (String) -> Unit,
    onRevoke: (String) -> Unit,
    onToggleCap: (String, String, Boolean) -> Unit,
) {
    if (state.peers.isEmpty()) {
        Text("No paired devices yet.", color = BridgePalette.MutedInk)
        return
    }
    LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        items(state.peers, key = { it.endpointId }) { peer ->
            BridgeCard {
                Text(peer.name, style = MaterialTheme.typography.titleMedium)
                Text(peer.endpointId, fontFamily = FontFamily.Monospace, color = BridgePalette.MutedInk, style = MaterialTheme.typography.bodySmall)
                Text(
                    text = if (peer.revoked) "Revoked" else if (peer.connected) "Connected (${peer.linkKind})" else "Offline",
                    color = if (peer.connected && !peer.revoked) BridgePalette.Accent else BridgePalette.MutedInk,
                )
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(enabled = !peer.revoked, onClick = { onPing(peer.endpointId) }) {
                        Text("Ping", color = BridgePalette.Accent)
                    }
                    OutlinedButton(enabled = !peer.revoked, onClick = { onRevoke(peer.endpointId) }) {
                        Text("Revoke", color = BridgePalette.Ink)
                    }
                }
                if (!peer.revoked) {
                    Spacer(Modifier.height(8.dp))
                    CapabilityRow("File Transfer", peer.capabilities.fileTransfer) {
                        onToggleCap(peer.endpointId, "file_transfer", it)
                    }
                    CapabilityRow("Notifications", peer.capabilities.notifications) {
                        onToggleCap(peer.endpointId, "notifications", it)
                    }
                    CapabilityRow("Media Control", peer.capabilities.mediaControl) {
                        onToggleCap(peer.endpointId, "media_control", it)
                    }
                    CapabilityRow("Find Phone", peer.capabilities.findPhone) {
                        onToggleCap(peer.endpointId, "find_phone", it)
                    }
                }
            }
        }
    }
}

@Composable
private fun CapabilityRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium)
        Switch(
            checked = checked,
            onCheckedChange = onChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = BridgePalette.Base,
                checkedTrackColor = BridgePalette.Accent,
                uncheckedThumbColor = BridgePalette.Ink,
                uncheckedTrackColor = BridgePalette.Base,
            ),
        )
    }
}
