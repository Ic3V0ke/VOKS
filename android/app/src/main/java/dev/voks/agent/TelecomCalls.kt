package dev.voks.agent

import android.Manifest
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.telecom.Call
import android.telecom.DisconnectCause
import android.telecom.TelecomManager
import android.telecom.VideoProfile
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

internal enum class PhoneCallState {
    IDLE, CONNECTING, DIALING, RINGING, ACTIVE, HOLDING, DISCONNECTING, DISCONNECTED, ERROR, UNKNOWN;

    companion object {
        fun fromTelecom(state: Int) = when (state) {
            Call.STATE_NEW, Call.STATE_CONNECTING, Call.STATE_SELECT_PHONE_ACCOUNT -> CONNECTING
            Call.STATE_DIALING, Call.STATE_PULLING_CALL -> DIALING
            Call.STATE_RINGING, Call.STATE_SIMULATED_RINGING -> RINGING
            Call.STATE_ACTIVE -> ACTIVE
            Call.STATE_HOLDING -> HOLDING
            Call.STATE_DISCONNECTING -> DISCONNECTING
            Call.STATE_DISCONNECTED -> DISCONNECTED
            else -> UNKNOWN
        }
    }
}

internal enum class PhoneDirection { INCOMING, OUTGOING, UNKNOWN }
internal enum class AudioTarget { PHONE, PC }

internal data class PhoneCall(
    val id: String,
    val direction: PhoneDirection,
    val number: String?,
    val name: String?,
    val account: String?,
    val state: PhoneCallState,
    val createdAt: Long,
    val connectedAt: Long? = null,
    val endedAt: Long? = null,
    val cause: String? = null,
    val hidden: Boolean = false,
    val hold: Boolean = false,
    val pickAccount: Boolean = false,
    val mutable: Boolean = true,
    val remote: Boolean = true,
    val audioTarget: AudioTarget = AudioTarget.PHONE,
    val audioBridgeState: String = "STOPPED",
    val muted: Boolean = true,
    val automaticPhoneAudio: Boolean = false,
) {
    fun json() = JSONObject().put("callId", id).put("direction", direction.name)
        .put("phoneNumber", number).put("contactName", name).put("phoneAccountId", account)
        .put("state", state.name).put("createdAt", createdAt).put("connectedAt", connectedAt)
        .put("endedAt", endedAt).put("disconnectCause", cause).put("hiddenNumber", hidden)
        .put("canHold", hold).put("selectAccount", pickAccount).put("canControl", mutable)
        .put("audioTarget", audioTarget.name).put("audioBridgeState", audioBridgeState)
        .put("muted", muted).put("automaticPhoneAudio", automaticPhoneAudio)
}

/** Telecom callbacks and every action on a Call run on the Android main looper. */
internal object TelecomCalls {
    private data class Tracked(
        val call: Call,
        val id: String,
        val firstSeen: Long,
        var target: AudioTarget = AudioTarget.PHONE,
        var muted: Boolean = true,
        var automaticPhoneAudio: Boolean = true,
        var endedAt: Long? = null,
        var connectedAt: Long? = null,
        var stopTone: Runnable? = null,
    )

    private data class Dial(
        val row: PhoneCall, val requestId: String,
        val expires: Long, var cancelled: Boolean = false,
    )

    private lateinit var context: Context
    private lateinit var directory: PhoneDirectory
    private val handler = Handler(Looper.getMainLooper())
    private val tracked = LinkedHashMap<Call, Tracked>()
    private var dial: Dial? = null
    private var ended: PhoneCall? = null
    private var service: VoksInCallService? = null
    private var audioBound: String? = null
    private var audioReady = false
    var changed: (() -> Unit)? = null

    fun init(app: Context) {
        if (!::context.isInitialized) {
            context = app.applicationContext
            directory = PhoneDirectory(context)
        }
    }

    private val callback = object : Call.Callback() {
        override fun onStateChanged(call: Call, state: Int) = update()
        override fun onDetailsChanged(call: Call, details: Call.Details) = update()
    }

    fun attach(owner: VoksInCallService) {
        init(owner)
        service = owner
    }

    fun detach(owner: VoksInCallService) {
        if (service != owner) return
        tracked.values.toList().forEach { untrack(it.call) }
        service = null
    }

    fun track(call: Call) {
        if (tracked.containsKey(call)) return
        val now = System.currentTimeMillis()
        val record = dial
        val details = call.details
        val placedRequest = details.intentExtras?.getString(PhoneDirectory.EXTRA_REQUEST)
            ?: details.intentExtras?.getBundle(TelecomManager.EXTRA_OUTGOING_CALL_EXTRAS)?.getString(PhoneDirectory.EXTRA_REQUEST)
            ?: details.extras?.getString(PhoneDirectory.EXTRA_REQUEST)
        val ownDial = record?.takeIf {
            it.expires > SystemClock.elapsedRealtime() && placedRequest == it.requestId
        }
        val item = Tracked(call, ownDial?.row?.id ?: UUID.randomUUID().toString(), now,
            ownDial?.row?.audioTarget ?: AudioTarget.PHONE, ownDial?.row?.muted ?: true, ownDial == null)
        tracked[call] = item
        call.registerCallback(callback, handler)
        if (ownDial != null) {
            dial = null
            if (ownDial.cancelled) call.disconnect()
        }
        update()
    }

    fun untrack(call: Call) {
        val item = tracked.remove(call) ?: return
        call.unregisterCallback(callback)
        stopDtmf(item)
        val final = row(item)
        ended = final.copy(state = PhoneCallState.DISCONNECTED, endedAt = final.endedAt ?: System.currentTimeMillis(),
            audioTarget = AudioTarget.PHONE, audioBridgeState = "STOPPED")
        update()
    }

    private fun row(item: Tracked): PhoneCall {
        val details = item.call.details
        val state = PhoneCallState.fromTelecom(details.state)
        val hasNumber = details.handlePresentation == TelecomManager.PRESENTATION_ALLOWED
        val number = details.handle?.takeIf { it.scheme == "tel" && hasNumber }?.schemeSpecificPart?.take(48)
        val account = details.accountHandle?.let(directory::accountId)
        val emergencyProperties = Call.Details.PROPERTY_NETWORK_IDENTIFIED_EMERGENCY_CALL or Call.Details.PROPERTY_EMERGENCY_CALLBACK_MODE
        val localOnly = details.callProperties and emergencyProperties != 0 || details.handle?.scheme == "sip" ||
            (number != null && runCatching { directory.isEmergency(number) }.getOrDefault(true))
        val direction = when (details.callDirection) {
            Call.Details.DIRECTION_INCOMING -> PhoneDirection.INCOMING
            Call.Details.DIRECTION_OUTGOING -> PhoneDirection.OUTGOING
            else -> PhoneDirection.UNKNOWN
        }
        if (item.connectedAt == null && (state == PhoneCallState.ACTIVE || state == PhoneCallState.HOLDING)) {
            item.connectedAt = details.connectTimeMillis.takeIf { it > 0 } ?: System.currentTimeMillis()
        }
        if (state == PhoneCallState.DISCONNECTED && item.endedAt == null) item.endedAt = System.currentTimeMillis()
        return PhoneCall(
            id = item.id, direction = direction, number = number,
            name = if (hasNumber) details.contactDisplayName?.take(72) else null,
            account = account, state = state, createdAt = details.creationTimeMillis.takeIf { it > 0 } ?: item.firstSeen,
            connectedAt = item.connectedAt, endedAt = item.endedAt,
            cause = if (state == PhoneCallState.DISCONNECTED) disconnectLabel(details.disconnectCause, item.connectedAt != null) else null,
            hidden = !hasNumber, hold = details.can(Call.Details.CAPABILITY_HOLD),
            pickAccount = details.state == Call.STATE_SELECT_PHONE_ACCOUNT,
            mutable = !details.hasProperty(Call.Details.PROPERTY_IS_EXTERNAL_CALL),
            remote = !localOnly && (account == null || accounts().any { it.id == account }),
            audioTarget = item.target,
            audioBridgeState = if (audioBound != item.id) "STOPPED" else if (audioReady) "RUNNING" else "STARTING",
            muted = item.muted, automaticPhoneAudio = item.automaticPhoneAudio,
        )
    }

    private fun pendingDial(): Dial? {
        val pending = dial ?: return null
        if (SystemClock.elapsedRealtime() < pending.expires) return pending
        dial = null
        ended = pending.row.copy(state = PhoneCallState.ERROR, endedAt = System.currentTimeMillis(), cause = "DIAL_TIMEOUT",
            audioTarget = AudioTarget.PHONE)
        return null
    }

    private fun update() {
        val bound = audioBound
        if (bound != null && !allowsPcAudio(bound)) {
            val reason = when (tracked.values.find { it.id == bound }?.call?.details?.state) {
                null, Call.STATE_DISCONNECTING, Call.STATE_DISCONNECTED -> AudioEndReason.CALL_ENDED
                else -> AudioEndReason.STOPPED
            }
            BridgeService.finishBoundAudio(bound, reason)
        }
        service?.updateNotification()
        changed?.invoke()
        AgentUpdates.post()
    }

    fun liveCalls(): List<PhoneCall> = tracked.values.map(::row) + listOfNotNull(pendingDial()?.let {
        if (it.cancelled) it.row.copy(state = PhoneCallState.DISCONNECTING) else it.row
    })

    fun accounts(refresh: Boolean = false): List<SimAccount> = if (context.isVoksDialer()) {
        runCatching { directory.accounts(refresh) }.getOrDefault(emptyList())
    } else emptyList()

    fun contacts(query: String, offset: Int) = directory.contacts(query, offset)

    fun snapshot(controlsReady: Boolean): JSONObject {
        val role = context.isVoksDialer()
        val calls = if (role) liveCalls().filter { it.remote }.take(4) else emptyList()
        val recent = ended?.takeIf { it.remote && System.currentTimeMillis() - (it.endedAt ?: 0) < 12_000 &&
            calls.none { call -> call.id == it.id } }
        return JSONObject().put("protocolVersion", 2).put("dialerRole", role)
            .put("model", android.os.Build.MODEL).put("androidRelease", android.os.Build.VERSION.RELEASE)
            .put("phonePermission", context.hasPermission(Manifest.permission.READ_PHONE_STATE) && context.hasPermission(Manifest.permission.CALL_PHONE))
            .put("contactsPermission", context.hasPermission(Manifest.permission.READ_CONTACTS))
            .put("shizukuReady", controlsReady).put("simAccounts", JSONArray(accounts().map(SimAccount::json)))
            .put("calls", JSONArray((calls + listOfNotNull(recent.takeIf { role })).map(PhoneCall::json)))
    }

    fun dialRemote(number: String, preferredSim: String?, pc: Boolean, muted: Boolean, requestId: String): String {
        if (!context.isVoksDialer()) throw PhoneFault("DIALER_REQUIRED")
        if (!context.hasPermission(Manifest.permission.READ_PHONE_STATE)) throw PhoneFault("PHONE_PERMISSION_REQUIRED")
        val clean = dialNumber(number) ?: throw PhoneFault("INVALID_NUMBER")
        if (directory.isEmergency(clean)) throw PhoneFault("EMERGENCY_USE_PHONE")
        if (liveCalls().any { it.state !in setOf(PhoneCallState.DISCONNECTED, PhoneCallState.ERROR) }) throw PhoneFault("CALL_ALREADY_PRESENT")
        val sims = accounts(true)
        if (sims.isEmpty()) throw PhoneFault("NO_SIM")
        val sim = preferredSim?.let { id -> sims.find { it.id == id } ?: throw PhoneFault("SIM_UNAVAILABLE") }
            ?: sims.singleOrNull() ?: throw PhoneFault("SELECT_SIM")
        directory.checkConnection(sim)
        val call = PhoneCall(UUID.randomUUID().toString(), PhoneDirection.OUTGOING, clean, null, sim.id,
            PhoneCallState.CONNECTING, System.currentTimeMillis(),
            audioTarget = if (pc) AudioTarget.PC else AudioTarget.PHONE, muted = muted)
        dial = Dial(call, requestId, SystemClock.elapsedRealtime() + 20_000)
        try { directory.place(clean, sim, requestId) } catch (error: Exception) { dial = null; throw error }
        update()
        return call.id
    }

    fun dialLocal(number: String, sim: String?) {
        val clean = dialNumber(number) ?: throw PhoneFault("INVALID_NUMBER")
        directory.place(clean, accounts(true).find { it.id == sim }.takeUnless { directory.isEmergency(clean) })
    }

    fun selectLocalAccount(id: String, sim: SimAccount) {
        tracked.values.find { it.id == id }?.call?.phoneAccountSelected(sim.handle, false)
    }

    fun setLocalMuted(muted: Boolean) { service?.setMuted(muted) }

    @Suppress("DEPRECATION")
    fun speaker(enabled: Boolean) { service?.setAudioRoute(if (enabled) android.telecom.CallAudioState.ROUTE_SPEAKER else android.telecom.CallAudioState.ROUTE_WIRED_OR_EARPIECE) }

    fun operate(id: String, action: String, remote: Boolean, pc: Boolean = false, muted: Boolean = true, digit: Char? = null) {
        val currentDial = pendingDial()
        if (currentDial?.row?.id == id && action == "CALL_HANGUP") {
            currentDial.cancelled = true
            dial = currentDial.copy(row = currentDial.row.copy(audioTarget = AudioTarget.PHONE))
            update()
            return
        }
        val item = tracked.values.find { it.id == id } ?: throw PhoneFault("CALL_NOT_FOUND")
        val call = item.call
        val row = row(item)
        if (!row.mutable || (remote && !row.remote)) throw PhoneFault("CALL_LOCAL_ONLY")
        when (action) {
            "CALL_ANSWER" -> {
                requireState(row, PhoneCallState.RINGING)
                call.answer(VideoProfile.STATE_AUDIO_ONLY)
                target(item, pc && !otherPcCall(item), muted)
                item.automaticPhoneAudio = !remote
            }
            "CALL_REJECT" -> { requireState(row, PhoneCallState.RINGING); call.reject(false, null) }
            "CALL_HANGUP" -> {
                requireState(row, PhoneCallState.CONNECTING, PhoneCallState.DIALING, PhoneCallState.ACTIVE, PhoneCallState.HOLDING)
                call.disconnect()
                if (audioBound == id) BridgeService.finishBoundAudio(id, AudioEndReason.CALL_ENDED)
                target(item, false, true)
            }
            "CALL_HOLD" -> {
                requireState(row, PhoneCallState.ACTIVE)
                if (!row.hold) throw PhoneFault("HOLD_UNSUPPORTED")
                call.hold()
            }
            "CALL_RESUME" -> {
                requireState(row, PhoneCallState.HOLDING)
                if (!row.hold) throw PhoneFault("HOLD_UNSUPPORTED")
                call.unhold()
            }
            "CALL_SET_AUDIO_TARGET" -> {
                requireState(row, PhoneCallState.ACTIVE, PhoneCallState.HOLDING)
                target(item, pc, muted)
            }
            "AUDIO_SET_MUTE" -> {
                requireState(row, PhoneCallState.ACTIVE)
                if (item.target != AudioTarget.PC) throw PhoneFault("AUDIO_ON_PHONE")
                item.muted = muted
            }
            "CALL_SEND_DTMF" -> {
                requireState(row, PhoneCallState.ACTIVE)
                if (digit == null || digit !in "0123456789*#") throw PhoneFault("INVALID_DTMF")
                stopDtmf(item)
                call.playDtmfTone(digit)
                val stop = Runnable { stopDtmf(item) }
                item.stopTone = stop
                handler.postDelayed(stop, 140)
            }
            else -> throw PhoneFault("UNKNOWN_COMMAND")
        }
        update()
    }

    private fun otherPcCall(item: Tracked) = tracked.values.any {
        it !== item && it.target == AudioTarget.PC && row(it).state != PhoneCallState.DISCONNECTED
    }

    private fun target(item: Tracked, pc: Boolean, muted: Boolean) {
        if (pc && otherPcCall(item)) throw PhoneFault("PC_AUDIO_BUSY")
        item.target = if (pc) AudioTarget.PC else AudioTarget.PHONE
        item.muted = muted
        item.automaticPhoneAudio = false
    }

    fun controlLost() {
        audioBound?.let { BridgeService.finishBoundAudio(it, AudioEndReason.CONTROL_CONNECTION_LOST) }
        dial = dial?.let { pending -> pending.copy(row = pending.row.copy(audioTarget = AudioTarget.PHONE, muted = true)) }
        tracked.values.forEach { if (it.target == AudioTarget.PC) target(it, false, true) }
        update()
    }

    fun allowsPcAudio(id: String) = context.isVoksDialer() && tracked.values.find { it.id == id }?.let {
        val call = row(it)
        call.state == PhoneCallState.ACTIVE && call.remote && it.target == AudioTarget.PC
    } == true

    fun audioBound(id: String?, ready: Boolean = false) {
        audioBound = id
        audioReady = ready
        update()
    }

    private fun requireState(row: PhoneCall, vararg states: PhoneCallState) {
        if (row.state !in states) throw PhoneFault("CALL_STATE_CHANGED")
    }

    private fun stopDtmf(item: Tracked) {
        val stop = item.stopTone ?: return
        handler.removeCallbacks(stop)
        item.stopTone = null
        item.call.stopDtmfTone()
    }
}

private fun disconnectLabel(cause: DisconnectCause, connected: Boolean) = when (cause.code) {
    DisconnectCause.BUSY -> "BUSY"
    DisconnectCause.REJECTED -> "REJECTED"
    DisconnectCause.MISSED -> "NO_ANSWER"
    DisconnectCause.CANCELED -> "CANCELLED"
    DisconnectCause.LOCAL -> "LOCAL_HANGUP"
    DisconnectCause.REMOTE -> if (connected) "REMOTE_HANGUP" else "REMOTE_BEFORE_CONNECT"
    DisconnectCause.ERROR -> when (cause.reason.orEmpty().substringAfterLast(",").trim()) {
        "OUT_OF_SERVICE", "POWER_OFF", "NOT_REGISTERED", "NOT_VALID" -> "NO_MOBILE_NETWORK"
        "UNOBTAINABLE_NUMBER", "NUMBER_UNREACHABLE" -> "UNREACHABLE"
        "TIMED_OUT", "NO_ANSWER_FROM_USER", "NO_USER_RESPONDING" -> "NO_ANSWER"
        else -> "TELECOM_ERROR"
    }
    DisconnectCause.RESTRICTED -> "CALL_RESTRICTED"
    DisconnectCause.OTHER -> "OTHER"
    else -> "UNKNOWN"
}
