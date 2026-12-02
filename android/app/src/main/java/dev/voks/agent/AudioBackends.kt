package dev.voks.agent

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.lang.reflect.Method

internal interface CallAudioBackend {
    fun probe(request: AudioProbeRequest): JSONObject
    fun open(request: AudioProbeRequest, rate: Int): CallAudioEndpoints
}

internal class CallAudioEndpoints(val rx: AudioRecord, val tx: AudioTrack) : Closeable {
    override fun close() {
        try {
            runCatching { tx.pause() }
            runCatching { tx.flush() }
            tx.release()
        } finally {
            runCatching { rx.stop() }
            rx.release()
        }
    }
}

internal data class AudioProbeRequest(
    val context: Context,
    val audio: AudioManager,
    val permissions: Map<String, Finding>,
    val callGate: () -> Finding?,
)

internal data class RateResult(val rateHz: Int, val rx: Finding, val tx: Finding) {
    fun json() = JSONObject().put("rateHz", rateHz).put("rx", rx.json()).put("tx", tx.json())
}

internal val candidateRates = listOf(8000, 16000, 48000)

internal fun endpointStatus(results: List<RateResult>): ProbeStatus {
    if (results.any { it.rx.status == ProbeStatus.SUPPORTED && it.tx.status == ProbeStatus.SUPPORTED }) {
        return ProbeStatus.SUPPORTED
    }
    val statuses = results.flatMap { listOf(it.rx.status, it.tx.status) }.toSet()
    return listOf(
        ProbeStatus.ERROR, ProbeStatus.PERMISSION_DENIED, ProbeStatus.REQUIRES_ACTIVE_CALL, ProbeStatus.UNSUPPORTED,
    ).firstOrNull(statuses::contains) ?: ProbeStatus.NOT_TESTED
}

internal fun backendReport(finding: Finding, results: List<RateResult> = emptyList()): JSONObject =
    finding.json().put("endpointTests", JSONArray(results.map { it.json() }))
        .put("audioTransfer", ProbeStatus.NOT_TESTED.name)

private fun endpointReport(results: List<RateResult>) = backendReport(
    Finding(endpointStatus(results), "PCM16 mono endpoint initialization. No audio stream was started."),
    results,
)

private fun audioFormat(rate: Int, channelMask: Int) = AudioFormat.Builder()
    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
    .setSampleRate(rate)
    .setChannelMask(channelMask)
    .build()

private fun openPair(
    rate: Int, createRecord: () -> AudioRecord, createTrack: () -> AudioTrack,
): CallAudioEndpoints {
    val rx = createRecord()
    try {
        check(rx.state == AudioRecord.STATE_INITIALIZED && rx.channelCount == 1 && rx.sampleRate == rate &&
            rx.audioFormat == AudioFormat.ENCODING_PCM_16BIT) { "RX_FORMAT_REJECTED" }
        val tx = createTrack()
        try {
            check(tx.state == AudioTrack.STATE_INITIALIZED && tx.channelCount == 1 && tx.sampleRate == rate &&
                tx.audioFormat == AudioFormat.ENCODING_PCM_16BIT) { "TX_FORMAT_REJECTED" }
            return CallAudioEndpoints(rx, tx)
        } catch (error: Throwable) {
            tx.release()
            throw error
        }
    } catch (error: Throwable) {
        rx.release()
        throw error
    }
}

private fun probeEndpoints(
    request: AudioProbeRequest,
    openRx: (Int) -> AudioRecord,
    openTx: (Int) -> AudioTrack,
    checkRx: (AudioRecord) -> Finding,
    checkTx: (AudioTrack) -> Finding,
): JSONObject {
    request.callGate()?.let { return backendReport(it) }
    val results = candidateRates.map { rate ->
        var rx: AudioRecord? = null
        var tx: AudioTrack? = null
        try {
            // Hold the first endpoint open while allocating the second. Neither stream is started.
            val downlink = request.callGate() ?: measure("Could not initialize downlink at $rate Hz") {
                openRx(rate).also { rx = it }.let {
                    if (it.state == AudioRecord.STATE_INITIALIZED && it.sampleRate == rate && it.channelCount == 1) checkRx(it)
                    else Finding(ProbeStatus.UNSUPPORTED, "Downlink did not initialize at the requested PCM format.")
                }
            }
            val uplink = request.callGate() ?: measure("Could not initialize uplink at $rate Hz") {
                openTx(rate).also { tx = it }.let {
                    if (it.state == AudioTrack.STATE_INITIALIZED && it.sampleRate == rate && it.channelCount == 1) checkTx(it)
                    else Finding(ProbeStatus.UNSUPPORTED, "Uplink did not initialize at the requested PCM format.")
                }
            }
            RateResult(rate, downlink, uplink)
        } finally {
            try { tx?.release() } finally { rx?.release() }
        }
    }
    return endpointReport(results)
}

internal class DirectTelephonyRouting : CallAudioBackend {
    private val setTrackContext = findMethod(AudioTrack.Builder::class.java, "setContext", Context::class.java)

    @SuppressLint("MissingPermission")
    private fun openRx(request: AudioProbeRequest, rate: Int) =
        AudioRecord.Builder().setContext(request.context)
            .setAudioSource(MediaRecorder.AudioSource.VOICE_DOWNLINK)
            .setAudioFormat(audioFormat(rate, AudioFormat.CHANNEL_IN_MONO)).build()

    private fun openTx(request: AudioProbeRequest, rate: Int): AudioTrack {
        val builder = AudioTrack.Builder().setAudioAttributes(AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setAudioFormat(audioFormat(rate, AudioFormat.CHANNEL_OUT_MONO))
            .setTransferMode(AudioTrack.MODE_STREAM)
        setTrackContext?.invoke(builder, request.context)
        return builder.build()
    }

    override fun open(request: AudioProbeRequest, rate: Int): CallAudioEndpoints {
        check(request.permissions["CAPTURE_AUDIO_OUTPUT"]?.status == ProbeStatus.SUPPORTED) {
            "CAPTURE_AUDIO_OUTPUT_REQUIRED"
        }
        val source = checkNotNull(telephonyDevice(request.audio, AudioManager.GET_DEVICES_INPUTS)) { "RX_PORT_MISSING" }
        val sink = checkNotNull(telephonyDevice(request.audio, AudioManager.GET_DEVICES_OUTPUTS)) { "TX_PORT_MISSING" }
        return openPair(rate, { openRx(request, rate) }, { openTx(request, rate) }).also { pair ->
            try {
                check(pair.rx.setPreferredDevice(source)) { "RX_PREFERENCE_REJECTED" }
                check(pair.tx.setPreferredDevice(sink)) { "TX_PREFERENCE_REJECTED" }
            } catch (error: Throwable) {
                pair.close()
                throw error
            }
        }
    }

    @SuppressLint("MissingPermission")
    override fun probe(request: AudioProbeRequest): JSONObject {
        val audio = request.audio
        var txDevice: AudioDeviceInfo? = null
        var rxDevice: AudioDeviceInfo? = null
        val tx = measure("Enumerate TELEPHONY_TX") {
            txDevice = telephonyDevice(audio, AudioManager.GET_DEVICES_OUTPUTS)
            route(txDevice)
        }
        val rx = measure("Enumerate TELEPHONY_RX") {
            rxDevice = telephonyDevice(audio, AudioManager.GET_DEVICES_INPUTS)
            route(rxDevice)
        }
        val open = measure("Direct telephony diagnostic") {
            if (request.permissions["CAPTURE_AUDIO_OUTPUT"]?.status == ProbeStatus.PERMISSION_DENIED) {
                Finding(ProbeStatus.PERMISSION_DENIED, "Shell lacks CAPTURE_AUDIO_OUTPUT.")
            } else {
                supported("Endpoint probe attempted", probeEndpoints(
                    request,
                    openRx = { rate -> openRx(request, rate) },
                    openTx = { rate ->
                        if (txDevice == null) throw UnsupportedOperationException()
                        openTx(request, rate)
                    },
                    checkRx = { record ->
                        val requested = rxDevice?.let(record::setPreferredDevice)
                        supported(when (requested) {
                            true -> "VOICE_DOWNLINK initialized. TELEPHONY_RX preference accepted."
                            false -> "VOICE_DOWNLINK initialized. TELEPHONY_RX preference rejected."
                            null -> "VOICE_DOWNLINK initialized. TELEPHONY_RX port was not enumerated."
                        }, requested)
                    },
                    checkTx = { track ->
                        if (track.setPreferredDevice(checkNotNull(txDevice))) {
                            supported("TELEPHONY_TX preference accepted.")
                        } else Finding(ProbeStatus.UNSUPPORTED, "TELEPHONY_TX preference was rejected.")
                    },
                ))
            }
        }
        return ((open.value as? JSONObject) ?: backendReport(open))
            .put("telephonyTx", tx.json()).put("telephonyRx", rx.json())
            .put("audioTrackSetContext", methodFinding(setTrackContext).json())
    }

    private fun telephonyDevice(audio: AudioManager, flags: Int) =
        audio.getDevices(flags).firstOrNull { it.type == AudioDeviceInfo.TYPE_TELEPHONY }

    private fun route(device: AudioDeviceInfo?): Finding =
        if (device != null) supported("AudioManager exposes this telephony port.", JSONArray(device.sampleRates.toList()))
        else notTested("The port was not enumerated in the current audio mode.")
}

internal class CallRedirection : CallAudioBackend {
    private val manager = AudioManager::class.java
    private val query = findMethod(manager, "isPstnCallAudioInterceptable")
    private val rx = findMethod(manager, "getCallDownlinkExtractionAudioRecord", AudioFormat::class.java)
    private val tx = findMethod(manager, "getCallUplinkInjectionAudioTrack", AudioFormat::class.java)

    private fun openRx(request: AudioProbeRequest, rate: Int) =
        checkNotNull(rx) { "RX_METHOD_MISSING" }.invoke(request.audio, audioFormat(rate, AudioFormat.CHANNEL_IN_MONO)) as AudioRecord

    private fun openTx(request: AudioProbeRequest, rate: Int) =
        checkNotNull(tx) { "TX_METHOD_MISSING" }.invoke(request.audio, audioFormat(rate, AudioFormat.CHANNEL_OUT_MONO)) as AudioTrack

    override fun open(request: AudioProbeRequest, rate: Int): CallAudioEndpoints {
        check(request.permissions["CALL_AUDIO_INTERCEPTION"]?.status == ProbeStatus.SUPPORTED) {
            "CALL_AUDIO_INTERCEPTION_REQUIRED"
        }
        check(query?.invoke(request.audio) == true) { "PSTN_INTERCEPTION_UNAVAILABLE" }
        val mode = checkNotNull(audioConstant("CALL_REDIRECT_PSTN").value as? Int) { "PSTN_MODE_MISSING" }
        return openPair(rate, {
            attributedRecord(request, rate, mode)
        }, {
            attributedTrack(request, rate, mode)
        })
    }

    @SuppressLint("MissingPermission")
    private fun attributedRecord(request: AudioProbeRequest, rate: Int, mode: Int): AudioRecord {
        // The Android 14 AudioManager helper builds with default process attribution.
        // Keep the framework's PSTN flag and VOICE_DOWNLINK source with an explicit caller context.
        val builder = AudioRecord.Builder().setContext(request.context)
            .setAudioSource(MediaRecorder.AudioSource.VOICE_DOWNLINK)
            .setAudioFormat(audioFormat(rate, AudioFormat.CHANNEL_IN_MONO))
        builder.javaClass.getMethod("setCallRedirectionMode", Int::class.javaPrimitiveType).invoke(builder, mode)
        return builder.build()
    }

    private fun attributedTrack(request: AudioProbeRequest, rate: Int, mode: Int): AudioTrack {
        val usage = AudioAttributes::class.java.getDeclaredField("USAGE_CALL_ASSISTANT").getInt(null)
        val attributes = AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        attributes.javaClass.getMethod("setSystemUsage", Int::class.javaPrimitiveType).invoke(attributes, usage)
        val builder = AudioTrack.Builder().setAudioAttributes(attributes.build())
            .setAudioFormat(audioFormat(rate, AudioFormat.CHANNEL_OUT_MONO))
            .setTransferMode(AudioTrack.MODE_STREAM)
        builder.javaClass.getMethod("setContext", Context::class.java).invoke(builder, request.context)
        builder.javaClass.getMethod("setCallRedirectionMode", Int::class.javaPrimitiveType).invoke(builder, mode)
        return builder.build()
    }

    override fun probe(request: AudioProbeRequest): JSONObject {
        val methods = JSONObject().put("isPstnCallAudioInterceptable", methodFinding(query).json())
            .put("getCallDownlinkExtractionAudioRecord", methodFinding(rx).json())
            .put("getCallUplinkInjectionAudioTrack", methodFinding(tx).json())
            .put("CALL_REDIRECT_PSTN", audioConstant("CALL_REDIRECT_PSTN").json())
            .put("MODE_CALL_REDIRECT", audioConstant("MODE_CALL_REDIRECT").json())
        val interceptable = if (query == null) notTested("AudioManager method is unavailable.") else
            measure("Could not call isPstnCallAudioInterceptable") {
                supported("AudioManager.isPstnCallAudioInterceptable returned a result.", query.invoke(request.audio) as Boolean)
            }

        val gate = when {
            rx == null || tx == null -> Finding(ProbeStatus.UNSUPPORTED, "AudioManager lacks an endpoint method.")
            interceptable.status == ProbeStatus.PERMISSION_DENIED ||
                request.permissions["CALL_AUDIO_INTERCEPTION"]?.status == ProbeStatus.PERMISSION_DENIED ->
                Finding(ProbeStatus.PERMISSION_DENIED, "CALL_AUDIO_INTERCEPTION unavailable to the helper.")
            interceptable.value == false -> Finding(ProbeStatus.UNSUPPORTED, "Android reports PSTN interception unavailable.")
            else -> null
        }
        val result = if (gate != null) backendReport(gate) else {
            val attempt = measure("Call Redirection diagnostic") {
                supported("Endpoint probe attempted", probeEndpoints(
                    request,
                    openRx = { rate -> openRx(request, rate) },
                    openTx = { rate -> openTx(request, rate) },
                    checkRx = { supported("Downlink AudioRecord initialized.") },
                    checkTx = { supported("Uplink AudioTrack initialized.") },
                ))
            }
            (attempt.value as? JSONObject) ?: backendReport(attempt)
        }
        return result.put("methods", methods).put("isPstnCallAudioInterceptable", interceptable.json())
    }
}

internal fun audioConstant(name: String): Finding = measure("AudioManager.$name") {
    val field = AudioManager::class.java.getDeclaredField(name).apply { isAccessible = true }
    supported("AudioManager field available.", field.getInt(null))
}

private fun findMethod(type: Class<*>, name: String, vararg parameters: Class<*>): Method? =
    try { type.getMethod(name, *parameters) } catch (_: NoSuchMethodException) { null }

private fun methodFinding(method: Method?) =
    if (method != null) supported("Method present in the helper runtime.")
    else Finding(ProbeStatus.UNSUPPORTED, "Method unavailable in the helper runtime.")
