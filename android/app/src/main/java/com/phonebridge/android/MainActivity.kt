package com.phonebridge.android

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.material3.Card
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        PhoneBridgeService.start(applicationContext)

        setContent {
            MaterialTheme {
                PhoneBridgeScreen()
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PhoneBridgeScreen() {
    val context = LocalContext.current
    val state by PhoneBridgeService.uiState.collectAsState()
    var feedback by remember { mutableStateOf("") }
    var showScanner by remember { mutableStateOf(false) }
    var showPasteDialog by remember { mutableStateOf(false) }
    var pastedQr by remember { mutableStateOf("") }
    var cdmAssociated by remember { mutableStateOf(CdmHelper.hasAssociations(context)) }

    val notifPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { }

    val cameraPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) showScanner = true else feedback = "Camera permission denied"
    }

    val cdmLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartIntentSenderForResult()
    ) {
        cdmAssociated = CdmHelper.hasAssociations(context)
        feedback = if (cdmAssociated) "CompanionDeviceManager associated" else "CDM cancelled"
    }

    Scaffold(
        topBar = {
            TopAppBar(title = { Text("PhoneBridge") })
        }
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Card(modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(12.dp)) {
                    Text(
                        text = "Status: ${state.statusMessage} (${if (state.online) "Online" else "Offline"})",
                        style = MaterialTheme.typography.titleMedium,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = "Endpoint ID: ${state.endpointId.ifEmpty { "..." }}",
                        fontFamily = FontFamily.Monospace,
                        style = MaterialTheme.typography.bodySmall,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = "CDM Association: ${if (cdmAssociated) "Active" else "Not associated"}",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = {
                    val hasCam = ContextCompat.checkSelfPermission(
                        context,
                        Manifest.permission.CAMERA,
                    ) == PackageManager.PERMISSION_GRANTED
                    if (hasCam) showScanner = true else cameraPermLauncher.launch(Manifest.permission.CAMERA)
                }) {
                    Text("Scan Pairing QR")
                }

                OutlinedButton(onClick = { showPasteDialog = true }) {
                    Text("Paste QR JSON")
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = {
                    CdmHelper.requestAssociation(
                        context = context,
                        onIntentSender = { sender ->
                            cdmLauncher.launch(IntentSenderRequest.Builder(sender).build())
                        },
                        onAssociated = {
                            cdmAssociated = true
                            feedback = "CompanionDeviceManager associated"
                        },
                        onError = { err -> feedback = err },
                    )
                }) {
                    Text("Associate CDM")
                }

                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    OutlinedButton(onClick = {
                        notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                    }) {
                        Text("Allow Notif")
                    }
                }
            }

            if (feedback.isNotEmpty()) {
                Text(feedback, style = MaterialTheme.typography.bodyMedium)
            }

            Text("Paired Devices", style = MaterialTheme.typography.titleMedium)

            LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                items(state.peers, key = { it.endpointId }) { peer ->
                    Card(modifier = Modifier.fillMaxWidth()) {
                        Column(modifier = Modifier.padding(12.dp)) {
                            Text(peer.name, style = MaterialTheme.typography.titleSmall)
                            Text(
                                text = peer.endpointId,
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodySmall,
                            )
                            Text(
                                text = if (peer.revoked) "Revoked" else if (peer.connected) "Connected (${peer.linkKind})" else "Offline",
                                style = MaterialTheme.typography.bodySmall,
                            )
                            Spacer(Modifier.height(8.dp))
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                OutlinedButton(
                                    enabled = !peer.revoked,
                                    onClick = {
                                        feedback = "Pinging ${peer.name}..."
                                        PhoneBridgeService.pingPeer(peer.endpointId) { res ->
                                            feedback = res.fold(
                                                onSuccess = { "Pong from ${it.deviceName}: rtt=${it.rttMs}ms (${it.linkKind})" },
                                                onFailure = { "Ping failed: ${it.message}" },
                                            )
                                        }
                                    },
                                ) {
                                    Text("Ping")
                                }
                                OutlinedButton(
                                    enabled = !peer.revoked,
                                    onClick = {
                                        PhoneBridgeService.revokePeer(peer.endpointId) { res ->
                                            feedback = res.fold(
                                                onSuccess = { "Revoked ${peer.name}" },
                                                onFailure = { "Revoke failed: ${it.message}" },
                                            )
                                        }
                                    },
                                ) {
                                    Text("Revoke")
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showScanner) {
        AlertDialog(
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
                TextButton(onClick = { showScanner = false }) { Text("Cancel") }
            },
        )
    }

    if (showPasteDialog) {
        AlertDialog(
            onDismissRequest = { showPasteDialog = false },
            title = { Text("Paste QR Payload JSON") },
            text = {
                OutlinedTextField(
                    value = pastedQr,
                    onValueChange = { pastedQr = it },
                    label = { Text("QR JSON") },
                    singleLine = false,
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
                }) { Text("Pair") }
            },
            dismissButton = {
                TextButton(onClick = { showPasteDialog = false }) { Text("Cancel") }
            },
        )
    }
}

