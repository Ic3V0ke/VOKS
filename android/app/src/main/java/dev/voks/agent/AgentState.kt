package dev.voks.agent

import android.app.Application
import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import java.util.ArrayDeque

internal object AgentUpdates {
    val changes = MutableStateFlow(0L)
    fun post() = changes.update { it + 1 }
}

internal object AgentLog {
    private val entries = ArrayDeque<Pair<Long, String>>()
    private val codeFormat = Regex("[A-Za-z0-9_]{2,64}")
    private var data: SharedPreferences? = null

    @Synchronized fun load(context: Context) {
        if (data != null) return
        val storage = context.getSharedPreferences("agent_journal", Context.MODE_PRIVATE)
        val saved = storage.getString("events", "").orEmpty().lineSequence().mapNotNull { row ->
            val time = row.substringBefore(' ').toLongOrNull() ?: return@mapNotNull null
            val code = row.substringAfter(' ', "")
            if (code.matches(codeFormat)) time to code else null
        }.toList().takeLast(50)
        entries.addAll(saved)
        data = storage
    }

    @Synchronized fun add(code: String) {
        if (!code.matches(codeFormat)) return
        if (entries.lastOrNull()?.second == code) return
        if (entries.size == 50) entries.removeFirst()
        entries.addLast(System.currentTimeMillis() to code)
        data?.edit()?.putString("events", entries.joinToString("\n") { (time, event) -> "$time $event" })?.apply()
    }

    @Synchronized fun read() = entries.toList()
}

class AgentApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        AgentLog.load(this)
    }
}

internal enum class AgentTheme(val label: String) {
    SYSTEM("Как в системе"), LIGHT("Светлая"), DARK("Тёмная"),
}

internal class AgentPreferences(context: Context) {
    private val data = context.getSharedPreferences("companion", Context.MODE_PRIVATE)

    var theme: AgentTheme
        get() = AgentTheme.entries.firstOrNull { it.name == data.getString("theme", null) } ?: AgentTheme.SYSTEM
        set(value) { data.edit().putString("theme", value.name).apply() }
    var reduceMotion: Boolean
        get() = data.getBoolean("reduceMotion", false)
        set(value) { data.edit().putBoolean("reduceMotion", value).apply() }
    var autoConnect: Boolean
        get() = data.getBoolean("autoConnect", true)
        set(value) { data.edit().putBoolean("autoConnect", value).apply() }
    var showCaller: Boolean
        get() = data.getBoolean("showCaller", false)
        set(value) { data.edit().putBoolean("showCaller", value).apply() }
    var setupDone: Boolean
        get() = data.getBoolean("setupDone", false)
        set(value) { data.edit().putBoolean("setupDone", value).apply() }
    var welcomeSeen: Boolean
        get() = data.getBoolean("welcomeSeen", false)
        set(value) { data.edit().putBoolean("welcomeSeen", value).apply() }
    var compatibilityReviewed: Boolean
        get() = data.getBoolean("compatibilityReviewed", false)
        set(value) { data.edit().putBoolean("compatibilityReviewed", value).apply() }
    var backgroundReviewed: Boolean
        get() = data.getBoolean("backgroundReviewed", false)
        set(value) { data.edit().putBoolean("backgroundReviewed", value).apply() }

    // A companion UI release still uses the same measured audio routes.
    private val evidencePrefix = "${Build.FINGERPRINT}|8|"
    private fun routeEvidence(route: Int, rate: Int) = "$evidencePrefix$route|$rate"
    fun rememberRoute(route: Int, rate: Int) {
        data.edit().putString("heardCandidate", routeEvidence(route, rate)).apply()
    }
    fun canConfirmAudio() = data.getString("heardCandidate", null)?.startsWith(evidencePrefix) == true
    fun confirmAudio() {
        if (canConfirmAudio()) data.edit().putString("confirmedAudio", data.getString("heardCandidate", null)).apply()
    }
    fun confirmedAudio() = canConfirmAudio() && data.getString("heardCandidate", null) == data.getString("confirmedAudio", null)
}
