package dev.voks.agent

import org.junit.Assert.*
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream

class BridgeWireTest {
    @Test
    fun clientHmacMatchesReferenceVector() {
        val result = bridgeMac(ByteArray(32) { 13 }, 1, ByteArray(32) { 7 }, byteArrayOf(1, 1, -128, -69, 0, 0))
        val hex = result.joinToString("") { "%02x".format(it.toInt() and 0xFF) }
        assertEquals("e64e99de0f27cfdac79ef921425093e0f5cd7c51ff2be82ae36f4a65c241e0c9", hex)
    }

    @Test
    fun framedPcmRoundTripsAndLengthIsBounded() {
        val output = ByteArrayOutputStream()
        val pcm = byteArrayOf(1, -2, 3, 4)
        BridgeWriter(output).send(BRIDGE_AUDIO, Int.MIN_VALUE, 131, pcm)
        val encoded = output.toByteArray()
        val reader = BridgeReader(DataInputStream(ByteArrayInputStream(encoded)))
        assertEquals(BridgeHeader(BRIDGE_AUDIO, Int.MIN_VALUE, 131, 4), reader.header())
        val decoded = ByteArray(pcm.size)
        reader.body(decoded, decoded.size)
        assertArrayEquals(pcm, decoded)
        encoded[14] = 17
        val malformed = BridgeReader(DataInputStream(ByteArrayInputStream(encoded)))
        assertThrows(IllegalArgumentException::class.java) { malformed.header() }
    }

    @Test
    fun relativeDelayRejectsBacklogAcrossIndependentClocks() {
        val delay = RelativeAudioDelay()
        assertFalse(delay.stale(1_000_000L, 10L))
        assertTrue(delay.stale(1_030_000L, 130_011L))
        assertFalse(delay.stale(1_130_000L, 130_012L))
    }
}
