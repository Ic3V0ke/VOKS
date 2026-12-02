package dev.voks.agent

import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioManager
import android.os.Binder
import android.os.ParcelFileDescriptor
import android.os.Process
import org.json.JSONObject
import kotlin.system.exitProcess

internal const val SHELL_UID = 2000

/** Entry point instantiated by Shizuku's app_process helper. */
class PrivilegedProbe(private val appContext: Context) : IPrivilegedAudioService.Stub() {
    private val ownerUid = appContext.applicationInfo.uid
    private var bridge: CallBridgeSession? = null

    override fun processUid(): Int {
        requireOwner()
        return Process.myUid()
    }

    @Synchronized
    override fun runDiagnostics(allowActiveCall: Boolean): String {
        requireOwner()
        if (Process.myUid() != SHELL_UID) throw SecurityException("Expected ADB shell UID 2000.")
        check(bridge?.alive != true) { "BRIDGE_ALREADY_RUNNING" }

        val caller = Binder.clearCallingIdentity()
        try {
            val shellContext = shellContext()
            val audio = checkNotNull(shellContext.getSystemService(AudioManager::class.java))
            val permissions = checkPermissions(shellContext)
            val callState = AndroidCallState(shellContext, audio)
            val call = callState.snapshot()
            val redirectMode = audioConstant("MODE_CALL_REDIRECT").value as? Int
            val request = AudioProbeRequest(shellContext, audio, permissions) {
                callState.snapshot().gate(allowActiveCall, redirectMode)
            }
            val direct = probeBackend(DirectTelephonyRouting(), request)
            val redirection = probeBackend(CallRedirection(), request)
            return JSONObject().put("shellPermissions", permissionJson(permissions))
                .put("callState", call.json()).put("direct", direct).put("redirection", redirection)
                .toString()
        } finally {
            Binder.restoreCallingIdentity(caller)
        }
    }

    @Synchronized
    override fun startBridge(
        route: Int, rateHz: Int, isolate: Boolean, inbound: ParcelFileDescriptor, outbound: ParcelFileDescriptor,
    ) {
        var owned = false
        try {
            requireOwner()
            check(Process.myUid() == SHELL_UID) { "WRONG_HELPER_UID" }
            require(rateHz in candidateRates && route in BRIDGE_BACKEND_DIRECT..BRIDGE_BACKEND_REDIRECTION)
            check(bridge?.alive != true) { "BRIDGE_ALREADY_RUNNING" }
            val caller = Binder.clearCallingIdentity()
            try {
                val context = ShellAudioContext(shellContext())
                val audio = context.audioManager()
                val state = AndroidCallState(context, audio)
                val bridgeRequest = BridgeRequest(route, rateHz, isolate)
                val request = AudioProbeRequest(context, audio, checkPermissions(context)) { state.snapshot().gate(true, null) }
                val session = CallBridgeSession(bridgeRequest, request, state, inbound, outbound)
                bridge = session
                session.start()
                owned = true
            } finally { Binder.restoreCallingIdentity(caller) }
        } finally {
            if (!owned) {
                runCatching { inbound.close() }
                runCatching { outbound.close() }
            }
        }
    }

    @Synchronized
    override fun stopBridge() {
        requireOwner()
        bridge?.close()
    }

    @Synchronized
    override fun finishBridge(reason: String) {
        requireOwner()
        bridge?.finish(AudioEndReason.valueOf(reason))
    }

    @Synchronized
    override fun destroy() {
        if (Binder.getCallingUid() != Process.myUid()) requireOwner()
        bridge?.close()
        exitProcess(0)
    }

    private fun shellContext() = appContext.createPackageContext("com.android.shell", 0).also {
        if (it.applicationInfo.uid != SHELL_UID) throw SecurityException("Shell package UID mismatch.")
    }

    private fun requireOwner() {
        if (Binder.getCallingUid() != ownerUid) throw SecurityException("VOKS Agent caller required.")
    }

    private fun probeBackend(backend: CallAudioBackend, request: AudioProbeRequest) =
        try { backend.probe(request) } catch (error: Exception) {
            backendReport(failure("Backend probe failed", error))
        } catch (error: LinkageError) {
            backendReport(failure("Backend probe failed", error))
        }
}

internal fun checkPermissions(context: Context): Map<String, Finding> = probePermissions.associateWith { name ->
    measure("Check permission $name") {
        val granted = context.checkPermission("android.permission.$name", Process.myPid(), Process.myUid()) ==
            PackageManager.PERMISSION_GRANTED
        if (granted) supported("Permission granted to this process UID.", true)
        else Finding(ProbeStatus.PERMISSION_DENIED, "Permission denied to this process UID.", false)
    }
}

internal fun permissionJson(permissions: Map<String, Finding>) = JSONObject().apply {
    permissions.forEach { (name, check) -> put(name, check.json()) }
}
