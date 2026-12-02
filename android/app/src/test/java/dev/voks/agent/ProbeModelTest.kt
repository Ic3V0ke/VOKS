package dev.voks.agent

import org.junit.Assert.*
import org.junit.Test
import java.lang.reflect.InvocationTargetException

class ProbeModelTest {
    @Test
    fun endpointProbeRequiresAnActiveCellularCallAndOptIn() {
        assertEquals(ProbeStatus.REQUIRES_ACTIVE_CALL, activeCallGate(true, false, false)?.status)
        assertEquals(ProbeStatus.REQUIRES_ACTIVE_CALL, activeCallGate(true, true, false)?.status)
        assertEquals(ProbeStatus.NOT_TESTED, activeCallGate(false, true, true)?.status)
        assertEquals(ProbeStatus.NOT_TESTED, activeCallGate(true, null, null)?.status)
        assertNull(activeCallGate(true, true, null))
        assertNull(activeCallGate(true, true, true))
    }

    @Test
    fun differentRatesCannotCountAsAPairedInitialization() {
        val ok = supported("endpoint initialized")
        val unsupported = Finding(ProbeStatus.UNSUPPORTED, "endpoint rejected")
        assertEquals(ProbeStatus.UNSUPPORTED, endpointStatus(listOf(
            RateResult(8000, ok, unsupported), RateResult(16000, unsupported, ok),
        )))
        assertEquals(ProbeStatus.SUPPORTED, endpointStatus(listOf(RateResult(48000, ok, ok))))
    }

    @Test
    fun reflectedPermissionFailureKeepsTheRealCauseWithoutRawErrorText() {
        val result = failure("Audio initialization", InvocationTargetException(SecurityException("PRIVATE-MARKER")))
        assertEquals(ProbeStatus.PERMISSION_DENIED, result.status)
        assertEquals("SecurityException", result.exception)
        assertFalse(result.detail.contains("PRIVATE-MARKER"))
    }
}
