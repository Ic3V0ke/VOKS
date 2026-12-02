package dev.voks.agent

import android.Manifest
import android.app.Activity
import android.app.NotificationManager
import android.app.role.RoleManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import android.view.Gravity
import android.widget.LinearLayout
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import rikka.shizuku.Shizuku
import java.text.DateFormat
import java.util.Date

class MainActivity : Activity() {
    private enum class Tab { HOME, DEVICES, SETTINGS }
    private enum class Sheet { PAIR, THEME, BACKGROUND, SHIZUKU, SETUP, REVOKE, CONFIRM_AUDIO, ABOUT, LICENSES }
    private enum class Access { MISSING, STOPPED, DENIED, WRONG_MODE, READY }

    private data class Snapshot(
        val access: Access,
        val dialer: Boolean,
        val calls: Boolean,
        val lan: LanNetwork.Ui?,
        val connected: Boolean,
        val peer: String?,
        val computers: List<TrustedComputer>,
        val paused: Set<String>,
        val error: Boolean,
        val activeCall: Boolean,
        val returnedToPhone: Boolean,
    )

    private lateinit var prefs: AgentPreferences
    private lateinit var peers: TrustedComputers
    private lateinit var ui: AgentDesign
    private lateinit var diagnostics: AgentDiagnostics
    private val scope = MainScope()
    private var observing: Job? = null
    private var expiryJob: Job? = null
    private var expiryTime = 0L
    private var tab = Tab.HOME
    private var diagnosticOpen = false
    private var overlay: Sheet? = null
    private var revokeTarget: TrustedComputer? = null
    private var pendingPair = false
    private var ownPair = false
    private var pairingPeers = emptySet<String>()
    private var setupReview: Int? = null
    private var setupProgress = 0
    private var lastState: Snapshot? = null
    private var report: JSONObject? = null
    private var busy = false
    private var returningScroll = 0
    private var themeChanged = false
    private val binderReceived = Shizuku.OnBinderReceivedListener { AgentUpdates.post() }
    private val binderDead = Shizuku.OnBinderDeadListener { AgentUpdates.post() }
    private val permissionResult = Shizuku.OnRequestPermissionResultListener { code, granted ->
        if (code == SHIZUKU_REQUEST && granted != PackageManager.PERMISSION_GRANTED) {
            inform("Разрешите VOKS доступ в списке приложений Shizuku.")
        }
        AgentUpdates.post()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        prefs = AgentPreferences(this)
        peers = TrustedComputers(this)
        ui = AgentDesign(this, prefs) { go(Tab.entries[it]) }
        setTheme(if (ui.dark) android.R.style.Theme_Material_NoActionBar else android.R.style.Theme_Material_Light_NoActionBar)
        super.onCreate(savedInstanceState)
        diagnostics = AgentDiagnostics(applicationContext)
        TelecomCalls.init(this)
        if (!prefs.welcomeSeen && peers.list().isNotEmpty() && isVoksDialer()) prefs.setupDone = true
        tab = Tab.entries.firstOrNull { it.name == savedInstanceState?.getString("tab") } ?: Tab.HOME
        diagnosticOpen = savedInstanceState?.getBoolean("diagnostic") == true
        overlay = if (savedInstanceState == null) {
            if (prefs.setupDone) null else Sheet.SETUP
        } else Sheet.entries.firstOrNull { it.name == savedInstanceState.getString("sheet") && it != Sheet.REVOKE }
        setupReview = savedInstanceState?.getInt("setupReview")?.takeIf { it in 1..5 }
        returningScroll = savedInstanceState?.getInt("scroll") ?: 0
        ownPair = savedInstanceState?.getBoolean("ownPair") == true
        pendingPair = savedInstanceState?.getBoolean("pendingPair") == true
        pairingPeers = savedInstanceState?.getStringArrayList("pairingPeers")?.toSet().orEmpty()
        Shizuku.addBinderReceivedListener(binderReceived)
        Shizuku.addBinderDeadListener(binderDead)
        Shizuku.addRequestPermissionResultListener(permissionResult)
        ui.mount()
        render()
        if (savedInstanceState?.getBoolean("themeChanged") == true) ui.announce("Тема изменена")
    }

    override fun onStart() {
        super.onStart()
        observing = scope.launch { AgentUpdates.changes.collect { render(force = false) } }
    }

    override fun onResume() {
        super.onResume()
        BridgeService.resumeIfEnabled(this)
        render()
        scope.launch {
            val current = diagnostics.latest()
            if (!busy && report?.toString() != current?.toString()) { report = current; render() }
        }
    }

    override fun onStop() {
        observing?.cancel()
        super.onStop()
    }

    override fun onDestroy() {
        Shizuku.removeBinderReceivedListener(binderReceived)
        Shizuku.removeBinderDeadListener(binderDead)
        Shizuku.removeRequestPermissionResultListener(permissionResult)
        scope.cancel()
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (overlay == null && prefs.setupDone) go(Tab.HOME)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("tab", tab.name)
        outState.putBoolean("diagnostic", diagnosticOpen)
        outState.putString("sheet", overlay?.name)
        outState.putInt("setupReview", setupReview ?: 0)
        outState.putInt("scroll", ui.scrollPosition())
        outState.putBoolean("themeChanged", themeChanged)
        outState.putBoolean("ownPair", ownPair)
        outState.putBoolean("pendingPair", pendingPair)
        outState.putStringArrayList("pairingPeers", ArrayList(pairingPeers))
        super.onSaveInstanceState(outState)
    }

    @Deprecated("Retains the platform back button for nested Agent screens.")
    override fun onBackPressed() {
        when {
            overlay != null -> dismiss()
            diagnosticOpen -> closeDiagnostics()
            tab != Tab.HOME -> go(Tab.HOME)
            else -> super.onBackPressed()
        }
    }

    private fun go(target: Tab) {
        if (tab == target && !diagnosticOpen) return
        tab = target
        diagnosticOpen = false
        render(reset = true, animate = true)
    }

    private fun openDiagnostics() {
        diagnosticOpen = true
        render(reset = true, animate = true)
    }

    private fun closeDiagnostics() {
        diagnosticOpen = false
        render(reset = true, animate = true)
    }

    private fun show(target: Sheet) {
        overlay = target
        render()
    }

    private fun cancelPair() {
        if (!ownPair) return
        ownPair = false
        pendingPair = false
        BridgeService.cancelLanPairing()
    }

    private fun dismiss() {
        overlay = null
        setupReview = null
        setupProgress = 0
        cancelPair()
        ui.closeSheet()
        render()
    }

    private fun inform(text: String) {
        render()
        ui.announce(text)
    }

    @Suppress("DEPRECATION")
    private fun snapshot(): Snapshot {
        val installed = runCatching { packageManager.getApplicationInfo(SHIZUKU_PACKAGE, 0) }.isSuccess
        val access = when {
            !installed -> Access.MISSING
            !Shizuku.pingBinder() -> Access.STOPPED
            shizukuReady() -> Access.READY
            runCatching { Shizuku.checkSelfPermission() }.getOrNull() == PackageManager.PERMISSION_GRANTED -> Access.WRONG_MODE
            else -> Access.DENIED
        }
        val dialer = isVoksDialer()
        val computers = peers.list()
        val lan = BridgeService.lanState()
        return Snapshot(access, dialer, dialer && phonePermissions.all { hasPermission(it) }, lan, BridgeService.connected(),
            BridgeService.connectedPeer(), computers, computers.map { it.pin }.filter(BridgeService::peerPaused).toSet(),
            BridgeService.startupFailed || lan?.error == true,
            TelecomCalls.liveCalls().any { it.state == PhoneCallState.ACTIVE || it.state == PhoneCallState.HOLDING },
            BridgeService.returnedToPhone())
    }

    private fun results() = rateResults(report?.takeIf { it.optJSONObject("device")?.optString("firmware") == Build.DISPLAY })

    private fun result(state: Snapshot, rows: List<Triple<String, ProbeStatus, Map<Int, Pair<ProbeStatus, ProbeStatus>>>> = results()) =
        compatibility(state.calls && state.access !in setOf(Access.DENIED, Access.WRONG_MODE),
            state.access == Access.READY && prefs.confirmedAudio(), rows.map { it.second }, rows.flatMap { it.third.values })

    private fun render(force: Boolean = true, reset: Boolean = false, animate: Boolean = false) {
        var state = snapshot()
        if (pendingPair && state.lan?.address != null) {
            pendingPair = false
            BridgeService.beginLanPairing()
            state = snapshot()
        }
        val expires = state.lan?.pairing?.expiresAt ?: 0L
        if (expiryTime != expires) {
            expiryTime = expires
            expiryJob?.cancel()
            if (expires > 0) expiryJob = scope.launch {
                delay((expires - SystemClock.elapsedRealtime()).coerceAtLeast(1L))
                if (expires != BridgeService.lanState()?.pairing?.expiresAt) render()
            }
        }
        if (!force && lastState == state) return
        lastState = state
        val paired = ownPair && state.computers.any { it.pin !in pairingPeers }
        if (paired) {
            ownPair = false
            pendingPair = false
            if (overlay == Sheet.PAIR) { overlay = null; ui.closeSheet() }
        }
        ui.page(tab.ordinal, reset, animate) {
            when {
                diagnosticOpen -> diagnostic(state)
                tab == Tab.HOME -> home(state)
                tab == Tab.DEVICES -> devices(state)
                else -> settings(state)
            }
        }
        if (returningScroll > 0) { ui.restoreScroll(returningScroll); returningScroll = 0 }
        renderSheet(state)
        if (paired) ui.announce("Компьютер сопряжён")
    }

    private fun LinearLayout.home(s: Snapshot) = with(ui) {
        val computer = s.computers.firstOrNull { it.pin == s.peer } ?: s.computers.maxByOrNull { it.lastSeen }
        val unsupported = result(s) == Compatibility.UNSUPPORTED
        val ready = computer != null && s.connected && s.access == Access.READY && s.calls && !unsupported && !s.error
        val (status, desc) = when {
            computer == null -> "Подключите компьютер" to "Сопрягите VOKS с компьютером один раз."
            s.access != Access.READY -> "Требуется Shizuku" to "Запустите Shizuku, чтобы восстановить доступ к звонкам."
            !s.calls || unsupported -> "Телефония недоступна" to "Проверьте разрешения и совместимость телефона."
            s.error -> "Ошибка подключения" to "Проверьте Wi-Fi. Телефон продолжает работать в обычном режиме."
            !s.connected -> "Компьютер не в сети" to "Телефон продолжает работать в обычном режиме."
            else -> "Всё готово" to "Звоните и отвечайте прямо с компьютера."
        }
        add(top(iconButton(R.drawable.voks_gear, "Настройки") { go(Tab.SETTINGS) }), 5)
        add(headline("Подключение", badge(if (ready) "В сети" else "Ожидание", ready)), 19)
        add(column().apply {
            add(connectionDiagram(this@MainActivity, ready, s.connected), 12, 325, if (narrow) 100 else 104, Gravity.CENTER_HORIZONTAL)
            add(text(status, 31, weight = 700, tracking = -.035f).apply {
                gravity = Gravity.CENTER
                isAccessibilityHeading = true
            }, 10)
            add(paragraph(desc, center = true), 6, 285, align = Gravity.CENTER_HORIZONTAL)
            when {
                ready -> add(horizontal().apply {
                    addView(icon(R.drawable.voks_shield, good), LinearLayout.LayoutParams(dp(14), dp(14)))
                    val label = if (s.peer != null) "Защищённое LAN-соединение" else "Резервное подключение Wireless ADB"
                    addView(text(label, 12, good, 600), LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(5) })
                }, 12, -2, align = Gravity.CENTER_HORIZONTAL)
                computer == null -> add(button("Подключить компьютер") { requestPair() }, 17, 280, align = Gravity.CENTER_HORIZONTAL)
                s.access != Access.READY -> add(button("Восстановить Shizuku") { show(Sheet.SHIZUKU) }, 17, 280, align = Gravity.CENTER_HORIZONTAL)
                !s.calls || unsupported -> add(button("Проверить совместимость") { openDiagnostics() }, 17, 280, align = Gravity.CENTER_HORIZONTAL)
                else -> add(button("Повторить подключение") { startConnection() }, 17, 280, align = Gravity.CENTER_HORIZONTAL)
            }
            add(space(13))
        }, 15)
        if (s.returnedToPhone) add(hint("Соединение потеряно. Разговор продолжается на телефоне."))
        section("Ваши устройства") {
            val online = computer != null && s.peer == computer.pin
            item(R.drawable.voks_monitor, computer?.name ?: "Нет компьютера",
                if (computer == null) "Добавьте доверенное устройство" else "Windows · VOKS Desktop",
                value = if (online) "Подключён" else "Не в сети", ok = online, tone = RowTone.BLUE, action = { go(Tab.DEVICES) })
        }
        add(space(6))
        section("Состояние системы", "VOKS работает в фоне. Когда ПК недоступен, звонки остаются на телефоне.") {
            item(R.drawable.voks_shield, "Shizuku", value = accessLabel(s.access), ok = s.access == Access.READY,
                tone = if (s.access == Access.READY) RowTone.GREEN else RowTone.RED, action = { show(Sheet.SHIZUKU) })
            item(R.drawable.voks_phone, "Телефония", value = if (s.calls && !unsupported) "Доступна" else "Недоступна",
                ok = s.calls && !unsupported, tone = RowTone.GREEN, action = { openDiagnostics() })
            item(R.drawable.voks_refresh, "Автоподключение", tone = RowTone.BLUE, checked = prefs.autoConnect, change = ::autoConnect)
        }
        add(foot("VOKS Agent · Локальное соединение"), 22)
    }

    private fun LinearLayout.devices(s: Snapshot) = with(ui) {
        add(top(iconButton(R.drawable.voks_plus, "Добавить компьютер") { requestPair() }), 5)
        add(headline("Устройства"), 19)
        add(hint("Управляйте компьютерами, которым разрешён доступ к телефонии."), 16)
        val time = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT)
        val sorted = s.computers.sortedWith(compareByDescending<TrustedComputer> { it.pin == s.peer }.thenByDescending { it.lastSeen })
        if (sorted.isEmpty()) {
            add(heading("Нет устройств", 31).apply { gravity = Gravity.CENTER }, 35)
            add(paragraph("Подключите компьютер, чтобы начать пользоваться VOKS.", center = true), 6, 285, align = Gravity.CENTER_HORIZONTAL)
        }
        sorted.forEachIndexed { index, computer ->
            val online = computer.pin == s.peer
            val stopped = computer.pin in s.paused
            add(group {
                add(horizontal().apply {
                    setPadding(dp(17), dp(22), dp(17), dp(18))
                    addView(deviceTile(R.drawable.voks_monitor_diagram, 64, 34), LinearLayout.LayoutParams(dp(64), dp(64)))
                    addView(column().apply {
                        add(heading(computer.name, 21))
                        add(text("Windows · VOKS Desktop", 13, muted), 4)
                        add(text(when {
                            online -> "Подключён сейчас"
                            stopped -> "Подключение приостановлено"
                            else -> "Не в сети"
                        }, 13, if (online) good else muted), 4)
                    }, LinearLayout.LayoutParams(0, -2, 1f).apply { marginStart = dp(15); marginEnd = dp(12) })
                    addView(icon(R.drawable.voks_shield, good), LinearLayout.LayoutParams(dp(24), dp(24)))
                })
                val trust = if (computer.lastSeen > 0 && !online) "Последнее подключение · ${time.format(Date(computer.lastSeen))}" else "Сопряжение сохранено"
                item(R.drawable.voks_lock, "Доверенное устройство", trust, "LAN")
                item(if (online) R.drawable.voks_power else R.drawable.voks_refresh,
                    if (online) "Отключить" else "Подключить", tone = RowTone.BLUE, action = {
                        if (online) {
                            BridgeService.pausePeer(computer.pin)
                            inform("Соединение отключено")
                        } else {
                            BridgeService.resumePeer(computer.pin)
                            startConnection(resumePeers = false)
                        }
                    })
                item(R.drawable.voks_close, "Отозвать доверие", tone = RowTone.RED,
                    action = { revokeTarget = computer; show(Sheet.REVOKE) })
            }, if (index == 0) 20 else 12)
        }
        add(button("Добавить компьютер", R.drawable.voks_plus) { requestPair() }, 12)
        add(hint("Сопряжение выполняется один раз. При повторном подключении код не требуется."), 9)
        if (sorted.size > 1) add(button("Очистить данные сопряжения", primary = false) {
            revokeTarget = null
            show(Sheet.REVOKE)
        }, 15)
    }

    private fun LinearLayout.settings(s: Snapshot) = with(ui) {
        add(top(badge("Локально")), 5)
        add(headline("Настройки"), 19)
        section("Подключение") {
            item(R.drawable.voks_monitor, "Доверенные компьютеры", value = s.computers.size.toString(), tone = RowTone.BLUE, action = { go(Tab.DEVICES) })
            item(R.drawable.voks_refresh, "Автоподключение", checked = prefs.autoConnect, change = ::autoConnect)
            item(R.drawable.voks_shield, "Восстановление Shizuku", tone = RowTone.GREEN, action = { show(Sheet.SHIZUKU) })
        }
        add(space(6))
        section("Работа приложения") {
            item(R.drawable.voks_battery, "Фоновая работа", tone = RowTone.GREEN, action = { show(Sheet.BACKGROUND) })
            item(R.drawable.voks_bell, "Уведомления", tone = RowTone.BLUE, checked = notificationsEnabled(), action = ::notificationSettings)
            item(R.drawable.voks_lock, "Скрывать номера на экране", checked = !prefs.showCaller, change = { prefs.showCaller = !it })
        }
        add(space(6))
        section("Оформление") {
            item(R.drawable.voks_moon, "Тема", value = themeLabel(prefs.theme), action = { show(Sheet.THEME) })
            item(R.drawable.voks_activity, "Уменьшить движение", checked = prefs.reduceMotion, change = { prefs.reduceMotion = it })
        }
        add(space(6))
        section("Дополнительно") {
            item(R.drawable.voks_info, "Первоначальная настройка", action = { setupReview = 1; show(Sheet.SETUP) })
            item(R.drawable.voks_activity, "Для разработчиков", action = ::openDiagnostics)
            item(R.drawable.voks_info, "О приложении", action = { show(Sheet.ABOUT) })
        }
        add(foot("VOKS Agent · Локальное соединение"), 22)
    }

    private fun LinearLayout.diagnostic(s: Snapshot) = with(ui) {
        val rows = results()
        val routeStatus = result(s, rows)
        add(backTitle("Диагностика", ::closeDiagnostics), 3)
        add(space(13))
        section("Доступность") {
            item(R.drawable.voks_shield, "Shizuku", value = accessLabel(s.access), ok = s.access == Access.READY, action = { show(Sheet.SHIZUKU) })
            item(R.drawable.voks_phone, "Телефонные маршруты", value = when (routeStatus) {
                Compatibility.CONFIRMED -> "Доступны"
                Compatibility.PERMISSIONS -> "Нет доступа"
                Compatibility.UNSUPPORTED -> "Недоступны"
                else -> "Нужна проверка"
            }, ok = routeStatus == Compatibility.CONFIRMED, action = if (!s.calls) ::requestPhoneRole else null)
            item(R.drawable.voks_wifi, "LAN-соединение", value = if (s.peer != null) "Активно" else "Нет", ok = s.peer != null)
            item(R.drawable.voks_mobile, "Устройство", "${Build.MODEL} · Android ${Build.VERSION.RELEASE}", "SDK ${Build.VERSION.SDK_INT}")
        }
        add(button(if (busy) "Проверка…" else "Запустить диагностику", R.drawable.voks_refresh,
            enabled = !busy && !s.activeCall, spinning = busy, action = ::runProbe), 18)
        if (s.activeCall) add(hint("Запустите проверку после завершения вызова."), 9)
        if (report != null) {
            val details = buildString {
                appendLine(routeStatus.label)
                rows.forEach { (name, status, endpoints) ->
                    appendLine()
                    appendLine("$name · ${status.label()}")
                    candidateRates.forEach { rate ->
                        val (rx, tx) = endpoints[rate] ?: (ProbeStatus.NOT_TESTED to ProbeStatus.NOT_TESTED)
                        appendLine("$rate Гц · приём ${rx.label().lowercase()} · передача ${tx.label().lowercase()}")
                    }
                }
            }
            add(hint(details.trim()).apply {
                background = shape(bg, 15, line)
                setPadding(dp(14), dp(14), dp(14), dp(14))
            }, 12)
        }
        if (prefs.canConfirmAudio() && !prefs.confirmedAudio()) add(button("Подтвердить звук в обе стороны", primary = false) { show(Sheet.CONFIRM_AUDIO) }, 12)
        add(button("Экспорт отчёта", primary = false, enabled = report != null && !busy, action = ::exportReport), 12)
        section("Дополнительно") {
            item(R.drawable.voks_activity, "Аудиотесты и журнал", action = { startActivity(Intent(this@MainActivity, DeveloperActivity::class.java)) })
            item(R.drawable.voks_phone, if (s.calls) "Открыть телефон" else "Настроить телефонию", action = {
                if (s.calls) startActivity(Intent(Intent.ACTION_DIAL).setClass(this@MainActivity, PhoneActivity::class.java)) else requestPhoneRole()
            })
            if (!hasPermission(Manifest.permission.READ_CONTACTS)) item(R.drawable.voks_person, "Доступ к контактам на ПК", action = {
                requestMissing(Manifest.permission.READ_CONTACTS)
            })
        }
    }

    private fun renderSheet(s: Snapshot) = with(ui) {
        when (overlay) {
            null -> Unit
            Sheet.PAIR -> sheet("Добавить компьютер", ::dismiss) { pairing(s) }
            Sheet.THEME -> sheet("Оформление", ::dismiss) {
                add(group(inSheet = true) {
                    AgentTheme.entries.forEach { choice ->
                        item(null, themeLabel(choice), selected = prefs.theme == choice, action = {
                            if (prefs.theme == choice) dismiss() else {
                                prefs.theme = choice
                                this@MainActivity.overlay = null
                                themeChanged = true
                                recreate()
                            }
                        })
                    }
                })
                add(space(15))
            }
            Sheet.BACKGROUND -> sheet("Фоновая работа", ::dismiss) { backgroundSettings() }
            Sheet.SHIZUKU -> sheet("Shizuku", ::dismiss) { shizukuSettings(s.access) }
            Sheet.SETUP -> sheet("Настройка", ::dismiss) { setup(s) }
            Sheet.REVOKE -> sheet(if (revokeTarget == null) "Очистить данные сопряжения?" else "Отозвать доверие?", ::dismiss) {
                val label = revokeTarget?.name
                add(paragraph(if (label == null) "Для подключения компьютеров потребуется новое сопряжение."
                    else "$label больше не сможет управлять звонками. Для подключения потребуется новое сопряжение."))
                add(button(if (label == null) "Очистить данные" else "Отозвать доверие", danger = true, enabled = !busy, action = ::revoke), 18)
                add(button("Отмена", primary = false, action = ::dismiss), 9)
            }
            Sheet.CONFIRM_AUDIO -> sheet("Подтвердить звук", ::dismiss) {
                add(paragraph("Слышали друг друга через VOKS Desktop?"))
                add(button("Да, звук работал в обе стороны") { prefs.confirmAudio(); dismiss() }, 18)
                add(button("Отмена", primary = false, action = ::dismiss), 9)
            }
            Sheet.ABOUT -> sheet("О приложении", ::dismiss) { about() }
            Sheet.LICENSES -> sheet("Лицензии", ::dismiss) {
                val license = assets.open("Shizuku-API-MIT.txt").bufferedReader().use { it.readText() }
                add(paragraph("Shizuku API — MIT. Kotlin и Kotlin Coroutines — Apache License 2.0."))
                add(hint(license), 14)
                add(button("Готово", primary = false, action = ::dismiss), 18)
            }
        }
    }

    private fun LinearLayout.about() = with(ui) {
        add(stepMark(R.drawable.voks_phone, success = true), 15)
        add(heading("VOKS Agent").apply { gravity = Gravity.CENTER }, 20)
        add(paragraph("Мобильный компаньон VOKS.\nЛокальная телефония, без облачных серверов.", center = true), 8)
        add(hint("${BuildConfig.VERSION_NAME} Alpha · LAN 3 · телефония 2").apply { gravity = Gravity.CENTER }, 9)
        add(button("Лицензии", primary = false) { show(Sheet.LICENSES) }, 18)
        add(button("Готово", primary = false, action = ::dismiss), 9)
    }

    private fun LinearLayout.pairing(s: Snapshot, cancelButton: Boolean = true) = with(ui) {
        val pair = s.lan?.pairing
        add(paragraph("Откройте VOKS Desktop и выберите подключение нового телефона. Подтвердите совпадающий код на обоих устройствах."))
        when {
            pair?.code != null -> {
                add(text(pair.code, 24, weight = 650, tracking = .12f).apply {
                    gravity = Gravity.CENTER
                    background = shape(bg, 20)
                    setPadding(dp(12), dp(18), dp(12), dp(18))
                    setTextIsSelectable(true)
                }, 18)
                add(button("Код совпадает") { BridgeService.approveLanPairing() }, 15)
            }
            pair?.armed == true -> {
                add(group(inSheet = true) { item(R.drawable.voks_monitor, "Ожидание компьютера", "В Desktop нажмите «Сопрячь телефон».") }, 18)
                s.lan.address?.let { add(hint("Адрес для ручного поиска · $it").apply { setTextIsSelectable(true) }, 9) }
            }
            pendingPair -> add(hint("Ожидание локального подключения. Проверьте Wi-Fi."), 18)
            s.computers.size >= TrustedComputers.MAX_COMPUTERS -> add(hint("Достигнут предел доверенных компьютеров. Отзовите доверие к одному из них."), 18)
            else -> add(button("Начать сопряжение", R.drawable.voks_plus) { startPairing(s) }, 18)
        }
        if (cancelButton) add(button("Отмена", primary = false, action = ::dismiss), 9)
    }

    private fun requestPair() {
        val s = snapshot()
        overlay = Sheet.PAIR
        if (s.computers.size < TrustedComputers.MAX_COMPUTERS) startPairing(s) else render()
    }

    private fun startPairing(s: Snapshot) {
        pairingPeers = s.computers.map { it.pin }.toSet()
        ownPair = true
        pendingPair = true
        startConnection(resumePeers = false, announce = false)
    }

    private fun startConnection(resumePeers: Boolean = true, announce: Boolean = true) {
        BridgeService.setEnabled(this, true)
        if (resumePeers) BridgeService.resumePeer()
        if (!BridgeService.start(this)) {
            pendingPair = false
            inform("Не удалось запустить подключение. Оставьте VOKS открытым и повторите попытку.")
        } else if (announce) inform("Поиск компьютера…") else render()
    }

    private fun revoke() {
        val pin = revokeTarget?.pin
        busy = true
        dismiss()
        scope.launch {
            val removed = try {
                withContext(Dispatchers.IO) { BridgeService.revokeLanPeer(applicationContext, pin) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                AgentLog.add("TRUST_${error.javaClass.simpleName}")
                false
            } finally { busy = false }
            inform(if (removed) "Доверие отозвано." else "Не удалось изменить список компьютеров.")
        }
    }

    private fun setupStep(s: Snapshot) = setupReview ?: when {
        !prefs.setupDone && !prefs.welcomeSeen -> 1
        s.access != Access.READY -> 2
        !s.calls || !prefs.setupDone && !prefs.compatibilityReviewed -> 3
        !prefs.setupDone && !prefs.backgroundReviewed -> 4
        else -> 5
    }

    private fun LinearLayout.setup(s: Snapshot) = with(ui) {
        val step = setupStep(s)
        val (icon, title, description) = setupSteps[step - 1]
        add(SetupProgress(this@MainActivity, this, setupProgress, step), height = 4)
        setupProgress = step
        add(hint("Шаг $step из 5").apply { gravity = Gravity.CENTER }, 20)
        add(stepMark(icon), 15)
        add(heading(title).apply { gravity = Gravity.CENTER }, 20)
        add(paragraph(description, center = true), 10)
        when (step) {
            1 -> add(button("Продолжить") { prefs.welcomeSeen = true; advanceSetup(step) }, 18)
            2 -> if (s.access == Access.READY) add(button("Продолжить") { advanceSetup(step) }, 18)
                else add(button(shizukuAction(s.access)) { recoverShizuku(s.access) }, 18)
            3 -> when {
                !s.calls -> add(button(if (s.dialer) "Разрешить звонки" else "Выбрать приложение телефона", action = ::requestPhoneRole), 18)
                !prefs.setupDone && !prefs.compatibilityReviewed && report == null ->
                    add(button(if (busy) "Проверка…" else "Проверить аудиомаршруты", R.drawable.voks_refresh, enabled = !busy && !s.activeCall,
                        spinning = busy, action = ::runProbe), 18)
                else -> add(button("Продолжить") { prefs.compatibilityReviewed = true; advanceSetup(step) }, 18)
            }
            4 -> {
                add(button("Продолжить") { prefs.backgroundReviewed = true; advanceSetup(step) }, 18)
                add(button("Настройки батареи", primary = false, action = ::batterySettings), 9)
                if (!notificationsEnabled()) add(button("Разрешить уведомления", primary = false, action = ::notificationSettings), 9)
            }
            5 -> if (s.computers.isNotEmpty()) {
                add(button("Завершить") {
                    prefs.setupDone = s.calls && s.access == Access.READY
                    dismiss()
                    ui.announce(if (s.peer != null) "Компьютер подключён" else "Настройка сохранена")
                }, 18)
                if (s.peer == null) add(button("Восстановить подключение", primary = false) { startConnection() }, 9)
            } else if (ownPair) {
                add(space(16))
                pairing(s, cancelButton = false)
            } else add(button("Добавить компьютер", R.drawable.voks_plus) { startPairing(s) }, 18)
        }
        if (step > 1) add(button("Назад", primary = false) {
            cancelPair()
            setupReview = step - 1
            render()
        }, 9)
    }

    private fun advanceSetup(step: Int) {
        setupReview = setupReview?.let { step + 1 }
        render()
    }

    private fun LinearLayout.backgroundSettings() = with(ui) {
        val power = getSystemService(PowerManager::class.java)
        add(paragraph("Для надёжного получения входящих звонков Agent должен иметь возможность работать при выключенном экране."))
        add(group(inSheet = true) {
            item(R.drawable.voks_battery, "Энергосбережение", value = if (power?.isPowerSaveMode == true) "Включено" else "Выключено")
            item(R.drawable.voks_bell, "Уведомления", value = if (notificationsEnabled()) "Включены" else "Выключены", action = ::notificationSettings)
        }, 18)
        add(button("Открыть настройки батареи", action = ::batterySettings), 16)
        add(hint(if (power?.isIgnoringBatteryOptimizations(packageName) == true) "Ограничение батареи для VOKS снято."
            else "Для VOKS действуют стандартные ограничения батареи Android."), 9)
        if (Build.MANUFACTURER.lowercase() in setOf("tecno", "infinix", "itel")) {
            add(hint("Если HiOS останавливает VOKS или Shizuku, проверьте работу в фоне и автозапуск обоих приложений."), 9)
            add(button("Сведения о VOKS", primary = false) { launch(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName"))) }, 9)
        }
    }

    private fun LinearLayout.shizukuSettings(access: Access) = with(ui) {
        val desc = when (access) {
            Access.READY -> "Привилегированный сервис запущен. VOKS готов работать с телефонными звонками."
            Access.MISSING -> "Установите Shizuku с официального сайта, затем вернитесь в Agent."
            Access.DENIED -> "Разрешите доступ по запросу VOKS или в списке разрешённых приложений Shizuku."
            else -> "Откройте Shizuku и нажмите «Запустить» в разделе беспроводной отладки. Сопряжение с ПК сохраняется."
        }
        add(paragraph(desc))
        add(group(inSheet = true) {
            item(R.drawable.voks_shield, "Статус", value = accessLabel(access), ok = access == Access.READY, tone = RowTone.GREEN)
        }, 18)
        add(button(shizukuAction(access)) { recoverShizuku(access) }, 16)
        add(button("Закрыть", primary = false, action = ::dismiss), 9)
    }

    private fun shizukuAction(access: Access) = when (access) {
        Access.MISSING -> "Открыть сайт Shizuku"
        Access.DENIED -> "Разрешить доступ VOKS"
        Access.READY -> "Проверить состояние"
        else -> "Открыть Shizuku"
    }

    private fun recoverShizuku(access: Access) {
        when (access) {
            Access.MISSING -> launch(Intent(Intent.ACTION_VIEW, Uri.parse("https://shizuku.rikka.app/download/")))
            Access.DENIED -> requestShizuku()
            Access.READY -> inform(if (shizukuReady()) "Shizuku готов" else "Проверьте запуск Shizuku")
            else -> openShizuku()
        }
    }

    private fun accessLabel(access: Access) = when (access) {
        Access.MISSING -> "Не установлен"
        Access.STOPPED -> "Не запущен"
        Access.DENIED -> "Нет доступа"
        Access.WRONG_MODE -> "Нужен режим ADB"
        Access.READY -> "Готов"
    }

    private fun themeLabel(theme: AgentTheme) = if (theme == AgentTheme.SYSTEM) "Системная" else theme.label

    private fun autoConnect(enabled: Boolean) {
        prefs.autoConnect = enabled
        if (enabled) BridgeService.resumeIfEnabled(this)
        ui.announce(if (enabled) "Автоподключение включено" else "Автоподключение выключено")
    }

    private fun batterySettings() = launch(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
    private fun notificationsEnabled() = getSystemService(NotificationManager::class.java)?.areNotificationsEnabled() == true

    private fun notificationSettings() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !hasPermission(Manifest.permission.POST_NOTIFICATIONS)
            && !getPreferences(MODE_PRIVATE).getBoolean("askedNotifications", false)) {
            getPreferences(MODE_PRIVATE).edit().putBoolean("askedNotifications", true).apply()
            requestMissing(Manifest.permission.POST_NOTIFICATIONS)
        } else launch(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName))
    }

    private fun runProbe() {
        busy = true
        render()
        scope.launch {
            try {
                report = diagnostics.run()
                if (probeStatus(report?.optJSONObject("userService")) != ProbeStatus.SUPPORTED) {
                    ui.announce("Проверьте запуск Shizuku и разрешение VOKS")
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                AgentLog.add("PROBE_${error.javaClass.simpleName}")
                ui.announce("Не удалось выполнить диагностику")
            } finally { busy = false; if (!isDestroyed) render() }
        }
    }

    @Suppress("DEPRECATION")
    private fun exportReport() { startActivityForResult(agentReportDestination(), EXPORT_REQUEST) }

    private fun openShizuku() = launch(packageManager.getLaunchIntentForPackage(SHIZUKU_PACKAGE))

    private fun requestShizuku() {
        try {
            when {
                !Shizuku.pingBinder() -> inform("Запустите Shizuku и повторите попытку.")
                shizukuReady() -> inform("Доступ к Shizuku уже выдан.")
                Shizuku.shouldShowRequestPermissionRationale() -> openShizuku()
                else -> Shizuku.requestPermission(SHIZUKU_REQUEST)
            }
        } catch (error: Exception) {
            AgentLog.add("SHIZUKU_${error.javaClass.simpleName}")
            inform("Не удалось запросить доступ. Откройте Shizuku и проверьте разрешение VOKS.")
        }
    }

    @Suppress("DEPRECATION")
    private fun requestPhoneRole() {
        if (isVoksDialer()) {
            requestMissing(*phonePermissions)
            return
        }
        val roles = getSystemService(RoleManager::class.java)
        if (roles?.isRoleAvailable(RoleManager.ROLE_DIALER) == true) {
            runCatching { startActivityForResult(roles.createRequestRoleIntent(RoleManager.ROLE_DIALER), DIALER_REQUEST) }
                .onFailure { inform("Не удалось открыть список приложений телефона.") }
        } else inform("Android не разрешает сменить приложение телефона на этом устройстве.")
    }

    private fun requestMissing(vararg permissions: String) {
        val missing = permissions.filterNot { hasPermission(it) }
        if (missing.isNotEmpty()) requestPermissions(missing.toTypedArray(), ANDROID_REQUEST)
    }

    @Deprecated("Uses the platform role and document picker result.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == EXPORT_REQUEST && resultCode == RESULT_OK) data?.data?.let { uri ->
            scope.launch {
                val source = report ?: diagnostics.latest()
                val saved = source != null && diagnostics.export(source, uri)
                ui.announce(if (saved) "Отчёт сохранён" else "Не удалось сохранить отчёт")
            }
        }
        if (requestCode == DIALER_REQUEST) {
            if (isVoksDialer()) requestMissing(*phonePermissions)
            else inform("Выберите VOKS в списке приложений телефона, чтобы продолжить.")
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != ANDROID_REQUEST) return
        if (grantResults.any { it != PackageManager.PERMISSION_GRANTED }) {
            inform("Разрешение не выдано. Его можно изменить в системных настройках VOKS.")
        } else render()
    }

    private fun launch(intent: Intent?) {
        if (intent == null || runCatching { startActivity(intent) }.isFailure) inform("Не удалось открыть экран. Проверьте настройки телефона.")
    }

    private companion object {
        const val SHIZUKU_REQUEST = 41
        const val EXPORT_REQUEST = 42
        const val DIALER_REQUEST = 43
        const val ANDROID_REQUEST = 45
        val phonePermissions = arrayOf(Manifest.permission.CALL_PHONE, Manifest.permission.READ_PHONE_STATE)
        val setupSteps = listOf(
            Triple(R.drawable.voks_mobile, "Добро пожаловать", "VOKS позволяет пользоваться обычными мобильными звонками с компьютера."),
            Triple(R.drawable.voks_shield, "Проверка Shizuku", "Установите и запустите Shizuku, затем разрешите VOKS доступ."),
            Triple(R.drawable.voks_phone, "Доступ к звонкам", "Проверьте разрешения и поддерживаемые телефонные аудиомаршруты."),
            Triple(R.drawable.voks_battery, "Фоновая работа", "Разрешите работу Agent в фоне, чтобы не пропускать входящие вызовы."),
            Triple(R.drawable.voks_monitor, "Сопряжение с ПК", "Откройте VOKS Desktop и подтвердите сопряжение в локальной сети."),
        )
    }
}
