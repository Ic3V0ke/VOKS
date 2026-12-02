package dev.voks.agent

import java.io.DataInputStream
import java.io.OutputStream
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

internal const val BRIDGE_AUDIO = 1
internal const val BRIDGE_PING = 2
internal const val BRIDGE_PONG = 3
internal const val BRIDGE_STATUS = 4
internal const val BRIDGE_READY = 5
internal const val BRIDGE_END = 6
internal const val BRIDGE_ERROR = 7
internal const val BRIDGE_CALL_COMMAND = 8
internal const val BRIDGE_CALL_REPLY = 9
internal const val BRIDGE_CALL_BIND = 10
internal const val BRIDGE_CALL_EVENT = 11
internal const val BRIDGE_LINK_READY = 12
internal const val BRIDGE_MAX_PAYLOAD = 4096
internal const val BRIDGE_FRAME_MS = 20
internal const val BRIDGE_BACKEND_STATUS = 0
internal const val BRIDGE_BACKEND_DIRECT = 1
internal const val BRIDGE_BACKEND_REDIRECTION = 2
internal const val BRIDGE_BACKEND_CONTROL = 3
private const val HEADER_SIZE = 15
private val bridgeMagic = "VOKSAB01".toByteArray(Charsets.US_ASCII)

internal data class BridgeRequest(val backend: Int, val rate: Int, val isolate: Boolean, val bindCall: Boolean = false)

internal fun authenticateBridge(socket: Socket, token: ByteArray, random: SecureRandom): BridgeRequest {
    val challenge = ByteArray(32).also(random::nextBytes)
    val config = ByteArray(6)
    val mac = ByteArray(32)
    val out = socket.getOutputStream()
    out.write(bridgeMagic)
    out.write(challenge)
    val input = DataInputStream(socket.getInputStream())
    input.readFully(config)
    input.readFully(mac)
    require(MessageDigest.isEqual(mac, bridgeMac(token, 1, challenge, config))) { "BRIDGE_AUTH_REJECTED" }
    val request = decodeBridgeRequest(config)
    out.write(bridgeMac(token, 2, challenge, config))
    return request
}

internal fun decodeBridgeRequest(config: ByteArray): BridgeRequest = ByteBuffer.wrap(config).order(ByteOrder.LITTLE_ENDIAN).let {
        val backend = it.get().toInt()
        val flags = it.get().toInt()
        val rate = it.int
        require(((backend == BRIDGE_BACKEND_STATUS || backend == BRIDGE_BACKEND_CONTROL) && flags == 0 && rate == 0) ||
            (backend in BRIDGE_BACKEND_DIRECT..BRIDGE_BACKEND_REDIRECTION && flags in 0..3 && rate in candidateRates)) {
            "BRIDGE_CONFIG_REJECTED"
        }
        BridgeRequest(backend, rate, flags and 1 != 0, flags and 2 != 0)
}

internal fun bridgeMac(token: ByteArray, side: Byte, challenge: ByteArray, config: ByteArray): ByteArray =
    Mac.getInstance("HmacSHA256").run {
        init(SecretKeySpec(token, "HmacSHA256"))
        update(bridgeMagic)
        update(side)
        update(challenge)
        doFinal(config)
    }

internal class BridgeWriter(private val output: OutputStream) {
    private val header = ByteBuffer.allocate(HEADER_SIZE).order(ByteOrder.LITTLE_ENDIAN)

    fun send(kind: Int, number: Int = 0, micros: Long = 0, body: ByteArray = EMPTY) {
        require(body.size <= BRIDGE_MAX_PAYLOAD)
        header.clear()
        header.put(kind.toByte()).putInt(number).putLong(micros).putShort(body.size.toShort())
        output.write(header.array())
        if (body.isNotEmpty()) output.write(body)
        output.flush()
    }

    fun text(kind: Int, value: String) = send(kind, body = value.toByteArray(Charsets.UTF_8))

    companion object { private val EMPTY = ByteArray(0) }
}

internal data class BridgeHeader(val kind: Int, val number: Int, val micros: Long, val length: Int)

internal class BridgeReader(private val input: DataInputStream) {
    private val header = ByteBuffer.allocate(HEADER_SIZE).order(ByteOrder.LITTLE_ENDIAN)

    fun header(): BridgeHeader {
        input.readFully(header.array())
        header.clear()
        val result = BridgeHeader(
            header.get().toInt(), header.int, header.long, header.short.toInt() and 0xFFFF,
        )
        require(result.length <= BRIDGE_MAX_PAYLOAD && result.micros >= 0) { "INVALID_FRAME_HEADER" }
        return result
    }

    fun body(bytes: ByteArray, length: Int) = input.readFully(bytes, 0, length)

    fun text(header: BridgeHeader): String = ByteArray(header.length).also { body(it, it.size) }
        .toString(Charsets.UTF_8)
}

internal class RelativeAudioDelay {
    private var minimumOffset = Long.MAX_VALUE

    fun stale(sentMicros: Long, nowMicros: Long): Boolean {
        val offset = nowMicros - sentMicros
        minimumOffset = minOf(minimumOffset, offset)
        return offset - minimumOffset > 80_000L
    }
}
