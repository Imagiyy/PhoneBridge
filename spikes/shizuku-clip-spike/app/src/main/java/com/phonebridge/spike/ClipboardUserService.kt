package com.phonebridge.spike

import android.annotation.SuppressLint
import android.content.ClipData
import android.content.Context
import android.net.Uri
import android.os.IBinder
import android.os.Process
import androidx.annotation.Keep
import kotlin.system.exitProcess

@Keep
class ClipboardUserService : IClipboardSpikeService.Stub {
    private val serviceContext: Context?

    @Keep
    constructor(context: Context) : super() {
        this.serviceContext = context
    }

    @Keep
    constructor() : super() {
        this.serviceContext = null
    }

    override fun destroy() {
        exitProcess(0)
    }

    @SuppressLint("PrivateApi", "DiscouragedPrivateApi")
    override fun readClipboardSummary(): String {
        val uid = Process.myUid()
        return try {
            val smClass = Class.forName("android.os.ServiceManager")
            val getService = smClass.getMethod("getService", String::class.java)
            val rawBinder = getService.invoke(null, "clipboard") as? IBinder
                ?: return "uid=$uid error=clipboard_service_null"

            val stubClass = Class.forName("android.content.IClipboard\$Stub")
            val asInterface = stubClass.getMethod("asInterface", IBinder::class.java)
            val iClipboard = asInterface.invoke(null, rawBinder)
                ?: return "uid=$uid error=IClipboard_asInterface_null"

            val clip = invokeGetPrimaryClip(iClipboard)
                ?: return "uid=$uid clipPresent=false"

            val desc = clip.description
            val mimeTypes = (0 until desc.mimeTypeCount).joinToString(",") { desc.getMimeType(it) }
            val count = clip.itemCount
            if (count == 0) {
                return "uid=$uid clipPresent=true mimeTypes=[$mimeTypes] itemCount=0"
            }

            val item = clip.getItemAt(0)
            val text = item.text
            val uri = item.uri

            // Never include raw clipboard text or image bytes in logs or return strings.
            val textSummary = if (text != null) "textPresent=true textLen=${text.length}" else "textPresent=false textLen=0"
            val uriSummary = if (uri != null) readUriMeta(uri) else "uriPresent=false"
            "uid=$uid clipPresent=true mimeTypes=[$mimeTypes] itemCount=$count $textSummary $uriSummary"
        } catch (t: Throwable) {
            val cause = t.cause ?: t
            "uid=$uid error=${cause.javaClass.simpleName}:${cause.message}"
        }
    }

    @SuppressLint("PrivateApi")
    private fun invokeGetPrimaryClip(iClipboard: Any): ClipData? {
        val method = iClipboard.javaClass.methods.firstOrNull { it.name == "getPrimaryClip" }
            ?: error("IClipboard.getPrimaryClip not found")
        val params = method.parameterTypes
        val args = arrayOfNulls<Any?>(params.size)
        var stringIdx = 0
        var intIdx = 0
        for (i in params.indices) {
            when (params[i]) {
                String::class.java -> {
                    args[i] = if (stringIdx == 0) "com.android.shell" else null
                    stringIdx++
                }
                Int::class.javaPrimitiveType, Int::class.javaObjectType -> {
                    args[i] = 0
                    intIdx++
                }
                Boolean::class.javaPrimitiveType, Boolean::class.javaObjectType -> {
                    args[i] = false
                }
                else -> args[i] = null
            }
        }
        return method.invoke(iClipboard, *args) as? ClipData
    }

    @SuppressLint("PrivateApi")
    private fun resolveContext(): Context? {
        if (serviceContext != null) return serviceContext
        return try {
            val atClass = Class.forName("android.app.ActivityThread")
            val current = atClass.getMethod("currentActivityThread").invoke(null)
            atClass.getMethod("getSystemContext").invoke(current) as? Context
        } catch (_: Throwable) {
            null
        }
    }

    private fun readUriMeta(uri: Uri): String {
        val ctx = resolveContext() ?: return "uriPresent=true uriScheme=${uri.scheme} imageReadOk=false imageError=no_context"
        return try {
            val bytes = ctx.contentResolver.openInputStream(uri)?.use { input ->
                val buf = ByteArray(8192)
                var total = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    total += n
                }
                total
            }
            if (bytes != null) {
                "uriPresent=true uriScheme=${uri.scheme} imageReadOk=true imageBytes=$bytes"
            } else {
                "uriPresent=true uriScheme=${uri.scheme} imageReadOk=false imageError=null_stream"
            }
        } catch (t: Throwable) {
            "uriPresent=true uriScheme=${uri.scheme} imageReadOk=false imageError=${t.javaClass.simpleName}:${t.message}"
        }
    }
}

