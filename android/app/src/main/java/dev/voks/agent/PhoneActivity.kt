package dev.voks.agent

import android.app.Activity
import android.app.AlertDialog
import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.telecom.Call
import android.telecom.InCallService
import android.text.InputType
import android.view.View
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast

private const val OPEN_CALL = "dev.voks.agent.SHOW_PHONE"
internal const val EXTRA_CALL_ID = "callId"

internal fun Context.phoneIntent() = Intent(this, PhoneActivity::class.java).setAction(OPEN_CALL)
    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)

class VoksInCallService : InCallService() {
    private lateinit var notices: CallNotifications
    private var lastNotice: Pair<String, PhoneCallState>? = null

    override fun onCreate() {
        super.onCreate()
        TelecomCalls.attach(this)
        notices = CallNotifications(this)
    }

    override fun onCallAdded(call: Call) {
        TelecomCalls.track(call)
        BridgeService.resumeIfEnabled(this)
    }

    override fun onCallRemoved(call: Call) = TelecomCalls.untrack(call)

    override fun onBringToForeground(showDialpad: Boolean) { startActivity(phoneIntent()) }

    override fun onDestroy() {
        TelecomCalls.detach(this)
        notices.cancel()
        super.onDestroy()
    }

    internal fun updateNotification() {
        val live = TelecomCalls.liveCalls().filter { it.state !in setOf(PhoneCallState.DISCONNECTED, PhoneCallState.ERROR) }
        val call = live.firstOrNull { it.state == PhoneCallState.RINGING } ?: live.firstOrNull()
        val key = call?.let { it.id to it.state }
        if (key == lastNotice) return
        if (call == null) {
            notices.cancel()
            lastNotice = null
            return
        }
        val incoming = call.state == PhoneCallState.RINGING
        if (lastNotice?.second == PhoneCallState.RINGING && !incoming) notices.cancel()
        notices.publish(call, incoming)
        lastNotice = key
    }
}

class PhoneActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(EXTRA_CALL_ID) ?: return
        val action = intent.action ?: return
        TelecomCalls.init(context)
        runCatching { TelecomCalls.operate(id, action, remote = false) }.onSuccess {
            if (action == "CALL_ANSWER") runCatching { context.startActivity(context.phoneIntent()) }
        }
    }
}

class PhoneActivity : Activity() {
    private lateinit var ui: AgentUi
    private lateinit var prefs: AgentPreferences
    private lateinit var calls: LinearLayout
    private lateinit var dial: LinearLayout
    private lateinit var number: EditText
    private var shown = emptyList<PhoneCall>()
    private var callerHidden = false
    private var localMuted = false
    private var speaker = false
    private val listener: () -> Unit = { render() }

    override fun onCreate(savedInstanceState: Bundle?) {
        prefs = AgentPreferences(this)
        ui = AgentUi(this, prefs)
        ui.applyTheme()
        super.onCreate(savedInstanceState)
        TelecomCalls.init(this)
        with(ui) {
            page {
                add(title("Телефон VOKS"), 0)
                calls = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
                add(calls)
                dial = LinearLayout(context).apply {
                    orientation = LinearLayout.VERTICAL
                    number = EditText(context).apply {
                        id = android.R.id.input
                        inputType = InputType.TYPE_CLASS_PHONE
                        hint = "Номер телефона"
                        isSingleLine = true
                    }
                    addView(number)
                    add(button("Позвонить", primary = true) { dialFromPhone() })
                    add(button("Настройка подключения к ПК") {
                        startActivity(Intent(this@PhoneActivity, MainActivity::class.java))
                    })
                }
                add(dial)
            }
        }
        applyIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        applyIntent(intent)
        render()
    }

    override fun onStart() {
        super.onStart()
        TelecomCalls.changed = listener
        render()
    }

    override fun onStop() {
        if (TelecomCalls.changed === listener) TelecomCalls.changed = null
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && ::calls.isInitialized) render()
    }

    private fun applyIntent(intent: Intent) {
        val show = intent.action == OPEN_CALL && TelecomCalls.liveCalls().any {
            it.state == PhoneCallState.RINGING || it.state == PhoneCallState.ACTIVE
        }
        setShowWhenLocked(show)
        setTurnScreenOn(show)
        if (intent.action == Intent.ACTION_DIAL && intent.data?.scheme == "tel") {
            number.setText(intent.data?.schemeSpecificPart?.take(64).orEmpty())
        }
    }

    private fun render() {
        val current = TelecomCalls.liveCalls().filter { it.state !in setOf(PhoneCallState.DISCONNECTED, PhoneCallState.ERROR) }
        dial.visibility = if (current.isEmpty()) View.VISIBLE else View.GONE
        if (current.isEmpty()) {
            setShowWhenLocked(false)
            setTurnScreenOn(false)
            localMuted = false
            speaker = false
        }
        val hideCaller = !prefs.showCaller && getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == true
        if (shown == current && callerHidden == hideCaller) return
        shown = current
        callerHidden = hideCaller
        calls.removeAllViews()
        current.forEach { call ->
            calls.addView(label(if (hideCaller) "Телефонный вызов" else call.displayName(), 22f))
            calls.addView(label(call.state.label(), 16f))
            if (call.state == PhoneCallState.RINGING) {
                calls.addView(button("Принять") { operate(call, "CALL_ANSWER") })
                calls.addView(button("Отклонить") { operate(call, "CALL_REJECT") })
            } else {
                if (call.pickAccount) calls.addView(button("Выбрать SIM") {
                    chooseSim { selected -> if (selected != null) TelecomCalls.selectLocalAccount(call.id, selected) }
                })
                if (call.state == PhoneCallState.ACTIVE) {
                    if (call.audioTarget == AudioTarget.PC) calls.addView(button("Продолжить на телефоне") {
                        operate(call, "CALL_SET_AUDIO_TARGET")
                    }) else {
                        calls.addView(toggle("Выключить микрофон телефона", localMuted) { localMuted = it; TelecomCalls.setLocalMuted(it) })
                        calls.addView(toggle("Громкая связь", speaker) { speaker = it; TelecomCalls.speaker(it) })
                    }
                    calls.addView(button("Тональный набор") { showDtmf(call) })
                    if (call.hold) calls.addView(button("Удержать") { operate(call, "CALL_HOLD") })
                }
                if (call.state == PhoneCallState.HOLDING && call.hold) calls.addView(button("Возобновить") { operate(call, "CALL_RESUME") })
                if (call.state != PhoneCallState.DISCONNECTING && call.mutable) {
                    calls.addView(button("Завершить") { operate(call, "CALL_HANGUP") })
                }
            }
        }
    }

    private fun dialFromPhone() {
        val value = number.text.toString()
        // Android selects its emergency account before the call leaves Telecom.
        try { TelecomCalls.dialLocal(value, null) } catch (error: Exception) { showError(error) }
    }

    private fun chooseSim(select: (SimAccount?) -> Unit) {
        val available = TelecomCalls.accounts(true)
        if (available.size < 2) { select(available.singleOrNull()); return }
        AlertDialog.Builder(this).setTitle("Выберите SIM-карту")
            .setItems(available.map { it.label }.toTypedArray()) { _, index -> select(available[index]) }
            .setNegativeButton("Отмена", null).show()
    }

    private fun showDtmf(call: PhoneCall) {
        val digits = "123456789*0#".toList()
        AlertDialog.Builder(this).setTitle("Тональный набор")
            .setItems(digits.map(Char::toString).toTypedArray()) { _, key -> operate(call, "CALL_SEND_DTMF", digits[key]) }
            .setNegativeButton("Закрыть", null).show()
    }

    private fun operate(call: PhoneCall, action: String, digit: Char? = null) {
        try { TelecomCalls.operate(call.id, action, remote = false, digit = digit) }
        catch (error: Exception) { showError(error) }
    }

    private fun showError(error: Exception) {
        val message = when ((error as? PhoneFault)?.code) {
            "INVALID_NUMBER" -> "Проверьте номер телефона."
            "PHONE_PERMISSION_REQUIRED" -> "Разрешите VOKS управлять телефонными вызовами."
            "CALL_NOT_FOUND", "CALL_STATE_CHANGED" -> "Состояние звонка уже изменилось."
            else -> "Android не выполнил действие."
        }
        Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
    }

    private fun dp(value: Int) = (value * resources.displayMetrics.density + 0.5f).toInt()
    private fun label(value: String, size: Float) = TextView(this).apply { text = value; textSize = size }
    private fun button(value: String, action: () -> Unit) = Button(this).apply {
        text = value; isAllCaps = false; setOnClickListener { action() }
    }
    private fun toggle(value: String, enabled: Boolean, action: (Boolean) -> Unit) = CheckBox(this).apply {
        text = value; isChecked = enabled; setOnCheckedChangeListener { _, checked -> action(checked) }
    }
}

internal fun PhoneCall.displayName() = name?.ifBlank { null } ?: number ?: if (hidden) "Скрытый номер" else "Вызов"

private fun PhoneCallState.label() = when (this) {
    PhoneCallState.IDLE -> "Ожидание"
    PhoneCallState.CONNECTING -> "Подключение"
    PhoneCallState.DIALING -> "Ожидание ответа"
    PhoneCallState.RINGING -> "Входящий вызов"
    PhoneCallState.ACTIVE -> "Разговор"
    PhoneCallState.HOLDING -> "На удержании"
    PhoneCallState.DISCONNECTING -> "Завершение"
    PhoneCallState.DISCONNECTED -> "Вызов завершён"
    PhoneCallState.ERROR -> "Ошибка вызова"
    PhoneCallState.UNKNOWN -> "Состояние уточняется"
}
