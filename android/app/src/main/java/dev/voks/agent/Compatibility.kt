package dev.voks.agent

import org.json.JSONObject

internal enum class Compatibility(val label: String) {
    CONFIRMED("Совместимо"), PRELIMINARY("Предварительно совместимо · нужен тестовый звонок"),
    PARTIAL("Частичная совместимость"), PERMISSIONS("Не хватает разрешений"),
    UNSUPPORTED("Не поддерживается"), UNKNOWN("Не удалось определить"),
}

internal fun compatibility(
    permissions: Boolean, confirmed: Boolean, routes: List<ProbeStatus>, endpoints: List<Pair<ProbeStatus, ProbeStatus>>,
): Compatibility {
    if (!permissions) return Compatibility.PERMISSIONS
    if (confirmed) return Compatibility.CONFIRMED
    if (ProbeStatus.SUPPORTED in routes ||
        endpoints.any { it.first == ProbeStatus.SUPPORTED && it.second == ProbeStatus.SUPPORTED }) return Compatibility.PRELIMINARY
    if (endpoints.any { it.first == ProbeStatus.SUPPORTED || it.second == ProbeStatus.SUPPORTED }) return Compatibility.PARTIAL
    if (ProbeStatus.REQUIRES_ACTIVE_CALL in routes) return Compatibility.PRELIMINARY
    if (ProbeStatus.PERMISSION_DENIED in routes || endpoints.any { it.first == ProbeStatus.PERMISSION_DENIED || it.second == ProbeStatus.PERMISSION_DENIED }) {
        return Compatibility.PERMISSIONS
    }
    return if (routes.size == 2 && routes.all { it == ProbeStatus.UNSUPPORTED }) Compatibility.UNSUPPORTED else Compatibility.UNKNOWN
}

internal fun probeStatus(value: JSONObject?) = ProbeStatus.entries.firstOrNull { it.name == value?.optString("status") } ?: ProbeStatus.NOT_TESTED
internal val audioRoutes = listOf("direct" to "Direct Telephony Routing", "redirection" to "Call Redirection")

internal fun rateResults(report: JSONObject?) = audioRoutes.map { (key, name) ->
    val route = report?.optJSONObject(key)
    val rates = route?.optJSONArray("endpointTests")
    val endpoints = if (rates == null) emptyMap() else (0 until rates.length()).mapNotNull { index ->
        val row = rates.optJSONObject(index) ?: return@mapNotNull null
        row.optInt("rateHz") to (probeStatus(row.optJSONObject("rx")) to probeStatus(row.optJSONObject("tx")))
    }.toMap()
    Triple(name, probeStatus(route), endpoints)
}

internal fun ProbeStatus.label() = when (this) {
    ProbeStatus.SUPPORTED -> "Доступно"
    ProbeStatus.UNSUPPORTED -> "Недоступно"
    ProbeStatus.PERMISSION_DENIED -> "Нет доступа"
    ProbeStatus.NOT_TESTED -> "Не проверено"
    ProbeStatus.REQUIRES_ACTIVE_CALL -> "Нужен соединённый вызов"
    ProbeStatus.ERROR -> "Ошибка проверки"
}
