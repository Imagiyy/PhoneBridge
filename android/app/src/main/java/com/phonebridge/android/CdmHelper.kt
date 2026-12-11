package com.phonebridge.android

import android.companion.AssociationInfo
import android.companion.AssociationRequest
import android.companion.CompanionDeviceManager
import android.content.Context
import android.content.IntentSender
import android.os.Build
import android.os.Handler
import android.os.Looper

object CdmHelper {
    fun hasAssociations(context: Context): Boolean {
        val cdm = context.getSystemService(CompanionDeviceManager::class.java) ?: return false
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            cdm.myAssociations.isNotEmpty()
        } else {
            @Suppress("DEPRECATION")
            cdm.associations.isNotEmpty()
        }
    }

    fun requestAssociation(
        context: Context,
        onIntentSender: (IntentSender) -> Unit,
        onAssociated: () -> Unit,
        onError: (String) -> Unit,
    ) {
        val cdm = context.getSystemService(CompanionDeviceManager::class.java)
        if (cdm == null) {
            onError("CompanionDeviceManager unavailable")
            return
        }
        val request = AssociationRequest.Builder()
            .setSingleDevice(false)
            .build()

        val callback = object : CompanionDeviceManager.Callback() {
            override fun onAssociationPending(intentSender: IntentSender) {
                onIntentSender(intentSender)
            }

            @Deprecated("Deprecated in API 33")
            override fun onDeviceFound(chooserLauncher: IntentSender) {
                onIntentSender(chooserLauncher)
            }

            override fun onAssociationCreated(associationInfo: AssociationInfo) {
                onAssociated()
            }

            override fun onFailure(error: CharSequence?) {
                onError(error?.toString() ?: "CDM association failed")
            }
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            cdm.associate(request, context.mainExecutor, callback)
        } else {
            cdm.associate(request, callback, Handler(Looper.getMainLooper()))
        }
    }
}

