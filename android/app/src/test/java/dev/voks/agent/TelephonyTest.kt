package dev.voks.agent

import android.telecom.Call
import org.junit.Assert.*
import org.junit.Test

class TelephonyTest {
    @Test fun computesPairingCodeFromBothCertificatesAndNonces() {
        val code = pairingCode("11".repeat(32), "22".repeat(32), ByteArray(16) { it.toByte() }, ByteArray(16) { (it + 16).toByte() })
        assertEquals("8BDF 444F F50D 6B41 E0D7 1608 C232 8597", code)
    }

    @Test fun outgoingIsNotConnectedUntilTelecomActive() {
        assertEquals(PhoneCallState.CONNECTING, PhoneCallState.fromTelecom(Call.STATE_CONNECTING))
        assertEquals(PhoneCallState.DIALING, PhoneCallState.fromTelecom(Call.STATE_DIALING))
        assertEquals(PhoneCallState.ACTIVE, PhoneCallState.fromTelecom(Call.STATE_ACTIVE))
        assertEquals(PhoneCallState.HOLDING, PhoneCallState.fromTelecom(Call.STATE_HOLDING))
        assertEquals(PhoneCallState.DISCONNECTED, PhoneCallState.fromTelecom(Call.STATE_DISCONNECTED))
    }

    @Test fun dialNumberRejectsUriServiceCodesAndPostDialActions() {
        assertEquals("+79001234567", dialNumber("+7 (900) 123-45-67"))
        assertNull(dialNumber("tel:+79001234567"))
        assertNull(dialNumber("*21*123456#"))
        assertNull(dialNumber("+79001234567,1"))
        assertNull(dialNumber("79+001234567"))
    }

    @Test fun retryReturnsSameReceiptWithoutASecondAction() {
        val receipts = RequestReceipts<Int>(4)
        var actions = 0
        assertEquals(1, receipts.execute("first", "dial-a") { ++actions })
        assertEquals(1, receipts.execute("first", "dial-a") { ++actions })
        val error = assertThrows(PhoneFault::class.java) { receipts.execute("first", "dial-b") { ++actions } }
        assertEquals("REQUEST_ID_CONFLICT", error.code)
        assertEquals(1, actions)
    }
}
