package dev.voks.agent

import android.content.ComponentName
import android.content.Context
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.IBinder
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import rikka.shizuku.Shizuku

internal interface PrivilegedAudioService {
    suspend fun probe(allowActiveCall: Boolean, serviceOnly: Boolean): ServiceResult
}

internal data class ServiceResult(val uid: Int, val report: JSONObject?)

internal class ShizukuConnection(context: Context) : PrivilegedAudioService {
    private val args = Shizuku.UserServiceArgs(ComponentName(context, PrivilegedProbe::class.java))
        .processNameSuffix("voks_probe")
        .tag("voks-probe")
        .version(3)
        .daemon(false)

    override suspend fun probe(allowActiveCall: Boolean, serviceOnly: Boolean): ServiceResult =
        withService(onLost = {}) { proxy ->
            val uid = proxy.processUid()
            val report = if (uid == SHELL_UID && !serviceOnly) JSONObject(proxy.runDiagnostics(allowActiveCall)) else null
            ServiceResult(uid, report)
        }

    suspend fun <T> withService(onLost: () -> Unit, work: suspend (IPrivilegedAudioService) -> T): T = lease.withLock {
        check(Shizuku.pingBinder()) { "Shizuku has no live binder." }
        if (Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) {
            throw SecurityException("Shizuku permission required.")
        }
        check(Shizuku.getUid() == SHELL_UID) { "Start Shizuku with ADB shell UID 2000." }
        val bound = CompletableDeferred<IPrivilegedAudioService>()
        val death = IBinder.DeathRecipient { onLost() }
        val connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                bound.complete(IPrivilegedAudioService.Stub.asInterface(binder))
            }

            override fun onServiceDisconnected(name: ComponentName) {
                bound.completeExceptionally(IllegalStateException("Shizuku UserService disconnected."))
                onLost()
            }
        }
        var binder: IBinder? = null
        try {
            withContext(Dispatchers.Main.immediate) { Shizuku.bindUserService(args, connection) }
            val proxy = withTimeout(12_000) { bound.await() }
            binder = proxy.asBinder()
            binder.linkToDeath(death, 0)
            withContext(Dispatchers.IO) { work(proxy) }
        } finally {
            runCatching { binder?.unlinkToDeath(death, 0) }
            withContext(NonCancellable + Dispatchers.Main.immediate) {
                runCatching { Shizuku.unbindUserService(args, connection, true) }
            }
        }
    }

    companion object { private val lease = Mutex() }
}
