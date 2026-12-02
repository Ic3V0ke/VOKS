package dev.voks.agent

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.util.AtomicFile
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import rikka.shizuku.Shizuku
import java.io.File
import java.time.Instant

internal const val SHIZUKU_PACKAGE = "moe.shizuku.privileged.api"

internal fun agentReportDestination() = Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
    .setType("application/json").putExtra(Intent.EXTRA_TITLE, "voks-agent-probe.json")

internal class AgentDiagnostics(private val context: Context) {
    private val connection: PrivilegedAudioService = ShizukuConnection(context)
    private val reportFile = AtomicFile(File(context.filesDir, "probe-report.json"))

    suspend fun latest(): JSONObject? = withContext(Dispatchers.IO) {
        runCatching { JSONObject(reportFile.readFully().toString(Charsets.UTF_8)) }.getOrNull()
    }

    suspend fun export(report: JSONObject, uri: Uri): Boolean = withContext(Dispatchers.IO) {
        runCatching {
            val events = JSONArray(AgentLog.read().map { (time, code) -> JSONObject().put("time", time).put("code", code) })
            val data = JSONObject(report.toString()).put("agentEvents", events).toString(2).toByteArray(Charsets.UTF_8)
            checkNotNull(context.contentResolver.openOutputStream(uri, "wt")).use { it.write(data) }
        }.isSuccess
    }

    suspend fun run(allowActiveCall: Boolean = false, serviceOnly: Boolean = false): JSONObject {
        check(!BridgeService.inSession) { "AUDIO_BRIDGE_BUSY" }
        val report = collectReport(allowActiveCall, serviceOnly)
        if (!serviceOnly) withContext(Dispatchers.IO) {
            if (!saveReport(report)) AgentLog.add("DIAGNOSTIC_SAVE_FAILED")
        }
        return report
    }

    private fun saveReport(report: JSONObject): Boolean = try {
        val output = reportFile.startWrite()
        try {
            output.write(report.toString(2).toByteArray(Charsets.UTF_8))
            reportFile.finishWrite(output)
            true
        } catch (error: Exception) {
            reportFile.failWrite(output)
            false
        }
    } catch (_: Exception) { false }

    suspend fun collectReport(allowActiveCall: Boolean, serviceOnly: Boolean): JSONObject {
        val shizuku = shizukuSnapshot(context)
        val report = withContext(Dispatchers.IO) {
            JSONObject().put("schemaVersion", 1).put("source", "agent").put("observedAtUtc", Instant.now().toString())
                .put("device", JSONObject().put("manufacturer", Build.MANUFACTURER).put("model", Build.MODEL)
                    .put("androidRelease", Build.VERSION.RELEASE).put("sdk", Build.VERSION.SDK_INT)
                    .put("firmware", Build.DISPLAY))
                .put("shizuku", shizuku).put("activeEndpointsRequested", allowActiveCall)
                .put("appPermissions", permissionJson(checkPermissions(context)))
                .put("callState", AndroidCallState(context, context.getSystemService(AudioManager::class.java)).snapshot().json())
        }
        var uid: Int? = null
        val pending = backendReport(notTested(if (serviceOnly) "Service handshake only." else "Waiting for privileged diagnostics."))
        report.put("direct", pending).put("redirection", pending).put("shellPermissions", JSONObject())
        val state = when {
            shizuku.optString("status") != ProbeStatus.SUPPORTED.name -> notTested("Start the Shizuku server to bind.")
            !shizuku.optBoolean("permission") -> Finding(ProbeStatus.PERMISSION_DENIED, "Grant Shizuku permission first.")
            shizuku.optInt("serverUid", -1) != SHELL_UID ->
                Finding(ProbeStatus.UNSUPPORTED, "Start Shizuku in ADB shell mode (UID 2000).")
            else -> try {
                val result = connection.probe(allowActiveCall, serviceOnly)
                uid = result.uid
                result.report?.let { privileged ->
                    listOf("shellPermissions", "callState", "direct", "redirection").forEach { name ->
                        report.put(name, privileged.get(name))
                    }
                }
                if (uid == SHELL_UID) supported("UserService answered Binder IPC.")
                else Finding(ProbeStatus.UNSUPPORTED, "Unexpected UserService UID.")
            } catch (_: TimeoutCancellationException) {
                Finding(ProbeStatus.ERROR, "UserService did not connect in 12 seconds.", exception = "BindTimeout")
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                failure("UserService diagnostic failed", error)
            }
        }
        return report.put("userService", state.json().put("uid", uid ?: JSONObject.NULL))
    }
}

@Suppress("DEPRECATION")
internal fun shizukuSnapshot(context: Context): JSONObject {
    val version = try { context.packageManager.getPackageInfo(SHIZUKU_PACKAGE, 0).versionName }
    catch (_: PackageManager.NameNotFoundException) { null }
    var granted = false
    var uid: Int? = null
    var api: Int? = null
    val status = when {
        version == null -> Finding(ProbeStatus.UNSUPPORTED, "Shizuku is not installed.")
        !Shizuku.pingBinder() -> notTested("Shizuku installed. Start its ADB server.")
        else -> measure("Shizuku server query failed") {
            granted = Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED
            if (granted) {
                uid = Shizuku.getUid()
                api = Shizuku.getVersion()
            }
            supported("Shizuku binder is live.")
        }
    }
    return status.json().put("installedVersion", version ?: JSONObject.NULL)
        .put("permission", granted).put("serverUid", uid ?: JSONObject.NULL).put("serverApi", api ?: JSONObject.NULL)
}
