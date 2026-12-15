package com.phonebridge.android

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothClass
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothSocket
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.core.content.ContextCompat
import uniffi.phonebridge_ffi.PeerInfo
import uniffi.phonebridge_ffi.PhoneBridgeCore
import java.io.FileInputStream
import java.io.FileOutputStream
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/**
 * Offline Bluetooth RFCOMM client bridge for Android -> `phoned` (`Noise_IK`).
 *
 * Bridges a standard `BluetoothSocket` to a Unix `socketpair` fd handed to Rust's
 * `PhoneBridgeCore.attachRfcommFd(...)`, keeping writes to `BluetoothSocket.outputStream`
 * capped at 4 KiB per BlueZ flow-control findings from Phase 0e.
 */
object RfcommTransport {
    private const val TAG = "RfcommTransport"
    private const val RFCOMM_WRITE_CHUNK = 4096
    private val SERVICE_UUID: UUID = UUID.fromString("7e3c9f10-4b2a-4d6e-9c1f-2a4b6c8d0e1f")

    private val inFlight = ConcurrentHashMap.newKeySet<String>()

    fun hasConnectPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.BLUETOOTH_CONNECT,
        ) == PackageManager.PERMISSION_GRANTED
    }

    @SuppressLint("MissingPermission")
    fun tryConnectOfflinePeers(context: Context, core: PhoneBridgeCore, peers: List<PeerInfo>) {
        if (!hasConnectPermission(context)) return
        val mgr = context.getSystemService(BluetoothManager::class.java) ?: return
        val adapter = mgr.adapter ?: return
        if (!adapter.isEnabled) return

        val bonded = adapter.bondedDevices?.toList().orEmpty()
        if (bonded.isEmpty()) return

        for (peer in peers) {
            if (peer.revoked || peer.connected) continue
            if (!inFlight.add(peer.endpointId)) continue
            Thread(
                {
                    try {
                        connectOnePeer(context, core, peer, bonded)
                    } finally {
                        inFlight.remove(peer.endpointId)
                    }
                },
                "pb-rfcomm-${peer.endpointId.take(6)}",
            ).start()
        }
    }

    @SuppressLint("MissingPermission")
    private fun isLikelyLaptop(dev: BluetoothDevice, peer: PeerInfo, cachedMac: String?): Boolean {
        if (cachedMac != null && dev.address == cachedMac) return true
        val name = dev.name
        if (name != null && peer.name.isNotBlank() &&
            (name.equals(peer.name, ignoreCase = true) || name.contains(peer.name, ignoreCase = true))
        ) {
            return true
        }
        if (dev.uuids?.any { it.uuid == SERVICE_UUID } == true) return true
        return dev.bluetoothClass?.majorDeviceClass == BluetoothClass.Device.Major.COMPUTER
    }

    @SuppressLint("MissingPermission")
    private fun connectOnePeer(
        context: Context,
        core: PhoneBridgeCore,
        peer: PeerInfo,
        bonded: List<BluetoothDevice>,
    ) {
        val prefs = context.getSharedPreferences("rfcomm_prefs", Context.MODE_PRIVATE)
        val cachedMac = prefs.getString("mac_${peer.endpointId}", null)

        // Only try devices that can be the laptop. Connecting to every bonded device
        // (headphones, car kits, watches) wastes seconds per device and pokes them.
        val candidates = bonded
            .filter { dev -> isLikelyLaptop(dev, peer, cachedMac) }
            .sortedBy { dev ->
                when {
                    cachedMac != null && dev.address == cachedMac -> 0
                    dev.name?.equals(peer.name, ignoreCase = true) == true -> 1
                    dev.uuids?.any { it.uuid == SERVICE_UUID } == true -> 2
                    dev.name?.contains(peer.name, ignoreCase = true) == true -> 3
                    else -> 4
                }
            }

        for (dev in candidates) {
            if (core.listPeers().any { it.endpointId == peer.endpointId && it.connected }) {
                return
            }
            var socket: BluetoothSocket? = null
            var localPfd: ParcelFileDescriptor? = null
            try {
                socket = dev.createRfcommSocketToServiceRecord(SERVICE_UUID)
                socket.connect()

                val pair = ParcelFileDescriptor.createSocketPair()
                localPfd = pair[0]
                val rustPfd = pair[1]

                val btSock = socket
                val pfd = localPfd
                val rustFd = rustPfd.detachFd()

                val closeBoth = {
                    runCatching { btSock.close() }
                    runCatching { pfd.close() }
                }

                // Pump Bluetooth -> Unix socketpair -> Rust NoiseLink
                Thread(
                    {
                        val buf = ByteArray(8192)
                        try {
                            val btIn = btSock.inputStream
                            val localOut = FileOutputStream(pfd.fileDescriptor)
                            while (true) {
                                val n = btIn.read(buf)
                                if (n <= 0) break
                                localOut.write(buf, 0, n)
                                localOut.flush()
                            }
                        } catch (_: Throwable) {
                        } finally {
                            closeBoth()
                        }
                    },
                    "pb-rfcomm-rx-${peer.endpointId.take(6)}",
                ).start()

                // Pump Rust NoiseLink -> Unix socketpair -> Bluetooth (<= 4 KiB writes)
                Thread(
                    {
                        val buf = ByteArray(RFCOMM_WRITE_CHUNK)
                        try {
                            val localIn = FileInputStream(pfd.fileDescriptor)
                            val btOut = btSock.outputStream
                            while (true) {
                                val n = localIn.read(buf)
                                if (n <= 0) break
                                btOut.write(buf, 0, n)
                                btOut.flush()
                            }
                        } catch (_: Throwable) {
                        } finally {
                            closeBoth()
                        }
                    },
                    "pb-rfcomm-tx-${peer.endpointId.take(6)}",
                ).start()

                // Ownership of rustFd transfers unconditionally into Rust attachRfcommFd.
                core.attachRfcommFd(peer.endpointId, rustFd)
                prefs.edit().putString("mac_${peer.endpointId}", dev.address).apply()
                Log.i(TAG, "Connected RFCOMM Noise_IK to ${dev.name} (${dev.address})")
                PhoneBridgeService.refreshState()
                return
            } catch (t: Throwable) {
                Log.d(TAG, "RFCOMM candidate ${dev.name} failed: ${t.message}")
                runCatching { localPfd?.close() }
                runCatching { socket?.close() }
            }
        }
    }
}

