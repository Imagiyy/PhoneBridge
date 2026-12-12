package com.phonebridge.android

import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.os.ParcelFileDescriptor
import androidx.core.content.FileProvider
import org.lsposed.hiddenapibypass.HiddenApiBypass
import rikka.shizuku.Shizuku
import rikka.shizuku.ShizukuBinderWrapper
import rikka.shizuku.SystemServiceHelper
import java.io.File

data class ClipboardPayload(
    val mimeType: String,
    val data: ByteArray,
    val sensitive: Boolean,
)

/**
 * Clipboard reader/writer supporting:
 * 1. Shizuku `BinderWrapper` (`IClipboard` + `getContentProviderExternal`) for background text + images.
 * 2. Standard Android `ClipboardManager` when foregrounded (and share-target fallback in `MainActivity`).
 *
 * Security: never logs clipboard contents; skips clips marked sensitive (`EXTRA_IS_SENSITIVE`).
 */
object ShizukuClipboardHelper {
    private const val MAX_CLIP_BYTES = 8 * 1024 * 1024
    private const val REQ_CODE = 2001
    private var hiddenBypassInit = false

    fun ensureHiddenApiBypass() {
        if (!hiddenBypassInit && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            runCatching { HiddenApiBypass.addHiddenApiExemptions("") }
            hiddenBypassInit = true
        }
    }

    fun isShizukuRunning(): Boolean = runCatching { Shizuku.pingBinder() }.getOrDefault(false)

    fun hasShizukuPermission(): Boolean =
        isShizukuRunning() && runCatching {
            Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED
        }.getOrDefault(false)

    fun requestPermission() {
        if (isShizukuRunning() && !hasShizukuPermission()) {
            runCatching { Shizuku.requestPermission(REQ_CODE) }
        }
    }

    fun readCurrentClipboard(context: Context, allowForegroundFallback: Boolean): ClipboardPayload? {
        ensureHiddenApiBypass()
        val clip = (if (hasShizukuPermission()) {
            readClipViaShizuku() ?: if (allowForegroundFallback) readClipForeground(context) else null
        } else if (allowForegroundFallback) {
            readClipForeground(context)
        } else {
            null
        }) ?: return null

        val desc = clip.description ?: return null
        val sensitive = isSensitiveDescription(desc)
        if (sensitive) {
            return ClipboardPayload("text/plain", ByteArray(0), sensitive = true)
        }
        if (clip.itemCount == 0) return null

        val item = clip.getItemAt(0)
        val uri = item.uri
        if (uri != null) {
            val mime = resolveUriMime(context, desc, uri)
            if (mime.startsWith("image/")) {
                val bytes = readUriBytesApp(context, uri)
                    ?: if (hasShizukuPermission()) readUriBytesShizuku(uri) else null
                if (bytes != null && bytes.isNotEmpty() && bytes.size <= MAX_CLIP_BYTES) {
                    return ClipboardPayload(mime, bytes, sensitive = false)
                }
            }
        }

        val text = item.coerceToText(context)?.toString()
        if (!text.isNullOrEmpty()) {
            val bytes = text.toByteArray(Charsets.UTF_8)
            if (bytes.size <= MAX_CLIP_BYTES) {
                return ClipboardPayload("text/plain", bytes, sensitive = false)
            }
        }
        return null
    }

    fun applyIncomingClipboard(context: Context, mimeType: String, data: ByteArray) {
        if (data.isEmpty() || data.size > MAX_CLIP_BYTES) return
        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        if (mimeType.startsWith("text/")) {
            val text = String(data, Charsets.UTF_8)
            cm.setPrimaryClip(ClipData.newPlainText("PhoneBridge", text))
            return
        }
        if (mimeType.startsWith("image/")) {
            val ext = when (mimeType.lowercase()) {
                "image/png" -> "png"
                "image/webp" -> "webp"
                else -> "jpg"
            }
            val dir = File(context.cacheDir, "clipboard").apply { mkdirs() }
            val outFile = File(dir, "remote_clip.$ext")
            outFile.writeBytes(data)
            val uri = FileProvider.getUriForFile(
                context,
                "${context.packageName}.fileprovider",
                outFile,
            )
            cm.setPrimaryClip(ClipData.newUri(context.contentResolver, "PhoneBridge Image", uri))
        }
    }

    private fun isSensitiveDescription(desc: ClipDescription): Boolean {
        val extras = desc.extras
        if (extras != null) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE, false)
            ) {
                return true
            }
            if (extras.getBoolean("android.content.extra.IS_SENSITIVE", false)) {
                return true
            }
        }
        for (i in 0 until desc.mimeTypeCount) {
            val m = desc.getMimeType(i).lowercase()
            if (m.contains("password")) return true
        }
        return false
    }

    private fun readClipForeground(context: Context): ClipData? = runCatching {
        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        cm?.primaryClip
    }.getOrNull()

    @SuppressLint("PrivateApi")
    private fun readClipViaShizuku(): ClipData? = runCatching {
        val raw = SystemServiceHelper.getSystemService("clipboard") ?: return null
        val wrapped = ShizukuBinderWrapper(raw)
        val stubClass = Class.forName("android.content.IClipboard\$Stub")
        val iClipboard = stubClass.getMethod("asInterface", IBinder::class.java).invoke(null, wrapped)
            ?: return null
        val method = iClipboard.javaClass.methods.firstOrNull { it.name == "getPrimaryClip" }
            ?: return null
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
        method.invoke(iClipboard, *args) as? ClipData
    }.getOrNull()

    private fun resolveUriMime(context: Context, desc: ClipDescription, uri: Uri): String {
        val resolved = runCatching { context.contentResolver.getType(uri) }.getOrNull()
        if (!resolved.isNullOrBlank() && resolved != "*/*") return resolved
        for (i in 0 until desc.mimeTypeCount) {
            val m = desc.getMimeType(i)
            if (m.startsWith("image/")) return m
        }
        return "image/png"
    }

    private fun readUriBytesApp(context: Context, uri: Uri): ByteArray? = runCatching {
        context.contentResolver.openInputStream(uri)?.use { inp ->
            val buf = inp.readBytes()
            if (buf.size <= MAX_CLIP_BYTES) buf else null
        }
    }.getOrNull()

    @SuppressLint("PrivateApi")
    private fun readUriBytesShizuku(uri: Uri): ByteArray? = runCatching {
        val authority = uri.authority ?: return null
        val amBinder = ShizukuBinderWrapper(SystemServiceHelper.getSystemService("activity") ?: return null)
        val amStub = Class.forName("android.app.IActivityManager\$Stub")
        val am = amStub.getMethod("asInterface", IBinder::class.java).invoke(null, amBinder) ?: return null
        val getProvider = am.javaClass.methods.firstOrNull { it.name == "getContentProviderExternal" }
            ?: return null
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
        val holder = getProvider.invoke(am, *gpArgs) ?: return null
        val provider = holder.javaClass.getField("provider").get(holder) ?: return null
        try {
            val iInterface = provider as android.os.IInterface
            val wrappedProvider = ShizukuBinderWrapper(iInterface.asBinder())
            val cpNative = Class.forName("android.content.ContentProviderNative")
            val cp = cpNative.getMethod("asInterface", IBinder::class.java).invoke(null, wrappedProvider)
                ?: return null
            val openAsset = cp.javaClass.methods.firstOrNull { it.name == "openAssetFile" } ?: return null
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
                ?: return null
            afd.use {
                ParcelFileDescriptor.AutoCloseInputStream(it.parcelFileDescriptor).use { input ->
                    val bytes = input.readBytes()
                    if (bytes.size <= MAX_CLIP_BYTES) bytes else null
                }
            }
        } finally {
            val removeProvider = am.javaClass.methods.firstOrNull {
                it.name == "removeContentProviderExternalAsUser"
            } ?: am.javaClass.methods.firstOrNull { it.name == "removeContentProviderExternal" }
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
    }.getOrNull()
}

