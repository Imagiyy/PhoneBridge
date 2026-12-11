package com.phonebridge.spike

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import rikka.shizuku.Shizuku

class MainActivity : Activity() {
    companion object {
        private const val TAG = "ShizukuClipSpike"
        private const val REQ_CODE = 1001
        const val ACTION_READ_CLIPBOARD = "com.phonebridge.spike.READ_CLIPBOARD"
    }

    private lateinit var statusView: TextView
    private val handler = Handler(Looper.getMainLooper())
    private var spikeService: IClipboardSpikeService? = null
    private var bound = false

    private val userServiceArgs by lazy {
        Shizuku.UserServiceArgs(ComponentName(this, ClipboardUserService::class.java))
            .daemon(false)
            .processNameSuffix("clipspike")
            .debuggable(true)
            .version(1)
    }

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, service: IBinder) {
            spikeService = IClipboardSpikeService.Stub.asInterface(service)
            bound = true
            appendLog("UserService connected")
        }

        override fun onServiceDisconnected(name: ComponentName) {
            spikeService = null
            bound = false
            appendLog("UserService disconnected")
        }
    }

    private val permissionListener = Shizuku.OnRequestPermissionResultListener { requestCode, grantResult ->
        if (requestCode == REQ_CODE) {
            appendLog("Shizuku permission granted=${grantResult == PackageManager.PERMISSION_GRANTED}")
        }
    }

    private val binderReceivedListener = Shizuku.OnBinderReceivedListener {
        appendLog("Shizuku binder received (uid=${Shizuku.getUid()}, ver=${Shizuku.getVersion()})")
    }

    private val binderDeadListener = Shizuku.OnBinderDeadListener {
        appendLog("Shizuku binder dead")
    }

    private val triggerReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == ACTION_READ_CLIPBOARD) {
                readViaService("broadcast_bg")
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            val pad = 32
            setPadding(pad, 160, pad, 64)
        }
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            v.setPadding(32 + bars.left, 32 + bars.top, 32 + bars.right, 32 + bars.bottom)
            insets
        }

        statusView = TextView(this).apply {
            text = "ShizukuClipSpike ready\n"
            textSize = 14f
        }

        val btnPerm = Button(this).apply {
            text = "1. Check / Request Shizuku Permission"
            setOnClickListener { requestShizukuPerm() }
        }
        val btnBind = Button(this).apply {
            text = "2. Bind UserService"
            setOnClickListener { bindSpikeService() }
        }
        val btnReadNow = Button(this).apply {
            text = "3. Read Clipboard Now (Foreground)"
            setOnClickListener { readViaService("foreground_btn") }
        }
        val btnReadDelayed = Button(this).apply {
            text = "4. Read in 8s (Press Home Now!)"
            setOnClickListener {
                appendLog("Scheduled background read in 8s — background the app now and copy text/image")
                handler.postDelayed({ readViaService("delayed_bg") }, 8000L)
            }
        }

        root.addView(btnPerm)
        root.addView(btnBind)
        root.addView(btnReadNow)
        root.addView(btnReadDelayed)
        root.addView(ScrollView(this).apply { addView(statusView) })
        setContentView(root)

        Shizuku.addRequestPermissionResultListener(permissionListener)
        Shizuku.addBinderReceivedListenerSticky(binderReceivedListener)
        Shizuku.addBinderDeadListener(binderDeadListener)

        val filter = IntentFilter(ACTION_READ_CLIPBOARD)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(triggerReceiver, filter, RECEIVER_EXPORTED)
        } else {
            @Suppress("UnspecifiedRegisterReceiverFlag")
            registerReceiver(triggerReceiver, filter)
        }
    }

    private fun requestShizukuPerm() {
        if (!Shizuku.pingBinder()) {
            appendLog("Shizuku binder not running! Start Shizuku first.")
            return
        }
        if (Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED) {
            appendLog("Shizuku permission already granted")
        } else {
            Shizuku.requestPermission(REQ_CODE)
        }
    }

    private fun bindSpikeService() {
        if (!Shizuku.pingBinder()) {
            appendLog("Shizuku binder not running!")
            return
        }
        if (Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) {
            appendLog("Grant Shizuku permission first")
            return
        }
        Shizuku.bindUserService(userServiceArgs, serviceConnection)
        appendLog("Requested bindUserService...")
    }

    private fun readViaService(source: String) {
        val svc = spikeService
        if (svc == null) {
            appendLog("[$source] UserService not bound")
            return
        }
        Thread {
            val summary = try {
                svc.readClipboardSummary()
            } catch (t: Throwable) {
                "ipcError=${t.javaClass.simpleName}:${t.message}"
            }
            runOnUiThread {
                appendLog("[$source] $summary")
            }
        }.start()
    }

    private fun appendLog(msg: String) {
        Log.i(TAG, msg)
        statusView.append("$msg\n")
    }

    override fun onDestroy() {
        super.onDestroy()
        unregisterReceiver(triggerReceiver)
        Shizuku.removeRequestPermissionResultListener(permissionListener)
        Shizuku.removeBinderReceivedListener(binderReceivedListener)
        Shizuku.removeBinderDeadListener(binderDeadListener)
        if (bound) {
            Shizuku.unbindUserService(userServiceArgs, serviceConnection, true)
        }
    }
}

