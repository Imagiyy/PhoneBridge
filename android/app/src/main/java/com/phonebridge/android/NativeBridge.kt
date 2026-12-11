package com.phonebridge.android

import android.content.Context

object NativeBridge {
    @Volatile
    private var loaded = false

    @JvmStatic
    external fun initAndroidContext(context: Context)

    fun ensureInitialized(context: Context) {
        if (loaded) return
        synchronized(this) {
            if (!loaded) {
                System.loadLibrary("phonebridge_ffi")
                initAndroidContext(context.applicationContext)
                loaded = true
            }
        }
    }
}

