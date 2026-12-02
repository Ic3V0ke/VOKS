package dev.voks.agent

import org.json.JSONObject
import java.lang.reflect.InvocationTargetException

internal enum class ProbeStatus {
    SUPPORTED, UNSUPPORTED, PERMISSION_DENIED, NOT_TESTED, REQUIRES_ACTIVE_CALL, ERROR
}

internal data class Finding(
    val status: ProbeStatus,
    val detail: String,
    val value: Any? = null,
    val exception: String? = null,
) {
    fun json() = JSONObject()
        .put("status", status.name)
        .put("detail", detail)
        .put("value", value ?: JSONObject.NULL)
        .put("exception", exception ?: JSONObject.NULL)
}

internal fun supported(detail: String, value: Any? = null) =
    Finding(ProbeStatus.SUPPORTED, detail, value)

internal fun notTested(detail: String) = Finding(ProbeStatus.NOT_TESTED, detail)

internal fun failure(detail: String, error: Throwable): Finding {
    val cause = (error as? InvocationTargetException)?.targetException ?: error
    val status = when (cause) {
        is SecurityException -> ProbeStatus.PERMISSION_DENIED
        is UnsupportedOperationException, is NoSuchMethodException, is NoSuchFieldException,
        is NoSuchMethodError, is NoSuchFieldError -> ProbeStatus.UNSUPPORTED
        else -> ProbeStatus.ERROR
    }
    val explanation = if (cause is SecurityException &&
        cause.message.orEmpty().contains("attribution", ignoreCase = true)
    ) "$detail. Android rejected audio attribution." else detail
    return Finding(status, explanation, exception = cause.javaClass.simpleName)
}

internal inline fun measure(detail: String, action: () -> Finding): Finding =
    try { action() } catch (error: Exception) { failure(detail, error) }
    catch (error: LinkageError) { failure(detail, error) }

internal val probePermissions = listOf(
    "CALL_AUDIO_INTERCEPTION", "CAPTURE_AUDIO_OUTPUT", "MODIFY_AUDIO_ROUTING",
    "MODIFY_PHONE_STATE", "RECORD_AUDIO", "READ_PHONE_STATE",
)

internal fun activeCallGate(optedIn: Boolean, pstnMode: Boolean?, telecomInCall: Boolean?): Finding? {
    if (pstnMode == null) return notTested("The cellular audio mode could not be read.")
    if (!pstnMode || telecomInCall == false) {
        return Finding(ProbeStatus.REQUIRES_ACTIVE_CALL, "Start a connected cellular call manually.")
    }
    return if (optedIn) null else notTested("Confirm the endpoint test during this call.")
}
