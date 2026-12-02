package dev.voks.agent

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

internal data class TrustedComputer(val pin: String, val name: String, val lastSeen: Long)

internal class TrustedComputers(context: Context) {
    private val data = context.getSharedPreferences("lan_trust", Context.MODE_PRIVATE)

    fun list(): List<TrustedComputer> = synchronized(lock) { read() }
    fun has(pin: String) = list().any { it.pin == pin }

    fun trust(pin: String): Boolean = synchronized(lock) {
        val computers = read()
        if (computers.any { it.pin == pin }) return true
        if (!pin.matches(fingerprint) || computers.size >= MAX_COMPUTERS) return false
        write(computers + TrustedComputer(pin, fallbackName, 0))
    }

    fun revoke(pin: String?): Boolean = synchronized(lock) {
        write(if (pin == null) emptyList() else read().filterNot { it.pin == pin })
    }

    fun connected(pin: String) = update(pin) { it.copy(lastSeen = System.currentTimeMillis()) }

    fun name(pin: String, label: String) {
        val clean = label.filterNot { it.isISOControl() || Character.getType(it) == Character.FORMAT.toInt() }.trim().take(48)
        if (clean.isNotBlank()) update(pin) { it.copy(name = clean) }
    }

    private fun update(pin: String, change: (TrustedComputer) -> TrustedComputer) = synchronized(lock) {
        val previous = read()
        val updated = previous.map { if (it.pin == pin) change(it) else it }
        if (updated != previous && write(updated)) AgentUpdates.post()
    }

    private fun read(): List<TrustedComputer> {
        val stored = data.getString("computers", null)
        if (stored == null) return data.getString("desktopPin", null)?.takeIf(fingerprint::matches)
            ?.let { listOf(TrustedComputer(it, fallbackName, 0)) }.orEmpty()
        return runCatching {
            val array = JSONArray(stored)
            (0 until array.length()).mapNotNull { i ->
                val value = array.optJSONObject(i) ?: return@mapNotNull null
                val pin = value.optString("pin")
                if (!pin.matches(fingerprint)) return@mapNotNull null
                TrustedComputer(pin, value.optString("name").ifBlank { fallbackName }, value.optLong("lastSeen"))
            }.distinctBy { it.pin }.take(MAX_COMPUTERS)
        }.getOrDefault(emptyList())
    }

    private fun write(computers: List<TrustedComputer>): Boolean {
        val entries = computers.map { JSONObject().put("pin", it.pin).put("name", it.name).put("lastSeen", it.lastSeen) }
        val edit = data.edit().putString("computers", JSONArray(entries).toString())
        computers.firstOrNull()?.let { edit.putString("desktopPin", it.pin) } ?: edit.remove("desktopPin")
        return edit.commit()
    }

    companion object {
        const val MAX_COMPUTERS = 8
        private val fingerprint = Regex("[a-f0-9]{64}")
        private val lock = Any()
        private const val fallbackName = "VOKS Desktop"
    }
}
