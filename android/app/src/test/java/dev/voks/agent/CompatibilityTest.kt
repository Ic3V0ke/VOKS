package dev.voks.agent

import org.junit.Assert.assertEquals
import org.junit.Test

class CompatibilityTest {
    @Test fun initializedEndpointsDoNotProveDuplex() {
        val route = listOf(ProbeStatus.SUPPORTED, ProbeStatus.UNSUPPORTED)
        val endpoints = listOf(ProbeStatus.SUPPORTED to ProbeStatus.SUPPORTED)
        assertEquals(Compatibility.PRELIMINARY, compatibility(true, false, route, endpoints))
        assertEquals(Compatibility.CONFIRMED, compatibility(true, true, route, endpoints))
        assertEquals(Compatibility.PERMISSIONS, compatibility(false, true, route, endpoints))
    }

    @Test fun incompleteAndUnavailableRoutesStayDistinct() {
        val incomplete = listOf(ProbeStatus.REQUIRES_ACTIVE_CALL, ProbeStatus.UNSUPPORTED)
        val endpoint = listOf(ProbeStatus.SUPPORTED to ProbeStatus.UNSUPPORTED)
        assertEquals(Compatibility.PARTIAL, compatibility(true, false, incomplete, endpoint))
        assertEquals(Compatibility.PRELIMINARY, compatibility(true, false, incomplete, emptyList()))
        assertEquals(Compatibility.UNSUPPORTED, compatibility(true, false, List(2) { ProbeStatus.UNSUPPORTED }, emptyList()))
        assertEquals(Compatibility.UNKNOWN, compatibility(true, false, listOf(ProbeStatus.ERROR), emptyList()))
    }
}
