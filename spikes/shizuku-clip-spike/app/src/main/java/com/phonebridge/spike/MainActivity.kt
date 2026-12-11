package com.phonebridge.spike

import android.annotation.SuppressLint
import android.app.Activity
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import org.lsposed.hiddenapibypass.HiddenApiBypass
import rikka.shizuku.Shizuku
import rikka.shizuku.ShizukuBinderWrapper
import rikka.shizuku.SystemServiceHelper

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
                readBestAvailable("broadcast_bg")
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            HiddenApiBypass.addHiddenApiExemptions("")
        }

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(32, 160, 32, 64)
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
            text = "2. Bind UserService (expected fail on HyperOS)"
            setOnClickListener { bindSpikeService() }
        }
        val btnReadNow = Button(this).apply {
            text = "3. Read via ShizukuBinderWrapper (Foreground)"
            setOnClickListener { readBestAvailable("foreground_btn") }
        }
        val btnReadDelayed = Button(this).apply {
            text = "4. Read in 8s (Press Home Now!)"
            setOnClickListener {
                appendLog("Scheduled background read in 8s — background the app now and copy text/image")
                handler.postDelayed({ readBestAvailable("delayed_bg") }, 8000L)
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

    private fun readBestAvailable(source: String) {
        Thread {
            val svc = spikeService
            val summary = if (svc != null) {
                try {
                    "mode=UserService " + svc.readClipboardSummary()
                } catch (t: Throwable) {
                    "mode=UserService ipcError=${t.javaClass.simpleName}:${t.message}"
                }
            } else {
                "mode=BinderWrapper " + readClipboardViaBinderWrapper()
            }
            runOnUiThread {
                appendLog("[$source] $summary")
            }
        }.start()
    }

    @SuppressLint("PrivateApi")
    private fun readClipboardViaBinderWrapper(): String {
        if (!Shizuku.pingBinder()) return "error=shizuku_not_running"
        if (Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) return "error=shizuku_perm_denied"

        return try {
            val raw = SystemServiceHelper.getSystemService("clipboard")
                ?: return "error=clipboard_service_null"
            val wrapped = ShizukuBinderWrapper(raw)
            val stubClass = Class.forName("android.content.IClipboard\$Stub")
            val iClipboard = stubClass.getMethod("asInterface", IBinder::class.java).invoke(null, wrapped)
                ?: return "error=IClipboard_null"

            val clip = invokeGetPrimaryClip(iClipboard) ?: return "clipPresent=false"
            val desc = clip.description
            val mimeTypes = (0 until desc.mimeTypeCount).joinToString(",") { desc.getMimeType(it) }
            val count = clip.itemCount
            if (count == 0) return "clipPresent=true mimeTypes=[$mimeTypes] itemCount=0"

            val item = clip.getItemAt(0)
            val text = item.text
            val uri = item.uri
            // Never log raw clipboard text or image bytes.
            val textSummary = if (text != null) "textPresent=true textLen=${text.length}" else "textPresent=false textLen=0"
            val uriSummary = if (uri != null) readUriViaAppAndShell(uri) else "uriPresent=false"
            "clipPresent=true mimeTypes=[$mimeTypes] itemCount=$count $textSummary $uriSummary"
        } catch (t: Throwable) {
            val cause = t.cause ?: t
            "error=${cause.javaClass.simpleName}:${cause.message}"
        }
    }

    @SuppressLint("PrivateApi")
    private fun invokeGetPrimaryClip(iClipboard: Any): ClipData? {
        val method = iClipboard.javaClass.methods.firstOrNull { it.name == "getPrimaryClip" }
            ?: error("IClipboard.getPrimaryClip not found")
        val params = method.parameterTypes
        val args = arrayOfNulls<Any?>(params.size)
        var stringIdx = 0
        for (i in params.indices) {
            when (params[i]) {
                String::class.java -> {
                    args[i] = if (stringIdx == 0) "com.android.shell" else null
                    stringIdx++
                }
                Int::class.javaPrimitiveType, Int::class.javaObjectType -> args[i] = 0
                Boolean::class.javaPrimitiveType, Boolean::class.javaObjectType -> args[i] = false
                else -> args[i] = null
            }
        }
        return method.invoke(iClipboard, *args) as? ClipData
    }

    @SuppressLint("PrivateApi")
    private fun readUriViaAppAndShell(uri: Uri): String {
        val appResult = try {
            val bytes = contentResolver.openInputStream(uri)?.use { input ->
                val buf = ByteArray(8192)
                var total = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    total += n
                }
                total
            }
            if (bytes != null) "appReadOk=true imageBytes=$bytes" else "appReadOk=false appErr=null_stream"
        } catch (t: Throwable) {
            "appReadOk=false appErr=${t.javaClass.simpleName}:${t.message}"
        }

        val shellResult = try {
            readUriViaShizukuContentProvider(uri)
        } catch (t: Throwable) {
            val cause = t.cause ?: t
            "shellReadOk=false shellErr=${cause.javaClass.simpleName}:${cause.message}"
        }

        return "uriPresent=true uriScheme=${uri.scheme} $appResult $shellResult"
    }

    @SuppressLint("PrivateApi")
    private fun readUriViaShizukuContentProvider(uri: Uri): String {
        val authority = uri.authority ?: return "shellReadOk=false shellErr=no_authority"
        val amBinder = ShizukuBinderWrapper(
            SystemServiceHelper.getSystemService("activity") ?: return "shellReadOk=false shellErr=no_am"
        )
        val amStub = Class.forName("android.app.IActivityManager\$Stub")
        val am = amStub.getMethod("asInterface", IBinder::class.java).invoke(null, amBinder)
            ?: return "shellReadOk=false shellErr=am_null"

        val getProvider = am.javaClass.methods.firstOrNull { it.name == "getContentProviderExternal" }
            ?: return "shellReadOk=false shellErr=no_getContentProviderExternal"
        val gpArgs = arrayOfNulls<Any?>(getProvider.parameterTypes.size)
        val token = android.os.Binder()
        for (i in getProvider.parameterTypes.indices) {
            gpArgs[i] = when (getProvider.parameterTypes[i]) {
                String::class.java -> if (i == 0) authority else "*cmd*"
                Int::class.javaPrimitiveType, Int::class.javaObjectType -> 0
                IBinder::class.java -> token
                else -> null
            }
        }
        val holder = getProvider.invoke(am, *gpArgs)
            ?: return "shellReadOk=false shellErr=holder_null"
        val provider = holder.javaClass.getField("provider").get(holder)
            ?: return "shellReadOk=false shellErr=provider_null"

        try {
            val iInterface = provider as android.os.IInterface
            val wrappedProvider = ShizukuBinderWrapper(iInterface.asBinder())
            val cpNative = Class.forName("android.content.ContentProviderNative")
            val cp = cpNative.getMethod("asInterface", IBinder::class.java).invoke(null, wrappedProvider)
                ?: return "shellReadOk=false shellErr=cp_null"

            val openAsset = cp.javaClass.methods.firstOrNull { it.name == "openAssetFile" }
                ?: return "shellReadOk=false shellErr=no_openAssetFile"
            val oaParams = openAsset.parameterTypes
            val oaArgs = arrayOfNulls<Any?>(oaParams.size)
            val attrSourceClass = Class.forName("android.content.AttributionSource")
            val attrSource = attrSourceClass
                .getConstructor(Int::class.javaPrimitiveType, String::class.java, String::class.java)
                .newInstance(2000, "com.android.shell", null)
            var stringIdx = 0
            for (i in oaParams.indices) {
                oaArgs[i] = when (oaParams[i]) {
                    attrSourceClass -> attrSource
                    Uri::class.java -> uri
                    String::class.java -> if (stringIdx++ == 0) "r" else null
                    else -> null
                }
            }
            val afd = openAsset.invoke(cp, *oaArgs) as? android.content.res.AssetFileDescriptor
                ?: return "shellReadOk=false shellErr=afd_null"
            afd.use {
                ParcelFileDescriptor.AutoCloseInputStream(it.parcelFileDescriptor).use { input ->
                    val buf = ByteArray(8192)
                    var total = 0L
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        total += n
                    }
                    return "shellReadOk=true shellBytes=$total"
                }
            }
        } finally {
            val removeProvider = am.javaClass.methods.firstOrNull { it.name == "removeContentProviderExternalAsUser" }
                ?: am.javaClass.methods.firstOrNull { it.name == "removeContentProviderExternal" }
            if (removeProvider != null) {
                val rpArgs = arrayOfNulls<Any?>(removeProvider.parameterTypes.size)
                for (i in removeProvider.parameterTypes.indices) {
                    rpArgs[i] = when (removeProvider.parameterTypes[i]) {
                        String::class.java -> authority
                        IBinder::class.java -> token
                        Int::class.javaPrimitiveType, Int::class.javaObjectType -> 0
                        else -> null
                    }
                }
                runCatching { removeProvider.invoke(am, *rpArgs) }
            }
        }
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
