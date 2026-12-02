package dev.voks.agent

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date

class DeveloperActivity : Activity() {
    private val scope = MainScope()
    private lateinit var ui: AgentUi
    private lateinit var diagnostics: AgentDiagnostics
    private var report: JSONObject? = null
    private var busy = false
    private var message = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        ui = AgentUi(this, AgentPreferences(this))
        ui.applyTheme()
        super.onCreate(savedInstanceState)
        diagnostics = AgentDiagnostics(applicationContext)
        render()
        scope.launch { report = diagnostics.latest(); render() }
    }

    override fun onDestroy() { scope.cancel(); super.onDestroy() }

    private fun render() = with(ui) {
        page {
            add(button("Назад") { finish() }, 0)
            add(title("Для разработчиков"), 17)
            add(subtitle("Проверки аудиомаршрутов и локальные отчёты"), 2)
            if (message.isNotBlank()) add(text(message))
            add(button("Системная диагностика", enabled = !busy) { runProbe() })
            add(button("Аудиотест в активном звонке", enabled = !busy) {
                AlertDialog.Builder(this@DeveloperActivity).setTitle("Проверка аудиомаршрутов")
                    .setMessage("Запустите тест во время согласованного соединённого вызова без активного моста. Agent проверит аудиообъекты и освободит их без передачи звука.")
                    .setPositiveButton("Проверить") { _, _ -> runProbe(active = true) }.setNegativeButton("Отмена", null).show()
            })
            add(button("Проверить сервис Shizuku", enabled = !busy) { runProbe(serviceOnly = true) })
            add(button("Экспорт отчёта", enabled = report != null && !busy) { exportReport() })
            add(button("Журнал событий") { showLog() })
            val shizuku = shizukuSnapshot(this@DeveloperActivity)
            add(card {
                add(heading("Shizuku"), 0)
                add(subtitle("Версия ${shizuku.optString("installedVersion", "—")} · UID ${shizuku.optString("serverUid", "—")}"))
            })
            report?.let { current ->
                add(card {
                    add(heading("Последний отчёт"), 0)
                    add(text(current.toString(2), 13).apply { setTextIsSelectable(true) })
                })
            }
        }
    }

    private fun runProbe(active: Boolean = false, serviceOnly: Boolean = false) {
        busy = true
        message = "Выполняется проверка…"
        render()
        scope.launch {
            try {
                val result = diagnostics.run(active, serviceOnly)
                if (!serviceOnly) report = result
                message = if (probeStatus(result.optJSONObject("userService")) == ProbeStatus.SUPPORTED) "Проверка завершена."
                    else "Проверьте запуск Shizuku и доступ VOKS."
                if (serviceOnly) AlertDialog.Builder(this@DeveloperActivity).setTitle("Сервис Shizuku")
                    .setMessage(result.optJSONObject("userService")?.toString(2)).setPositiveButton("Закрыть", null).show()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                AgentLog.add("PROBE_${error.javaClass.simpleName}")
                message = if (BridgeService.inSession) "Остановите аудиомост перед проверкой." else "Не удалось выполнить диагностику."
            } finally { busy = false; if (!isDestroyed) render() }
        }
    }

    private fun showLog() {
        val format = DateFormat.getTimeInstance(DateFormat.MEDIUM)
        val events = AgentLog.read().asReversed().joinToString("\n") { (time, code) -> "${format.format(Date(time))}  $code" }
        AlertDialog.Builder(this).setTitle("Журнал событий").setMessage(events.ifBlank { "Событий пока нет." })
            .setPositiveButton("Закрыть", null).show()
    }

    @Suppress("DEPRECATION")
    private fun exportReport() {
        if (report != null) startActivityForResult(agentReportDestination(), 42)
    }

    @Deprecated("Uses the platform document picker result.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data
        if (requestCode != 42 || resultCode != RESULT_OK || uri == null) return
        scope.launch {
            val source = report ?: diagnostics.latest()
            val saved = source != null && diagnostics.export(source, uri)
            Toast.makeText(this@DeveloperActivity, if (saved) "Отчёт сохранён" else "Не удалось сохранить отчёт", Toast.LENGTH_SHORT).show()
        }
    }
}
