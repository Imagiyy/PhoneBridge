package com.phonebridge.rfcommspike

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.security.MessageDigest
import java.util.UUID

class MainActivity : Activity() {
    companion object {
        private const val TAG = "RfcommSpike"
        private const val REQ_BT = 2001
        private val SERVICE_UUID = UUID.fromString("7e3c9f10-4b2a-4d6e-9c1f-2a4b6c8d0e1f")
        private const val PAYLOAD_BYTES = 1024 * 1024
    }

    private lateinit var devicesLayout: LinearLayout
    private lateinit var logView: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            val pad = 32
            setPadding(pad, pad * 2, pad, pad)
        }

        val btnRefresh = Button(this).apply {
            text = "Refresh Paired Devices"
            setOnClickListener { loadDevices() }
        }
        devicesLayout = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        logView = TextView(this).apply {
            text = "RfcommSpike ready. Start rfcomm_server.py on laptop, then tap your laptop below.\n"
            textSize = 14f
        }

        root.addView(btnRefresh)
        root.addView(devicesLayout)
        root.addView(ScrollView(this).apply { addView(logView) })
        setContentView(root)

        ensurePermissionsAndLoad()
    }

    private fun ensurePermissionsAndLoad() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT), REQ_BT)
            return
        }
        loadDevices()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        if (requestCode == REQ_BT && grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            loadDevices()
        } else {
            appendLog("BLUETOOTH_CONNECT permission denied")
        }
    }

    @SuppressLint("MissingPermission")
    private fun loadDevices() {
        devicesLayout.removeAllViews()
        val mgr = getSystemService(BluetoothManager::class.java)
        val adapter = mgr?.adapter
        if (adapter == null || !adapter.isEnabled) {
            appendLog("Bluetooth adapter unavailable or disabled")
            return
        }
        val bonded = adapter.bondedDevices.orEmpty()
        appendLog("Found ${bonded.size} paired device(s)")
        for (dev in bonded) {
            val btn = Button(this).apply {
                text = "Run 1 MiB Test -> ${dev.name ?: "Unknown"}"
                setOnClickListener { startBenchmark(dev) }
            }
            devicesLayout.addView(btn)
        }
    }

    @SuppressLint("MissingPermission")
    private fun startBenchmark(device: BluetoothDevice) {
        appendLog("Connecting to ${device.name ?: "device"}...")
        Thread {
            try {
                device.createRfcommSocketToServiceRecord(SERVICE_UUID).use { socket ->
                    socket.connect()
                    appendLog("RFCOMM connected! Sending 1 MiB...")

                    val out = BufferedOutputStream(socket.outputStream, 32768)
                    val inp = BufferedInputStream(socket.inputStream, 32768)

                    val tx = ByteArray(PAYLOAD_BYTES) { i -> (i and 0xFF).toByte() }
                    val txHash = sha256Prefix(tx)

                    val t0 = System.nanoTime()
                    out.write(tx)
                    out.flush()
                    val serverAck = readLine(inp)
                    val txMs = (System.nanoTime() - t0) / 1_000_000.0
                    val txKibS = 1024.0 / (txMs / 1000.0)
                    appendLog("Phone->Laptop: ${"%.0f".format(txMs)} ms (${"%.1f".format(txKibS)} KiB/s), localSha=$txHash, server=$serverAck")

                    val t1 = System.nanoTime()
                    val rx = readExact(inp, PAYLOAD_BYTES)
                    val rxMs = (System.nanoTime() - t1) / 1_000_000.0
                    val rxHash = sha256Prefix(rx)
                    val rxKibS = 1024.0 / (rxMs / 1000.0)

                    out.write("TX_OK $rxHash\n".toByteArray())
                    out.flush()
                    appendLog("Laptop->Phone: ${"%.0f".format(rxMs)} ms (${"%.1f".format(rxKibS)} KiB/s), sha=$rxHash")
                }
            } catch (t: Throwable) {
                appendLog("RFCOMM error: ${t.javaClass.simpleName}: ${t.message}")
            }
        }.start()
    }

    private fun readExact(inp: BufferedInputStream, total: Int): ByteArray {
        val buf = ByteArray(total)
        var offset = 0
        while (offset < total) {
            val n = inp.read(buf, offset, total - offset)
            if (n < 0) throw IllegalStateException("EOF at $offset/$total bytes")
            offset += n
        }
        return buf
    }

    private fun readLine(inp: BufferedInputStream): String {
        val sb = StringBuilder()
        while (true) {
            val b = inp.read()
            if (b < 0 || b == '\n'.code) break
            sb.append(b.toChar())
        }
        return sb.toString().trim()
    }

    private fun sha256Prefix(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        return digest.take(8).joinToString("") { "%02x".format(it) }
    }

    private fun appendLog(msg: String) {
        Log.i(TAG, msg)
        runOnUiThread { logView.append("$msg\n") }
    }
}

