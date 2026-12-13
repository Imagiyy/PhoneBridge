package com.phonebridge.android

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Build
import androidx.core.content.FileProvider
import java.io.File

data class ClipboardPayload(
    val mimeType: String,
    val data: ByteArray,
    val sensitive: Boolean,
)

/**
 * Standard Android clipboard reader/writer using `ClipboardManager` when foregrounded
 * (plus share-target fallback in `MainActivity`).
 *
 * Security: never logs clipboard contents; skips clips marked sensitive (`EXTRA_IS_SENSITIVE`).
 */
object ClipboardHelper {
    private const val MAX_CLIP_BYTES = 8 * 1024 * 1024

    fun readCurrentClipboard(context: Context, allowForegroundFallback: Boolean): ClipboardPayload? {
        if (!allowForegroundFallback) return null
        val clip = readClipForeground(context) ?: return null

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
}

