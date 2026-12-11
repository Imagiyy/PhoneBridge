package com.phonebridge.android

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import uniffi.phonebridge_ffi.generateIdentityBlob
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Stores the 64-byte Rust identity secret encrypted with an Android Keystore AES-256-GCM key.
 */
object IdentityStore {
    private const val KEY_ALIAS = "phonebridge_identity_wrap_v1"
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val FILE_NAME = "identity.enc"
    private const val GCM_IV_LEN = 12
    private const val GCM_TAG_BITS = 128

    fun loadOrCreateSecretBlob(context: Context): ByteArray {
        val file = File(context.filesDir, FILE_NAME)
        val key = getOrCreateAesKey()
        if (file.exists()) {
            val data = file.readBytes()
            if (data.size > GCM_IV_LEN) {
                val iv = data.copyOfRange(0, GCM_IV_LEN)
                val ciphertext = data.copyOfRange(GCM_IV_LEN, data.size)
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, iv))
                return cipher.doFinal(ciphertext)
            }
        }

        val secretBlob = generateIdentityBlob()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(secretBlob)
        file.writeBytes(iv + ciphertext)
        return secretBlob
    }

    private fun getOrCreateAesKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = ks.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) return existing

        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        gen.init(spec)
        return gen.generateKey()
    }
}

