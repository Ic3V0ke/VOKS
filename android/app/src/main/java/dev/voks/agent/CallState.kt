package dev.voks.agent

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioManager
import android.telecom.TelecomManager
import android.telephony.TelephonyManager
import org.json.JSONObject

internal data class CallSnapshot(
    val telecom: Finding,
    val telephony: Finding,
    val audioMode: Finding,
) {
    fun json() = JSONObject()
        .put("telecomInCall", telecom.json())
        .put("telephonyState", telephony.json())
        .put("audioMode", audioMode.json())

    fun gate(allowActiveCall: Boolean, redirectMode: Int?): Finding? {
        val mode = audioMode.value as? Int
        return activeCallGate(
            allowActiveCall,
            mode?.let { it == AudioManager.MODE_IN_CALL || it == redirectMode },
            telecom.value as? Boolean,
        )
    }
}

internal interface CallStateProvider {
    fun snapshot(): CallSnapshot
}

internal class AndroidCallState(
    private val context: Context,
    private val audio: AudioManager?,
) : CallStateProvider {
    @SuppressLint("MissingPermission")
    @Suppress("DEPRECATION")
    override fun snapshot() = CallSnapshot(
        telecom = measure("TelecomManager.isInCall") {
            val service = checkNotNull(context.getSystemService(TelecomManager::class.java))
            supported("TelecomManager.isInCall", service.isInCall)
        },
        telephony = measure("TelephonyManager.getCallState") {
            val service = checkNotNull(context.getSystemService(TelephonyManager::class.java))
            val state = when (service.callState) {
                TelephonyManager.CALL_STATE_IDLE -> "IDLE"
                TelephonyManager.CALL_STATE_RINGING -> "RINGING"
                TelephonyManager.CALL_STATE_OFFHOOK -> "OFFHOOK"
                else -> "UNKNOWN"
            }
            supported("TelephonyManager.getCallState", state)
        },
        audioMode = measure("AudioManager.getMode") {
            val mode = checkNotNull(audio).mode
            val name = when (mode) {
                AudioManager.MODE_NORMAL -> "MODE_NORMAL"
                AudioManager.MODE_RINGTONE -> "MODE_RINGTONE"
                AudioManager.MODE_IN_CALL -> "MODE_IN_CALL"
                AudioManager.MODE_IN_COMMUNICATION -> "MODE_IN_COMMUNICATION"
                else -> "AudioManager.getMode"
            }
            supported(name, mode)
        },
    )
}
