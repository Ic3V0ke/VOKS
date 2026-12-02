package dev.voks.agent

import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.util.Log
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.Closeable
import java.io.DataInputStream
import java.io.EOFException
import java.lang.reflect.InvocationTargetException
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

internal enum class AudioEndReason { CALL_ENDED, STOPPED, CONTROL_CONNECTION_LOST }

internal class CallBridgeSession(
    private val request: BridgeRequest,
    private val audioRequest: AudioProbeRequest,
    private val callState: CallStateProvider,
    private val source: ParcelFileDescriptor,
    private val sink: ParcelFileDescriptor,
) : Closeable {
    private val reason = AtomicReference<String?>(null)
    private val frameBytes = request.rate / (1000 / BRIDGE_FRAME_MS) * Short.SIZE_BYTES
    private val reader = BridgeReader(DataInputStream(BufferedInputStream(ParcelFileDescriptor.AutoCloseInputStream(source))))
    private val output = ParcelFileDescriptor.AutoCloseOutputStream(sink)
    private val writer = BridgeWriter(BufferedOutputStream(output, BRIDGE_MAX_PAYLOAD + 32))
    private val rxQueue = PcmQueue(frameBytes)
    private val txQueue = PcmQueue(frameBytes)
    private val peerAlive = AtomicLong(nowMs())
    private val ping = AtomicLong(-1)
    private val received = AtomicLong()
    private val sent = AtomicLong()
    private val played = AtomicLong()
    private val underruns = AtomicLong()
    private val lost = AtomicLong()
    private val stale = AtomicLong()
    private val route = AtomicReference(Routes(null, null))
    private val redirectMode = audioConstant("MODE_CALL_REDIRECT").value as? Int
    private val thread = Thread(::run, "voks-call-supervisor")
    private val running get() = reason.get() == null
    val alive get() = thread.isAlive

    fun start() = thread.start()

    fun finish(end: AudioEndReason) = stop(end.name)

    override fun close() {
        stop("STOPPED")
        if (Thread.currentThread() != thread) quietJoin(thread, 1400)
        if (thread.isAlive) {
            runCatching { source.close() }
            runCatching { sink.close() }
            quietJoin(thread, 400)
        }
    }

    private fun stop(message: String) { reason.compareAndSet(null, message) }

    private fun run() {
        val audio = audioRequest.audio
        var claim = false
        var operation = "CHECK_CALL"
        var routesThread: HandlerThread? = null
        try {
            check(audio.mode == AudioManager.MODE_IN_CALL && connectedCall()) { "REQUIRES_ACTIVE_CELLULAR_CALL" }
            if (request.isolate) {
                operation = "REQUEST_ISOLATION_MODE"
                val mode = checkNotNull(redirectMode) { "CALL_REDIRECT_MODE_MISSING" }
                claim = true
                audio.mode = mode
                val until = nowMs() + 700
                while (running && audio.mode != mode && nowMs() < until) sleep()
                check(audio.mode == mode) { "CALL_REDIRECT_MODE_REJECTED" }
            }
            check(running) { "STOPPED" }
            check(connectedCall()) { "CALL_ENDED" }
            operation = "OPEN_ENDPOINTS"
            val backend = if (request.backend == BRIDGE_BACKEND_DIRECT) DirectTelephonyRouting() else CallRedirection()
            backend.open(audioRequest, request.rate).use { pair ->
                operation = "WATCH_ROUTES"
                val handler = HandlerThread("voks-call-routing").also { it.start(); routesThread = it }
                val watchRoutes = android.media.AudioRouting.OnRoutingChangedListener {
                    if (running && route.get().ready) runCatching { updateRoutes(pair, strict = true) }
                        .onFailure { stop("ROUTE_QUERY_FAILED") }
                }
                pair.rx.addOnRoutingChangedListener(watchRoutes, Handler(handler.looper))
                pair.tx.addOnRoutingChangedListener(watchRoutes, Handler(handler.looper))
                try {
                    operation = "START_ENDPOINTS"
                    startEndpoints(pair)
                    check(running) { reason.get() ?: "STOPPED" }
                    peerAlive.set(nowMs())
                    operation = "SEND_READY"
                    writer.text(BRIDGE_READY, snapshot(pair))
                    operation = "MONITOR_CALL"
                    val workers = listOf(
                        worker("record") { record(pair.rx) },
                        worker("play") { play(pair.tx) },
                        worker("send") { sendFrames(pair) },
                        worker("receive") { receiveFrames() },
                    )
                    try {
                        while (running) {
                            when {
                                !connectedCall() -> stop("CALL_ENDED")
                                request.isolate && audio.mode != redirectMode -> stop("ISOLATION_MODE_LOST")
                                nowMs() - peerAlive.get() > 3500 -> stop("PEER_TIMEOUT")
                                else -> updateRoutes(pair, strict = true)
                            }
                            Thread.sleep(100)
                        }
                    } catch (error: Exception) {
                        stop(error.bridgeCode(operation))
                        throw error
                    } finally {
                        stop("STOPPED")
                        workers.forEach { quietJoin(it, 160) }
                        if (workers[2].isAlive) runCatching { sink.close() }
                        if (workers[3].isAlive) runCatching { source.close() }
                        workers.forEach { quietJoin(it, 100) }
                    }
                } finally {
                    pair.rx.removeOnRoutingChangedListener(watchRoutes)
                    pair.tx.removeOnRoutingChangedListener(watchRoutes)
                }
            }
        } catch (error: Exception) {
            val code = error.bridgeCode(operation)
            stop(code)
            if (reason.get() == code && code != "STOPPED" && code != "CALL_ENDED") {
                val cause = (error as? InvocationTargetException)?.targetException ?: error
                val source = cause.stackTrace.firstOrNull { it.className.startsWith("android.media.") }
                Log.w("VoksAudioBridge", if (source != null) "$code ${source.className}.${source.methodName}" else code)
                runCatching { writer.text(BRIDGE_ERROR, code) }
            }
        } finally {
            routesThread?.quitSafely()
            if (claim) runCatching { audio.mode = AudioManager.MODE_NORMAL }
                .onFailure { runCatching { writer.text(BRIDGE_ERROR, "MODE_RELEASE_FAILED") } }
            runCatching { writer.text(BRIDGE_END, reason.get() ?: "STOPPED") }
            runCatching { output.close() }
            runCatching { source.close() }
        }
    }

    private fun connectedCall(): Boolean {
        val call = callState.snapshot()
        return call.gate(true, redirectMode) == null &&
            (call.telephony.value == "OFFHOOK" || call.telecom.value == true)
    }

    private fun startEndpoints(pair: CallAudioEndpoints) {
        val silent = ByteArray(frameBytes)
        pair.tx.play()
        pair.rx.startRecording()
        check(pair.tx.playState == AudioTrack.PLAYSTATE_PLAYING) { "TX_NOT_PLAYING" }
        check(pair.rx.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "RX_NOT_RECORDING" }
        val timeout = nowMs() + 900
        var rxProduced = false
        var txAccepted = false
        while (running && nowMs() < timeout) {
            val written = pair.tx.write(silent, 0, silent.size, AudioTrack.WRITE_NON_BLOCKING)
            check(written >= 0) { "TX_PRIME_$written" }
            val read = pair.rx.read(silent, 0, silent.size, AudioRecord.READ_NON_BLOCKING)
            check(read >= 0) { "RX_PRIME_$read" }
            rxProduced = rxProduced || read > 0
            txAccepted = txAccepted || written > 0
            silent.fill(0)
            val current = updateRoutes(pair, strict = false)
            if (rxProduced && txAccepted && current.valid(request.backend) &&
                ((current.tx != null && current.rx != null) || nowMs() + 650 >= timeout)) {
                route.set(current.copy(ready = true))
                return
            }
            Thread.sleep(8)
        }
        check(rxProduced && txAccepted) { "AUDIO_PRIME_STALLED_RX_${if (rxProduced) 1 else 0}_TX_${if (txAccepted) 1 else 0}" }
        val routed = route.get()
        error("ROUTE_REJECTED_RX_${routed.rx ?: 0}_TX_${routed.tx ?: 0}")
    }

    private fun updateRoutes(pair: CallAudioEndpoints, strict: Boolean): Routes {
        val current = Routes(pair.rx.routedDevice?.type, pair.tx.routedDevice?.type, route.get().ready)
        route.set(current)
        if (strict && !current.valid(request.backend)) stop("ROUTE_CHANGED")
        return current
    }

    private fun record(record: AudioRecord) {
        runCatching { Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO) }
        var number = 0
        val scratch = ByteArray(frameBytes)
        while (running) {
            val samples = rxQueue.takeOrRecycle() ?: scratch
            var position = 0
            val deadline = nowMs() + 1200
            while (running && position < frameBytes) {
                val count = record.read(samples, position, frameBytes - position, AudioRecord.READ_NON_BLOCKING)
                check(count >= 0) { "RX_READ_$count" }
                position += count
                if (count == 0) {
                    check(nowMs() < deadline) { "RX_STALLED" }
                    sleep()
                }
            }
            if (position == frameBytes && samples !== scratch) rxQueue.offer(PcmFrame(samples, number, nowMicros()))
            else if (samples !== scratch) rxQueue.recycle(samples)
            number++
        }
    }

    private fun play(track: AudioTrack) {
        runCatching { Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO) }
        val silence = ByteArray(frameBytes)
        var next = nowMicros()
        var primed = false
        while (running) {
            if (!primed && txQueue.size >= 2) primed = true
            val frame = if (primed) txQueue.poll() else null
            if (primed && frame == null) {
                primed = false
                underruns.incrementAndGet()
            }
            val samples = frame?.samples ?: silence
            var offset = 0
            val deadline = nowMs() + 120
            try {
                while (running && offset < samples.size) {
                    val count = track.write(samples, offset, samples.size - offset, AudioTrack.WRITE_NON_BLOCKING)
                    check(count >= 0) { "TX_WRITE_$count" }
                    offset += count
                    if (count == 0) {
                        check(nowMs() < deadline) { "TX_STALLED" }
                        sleep()
                    }
                }
                if (frame != null && offset == samples.size) played.incrementAndGet()
            } finally {
                if (frame != null) txQueue.recycle(frame.samples)
            }
            next += BRIDGE_FRAME_MS * 1000L
            if (next < nowMicros() - 20_000) next = nowMicros()
            while (running && nowMicros() < next) sleep()
        }
    }

    private fun sendFrames(pair: CallAudioEndpoints) {
        var statusAt = nowMs()
        while (running) {
            val echo = ping.getAndSet(-1)
            if (echo >= 0) writer.send(BRIDGE_PONG, micros = echo)
            val frame = rxQueue.poll(10)
            if (frame != null) {
                try {
                    if (running) {
                        writer.send(BRIDGE_AUDIO, frame.number, frame.micros, frame.samples)
                        sent.incrementAndGet()
                    }
                } finally { rxQueue.recycle(frame.samples) }
            }
            if (nowMs() - statusAt >= 500) {
                writer.text(BRIDGE_STATUS, snapshot(pair))
                statusAt = nowMs()
            }
        }
    }

    private fun receiveFrames() {
        val scratch = ByteArray(frameBytes)
        val delay = RelativeAudioDelay()
        var expected = 0
        while (running) {
            val header = reader.header()
            when (header.kind) {
                BRIDGE_AUDIO -> {
                    require(header.length == frameBytes) { "WRONG_FRAME_SIZE" }
                    val samples = txQueue.takeOrRecycle() ?: scratch
                    reader.body(samples, frameBytes)
                    if (!running) return
                    val missing = (header.number - expected).toUInt().toLong()
                    if (missing <= Int.MAX_VALUE) lost.addAndGet(missing)
                    expected = header.number + 1
                    received.incrementAndGet()
                    if (delay.stale(header.micros, nowMicros())) {
                        stale.incrementAndGet()
                        if (samples !== scratch) txQueue.recycle(samples)
                    } else if (samples !== scratch) txQueue.offer(PcmFrame(samples, header.number, header.micros))
                }
                BRIDGE_PING -> {
                    require(header.length == 0)
                    ping.set(header.micros)
                }
                BRIDGE_END -> {
                    require(header.length == 0)
                    stop("STOPPED")
                }
                else -> error("INVALID_FRAME_TYPE")
            }
            peerAlive.set(nowMs())
        }
    }

    private fun snapshot(pair: CallAudioEndpoints): String {
        val routes = route.get()
        return JSONObject().put("backend", request.backend).put("rate", pair.rx.sampleRate)
            .put("txTrackRate", pair.tx.sampleRate)
            .put("rxRoute", routeName(routes.rx, "RX"))
            .put("txRoute", routeName(routes.tx, "TX"))
            .put("isolationMode", request.isolate && audioRequest.audio.mode == redirectMode)
            .put("callState", "OFFHOOK")
            .put("phoneRxFrames", sent.get()).put("phoneTxFrames", received.get())
            .put("phoneTxPlayed", played.get())
            .put("phoneRxQueue", rxQueue.size).put("phoneTxQueue", txQueue.size)
            .put("phoneUnderruns", underruns.get()).put("phoneTrackUnderruns", pair.tx.underrunCount)
            .put("phoneOverruns", rxQueue.overruns.get() + txQueue.overruns.get())
            .put("phoneLost", lost.get()).put("phoneStale", stale.get()).toString()
    }

    private fun worker(name: String, work: () -> Unit) = Thread({
        try { work() } catch (_: EOFException) { stop("PEER_DISCONNECTED") }
        catch (error: Exception) { stop(error.bridgeCode("${name.uppercase()}_FAILED")) }
    }, "voks-$name").apply { isDaemon = true; start() }
}

private data class Routes(val rx: Int?, val tx: Int?, val ready: Boolean = false) {
    fun valid(backend: Int): Boolean = if (backend == BRIDGE_BACKEND_DIRECT) {
        rx == AudioDeviceInfo.TYPE_TELEPHONY && tx == AudioDeviceInfo.TYPE_TELEPHONY
    } else listOf(rx, tx).all { it == null || it == AudioDeviceInfo.TYPE_TELEPHONY || it == AudioDeviceInfo.TYPE_REMOTE_SUBMIX }
}

private fun routeName(type: Int?, direction: String) = when (type) {
    null -> "UNREPORTED"
    AudioDeviceInfo.TYPE_TELEPHONY -> "TELEPHONY_$direction"
    AudioDeviceInfo.TYPE_REMOTE_SUBMIX -> "REMOTE_SUBMIX"
    else -> "DEVICE_TYPE_$type"
}

private data class PcmFrame(val samples: ByteArray, val number: Int, val micros: Long)

private class PcmQueue(frameBytes: Int) {
    private val ready = ArrayBlockingQueue<PcmFrame>(4)
    private val free = ArrayBlockingQueue<ByteArray>(6)
    val overruns = AtomicLong()
    val size get() = ready.size

    init { repeat(6) { free.add(ByteArray(frameBytes)) } }

    fun takeOrRecycle(): ByteArray? {
        free.poll()?.let { return it }
        overruns.incrementAndGet()
        return ready.poll()?.samples
    }

    fun poll(delayMs: Long = 0): PcmFrame? =
        if (delayMs == 0L) ready.poll() else ready.poll(delayMs, TimeUnit.MILLISECONDS)

    fun recycle(buffer: ByteArray) { free.offer(buffer) }

    fun offer(frame: PcmFrame) {
        if (!ready.offer(frame)) {
            ready.poll()?.let { overruns.incrementAndGet(); recycle(it.samples) }
            if (!ready.offer(frame)) { overruns.incrementAndGet(); recycle(frame.samples) }
        }
    }
}

internal fun Throwable.bridgeCode(fallback: String): String {
    val cause = (this as? InvocationTargetException)?.targetException ?: this
    if (cause is SecurityException) return "PERMISSION_DENIED"
    val detail = cause.message.orEmpty()
    return if (detail.matches(Regex("[A-Z][A-Z0-9_\\-]{2,70}"))) detail else "$fallback/${cause.javaClass.simpleName}"
}

private fun sleep() = Thread.sleep(2)
private fun nowMs() = SystemClock.elapsedRealtime()
private fun nowMicros() = SystemClock.elapsedRealtimeNanos() / 1000
private fun quietJoin(thread: Thread, millis: Long) = runCatching { thread.join(millis) }
