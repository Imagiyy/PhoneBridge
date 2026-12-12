package com.phonebridge.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import android.provider.ContactsContract
import android.provider.Telephony
import android.telephony.SmsManager
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.phonebridge_ffi.ContactItem
import uniffi.phonebridge_ffi.SmsMessageEntry
import uniffi.phonebridge_ffi.SmsThreadItem

object SmsContactsHelper {
    val REQUIRED_CALLS_SMS_PERMS = arrayOf(
        Manifest.permission.READ_CONTACTS,
        Manifest.permission.READ_SMS,
        Manifest.permission.RECEIVE_SMS,
        Manifest.permission.SEND_SMS,
    )

    fun hasContactsPermission(context: Context): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.READ_CONTACTS) ==
            PackageManager.PERMISSION_GRANTED

    fun hasSmsReadPermission(context: Context): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.READ_SMS) ==
            PackageManager.PERMISSION_GRANTED

    fun hasSmsSendPermission(context: Context): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.SEND_SMS) ==
            PackageManager.PERMISSION_GRANTED

    fun hasAllPermissions(context: Context): Boolean =
        REQUIRED_CALLS_SMS_PERMS.all {
            ContextCompat.checkSelfPermission(context, it) == PackageManager.PERMISSION_GRANTED
        }

    fun normalizeDigits(raw: String): String =
        raw.filter { it.isDigit() }

    private fun numbersMatch(a: String, b: String): Boolean {
        val da = normalizeDigits(a)
        val db = normalizeDigits(b)
        if (da.isEmpty() || db.isEmpty()) return false
        if (da == db) return true
        val suffix = minOf(da.length, db.length, 10)
        return suffix >= 7 && da.takeLast(suffix) == db.takeLast(suffix)
    }

    fun readContacts(context: Context, maxCount: Int = 1000): List<ContactItem> {
        if (!hasContactsPermission(context)) return emptyList()
        val items = mutableListOf<ContactItem>()
        val seen = HashSet<String>()
        val projection = arrayOf(
            ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME,
            ContactsContract.CommonDataKinds.Phone.NUMBER,
        )
        runCatching {
            context.contentResolver.query(
                ContactsContract.CommonDataKinds.Phone.CONTENT_URI,
                projection,
                null,
                null,
                "${ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME} ASC",
            )?.use { cursor ->
                val nameIdx = cursor.getColumnIndex(ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME)
                val numIdx = cursor.getColumnIndex(ContactsContract.CommonDataKinds.Phone.NUMBER)
                while (cursor.moveToNext() && items.size < maxCount) {
                    val rawName = if (nameIdx >= 0) cursor.getString(nameIdx).orEmpty() else ""
                    val rawNum = if (numIdx >= 0) cursor.getString(numIdx).orEmpty() else ""
                    val digits = normalizeDigits(rawNum)
                    if (digits.isEmpty()) continue
                    val key = "${rawName.trim()}|$digits"
                    if (seen.add(key)) {
                        items.add(
                            ContactItem(
                                displayName = rawName.trim().ifEmpty { rawNum.trim() },
                                phoneNumber = rawNum.trim(),
                            ),
                        )
                    }
                }
            }
        }
        return items
    }

    fun readSmsThreads(
        context: Context,
        contacts: List<ContactItem>,
        limit: Int = 40,
    ): List<SmsThreadItem> {
        if (!hasSmsReadPermission(context)) return emptyList()
        val threads = LinkedHashMap<Long, SmsThreadItem>()
        val unreadCounts = HashMap<Long, Int>()
        val projection = arrayOf(
            Telephony.Sms.THREAD_ID,
            Telephony.Sms.ADDRESS,
            Telephony.Sms.BODY,
            Telephony.Sms.DATE,
            Telephony.Sms.READ,
        )
        runCatching {
            context.contentResolver.query(
                Telephony.Sms.CONTENT_URI,
                projection,
                null,
                null,
                "${Telephony.Sms.DATE} DESC",
            )?.use { c ->
                val tidIdx = c.getColumnIndex(Telephony.Sms.THREAD_ID)
                val addrIdx = c.getColumnIndex(Telephony.Sms.ADDRESS)
                val bodyIdx = c.getColumnIndex(Telephony.Sms.BODY)
                val dateIdx = c.getColumnIndex(Telephony.Sms.DATE)
                val readIdx = c.getColumnIndex(Telephony.Sms.READ)
                var scanned = 0
                while (c.moveToNext() && scanned < 2500) {
                    scanned++
                    val tid = if (tidIdx >= 0) c.getLong(tidIdx) else -1L
                    if (tid < 0L) continue
                    val isRead = if (readIdx >= 0) c.getInt(readIdx) != 0 else true
                    if (!isRead) {
                        unreadCounts[tid] = (unreadCounts[tid] ?: 0) + 1
                    }
                    if (!threads.containsKey(tid) && threads.size < limit) {
                        val addr = if (addrIdx >= 0) c.getString(addrIdx).orEmpty().trim() else ""
                        val body = if (bodyIdx >= 0) c.getString(bodyIdx).orEmpty() else ""
                        val date = if (dateIdx >= 0) c.getLong(dateIdx) else 0L
                        val contactName = contacts.firstOrNull { numbersMatch(it.phoneNumber, addr) }?.displayName ?: ""
                        threads[tid] = SmsThreadItem(
                            threadId = tid,
                            address = addr,
                            contactName = contactName,
                            snippet = body.replace('\n', ' ').take(140),
                            dateMs = date,
                            unreadCount = 0u,
                        )
                    }
                }
            }
        }
        return threads.values.map { t ->
            t.copy(unreadCount = (unreadCounts[t.threadId] ?: 0).coerceAtLeast(0).toUInt())
        }
    }

    fun readSmsMessages(context: Context, threadId: Long, limit: Int = 50): List<SmsMessageEntry> {
        if (!hasSmsReadPermission(context)) return emptyList()
        val out = mutableListOf<SmsMessageEntry>()
        val projection = arrayOf(
            Telephony.Sms._ID,
            Telephony.Sms.THREAD_ID,
            Telephony.Sms.ADDRESS,
            Telephony.Sms.BODY,
            Telephony.Sms.DATE,
            Telephony.Sms.TYPE,
            Telephony.Sms.READ,
        )
        runCatching {
            context.contentResolver.query(
                Telephony.Sms.CONTENT_URI,
                projection,
                "${Telephony.Sms.THREAD_ID} = ?",
                arrayOf(threadId.toString()),
                "${Telephony.Sms.DATE} DESC",
            )?.use { c ->
                val idIdx = c.getColumnIndex(Telephony.Sms._ID)
                val addrIdx = c.getColumnIndex(Telephony.Sms.ADDRESS)
                val bodyIdx = c.getColumnIndex(Telephony.Sms.BODY)
                val dateIdx = c.getColumnIndex(Telephony.Sms.DATE)
                val typeIdx = c.getColumnIndex(Telephony.Sms.TYPE)
                val readIdx = c.getColumnIndex(Telephony.Sms.READ)
                while (c.moveToNext() && out.size < limit) {
                    val id = if (idIdx >= 0) c.getLong(idIdx) else 0L
                    val addr = if (addrIdx >= 0) c.getString(addrIdx).orEmpty() else ""
                    val body = if (bodyIdx >= 0) c.getString(bodyIdx).orEmpty() else ""
                    val date = if (dateIdx >= 0) c.getLong(dateIdx) else 0L
                    val type = if (typeIdx >= 0) c.getInt(typeIdx) else Telephony.Sms.MESSAGE_TYPE_INBOX
                    val read = if (readIdx >= 0) c.getInt(readIdx) != 0 else true
                    val outgoing = type != Telephony.Sms.MESSAGE_TYPE_INBOX
                    out.add(
                        SmsMessageEntry(
                            id = id,
                            threadId = threadId,
                            address = addr,
                            body = body,
                            dateMs = date,
                            outgoing = outgoing,
                            read = read,
                        ),
                    )
                }
            }
        }
        out.reverse()
        return out
    }

    @SuppressLint("UnspecifiedRegisterReceiverFlag")
    suspend fun sendSms(
        context: Context,
        requestId: String,
        address: String,
        body: String,
    ): Pair<Boolean, String> {
        if (!hasSmsSendPermission(context)) {
            return false to "SEND_SMS permission is not granted on phone"
        }
        val mgr = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            context.getSystemService(SmsManager::class.java)
        } else {
            @Suppress("DEPRECATION")
            SmsManager.getDefault()
        } ?: return false to "SmsManager unavailable"

        val parts = mgr.divideMessage(body)
        if (parts.isNullOrEmpty()) {
            return false to "SMS body is empty"
        }

        val action = "${context.packageName}.SMS_SENT.$requestId"
        val deferred = CompletableDeferred<Pair<Boolean, String>>()
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(ctx: Context?, intent: Intent?) {
                val res = when (resultCode) {
                    Activity.RESULT_OK -> true to "SMS sent"
                    SmsManager.RESULT_ERROR_GENERIC_FAILURE -> false to "SMS failed (carrier/generic error)"
                    SmsManager.RESULT_ERROR_NO_SERVICE -> false to "SMS failed (no cellular service)"
                    SmsManager.RESULT_ERROR_RADIO_OFF -> false to "SMS failed (cellular radio off)"
                    else -> false to "SMS failed (code $resultCode)"
                }
                if (!deferred.isCompleted) deferred.complete(res)
            }
        }

        val filter = IntentFilter(action)
        ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)

        return try {
            val piFlags = PendingIntent.FLAG_ONE_SHOT or PendingIntent.FLAG_IMMUTABLE
            val sentIntent = PendingIntent.getBroadcast(
                context,
                requestId.hashCode(),
                Intent(action).setPackage(context.packageName),
                piFlags,
            )
            if (parts.size == 1) {
                mgr.sendTextMessage(address, null, parts[0], sentIntent, null)
            } else {
                val sentList = ArrayList<PendingIntent?>(parts.size).apply {
                    for (i in 0 until parts.size - 1) add(null)
                    add(sentIntent)
                }
                mgr.sendMultipartTextMessage(address, null, parts, sentList, null)
            }
            withTimeoutOrNull(7000L) { deferred.await() }
                ?: (true to "SMS queued to carrier")
        } catch (t: Throwable) {
            false to (t.message ?: "Failed to send SMS")
        } finally {
            runCatching { context.unregisterReceiver(receiver) }
        }
    }

    fun applyCallAudioTarget(context: Context, target: String) {
        val am = context.getSystemService(AudioManager::class.java) ?: return
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                if (target == "phone") {
                    val phoneDev = am.availableCommunicationDevices.firstOrNull {
                        it.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE ||
                            it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
                    }
                    if (phoneDev != null) {
                        am.setCommunicationDevice(phoneDev)
                    } else {
                        am.clearCommunicationDevice()
                    }
                } else {
                    val btSco = am.availableCommunicationDevices.firstOrNull {
                        it.type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO
                    }
                    if (btSco != null) {
                        am.setCommunicationDevice(btSco)
                    } else {
                        am.clearCommunicationDevice()
                    }
                }
            } else {
                @Suppress("DEPRECATION")
                if (target == "phone") {
                    am.isBluetoothScoOn = false
                    am.stopBluetoothSco()
                } else {
                    am.startBluetoothSco()
                    am.isBluetoothScoOn = true
                }
            }
        }
    }
}

