package dev.voks.agent

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioManager
import android.os.Build
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.PowerManager
import android.util.AtomicFile
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import rikka.shizuku.Shizuku
import java.io.DataInputStream
import java.io.File
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SSLSocket

class BridgeService : Service() {
    private val worker = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val server = AtomicReference<ServerSocket?>()
    private val clients = ConcurrentHashMap.newKeySet<Socket>()
    private val slots = Semaphore(5)
    private val control = AtomicReference<ControlClient?>()
    private val audio = AtomicReference<AudioClient?>()
    private val random = SecureRandom()
    private val endpointsLock = Any()
    private lateinit var connection: ShizukuConnection
    private lateinit var calls: CallControl
    private lateinit var endpointFile: AtomicFile
    private lateinit var notices: NotificationManager
    private lateinit var lan: LanNetwork
    private lateinit var trustedComputers: TrustedComputers
    private var recovery: Job? = null
    private var lastNotice: String? = null
    private val onShizukuAvailable = Shizuku.OnBinderReceivedListener { checkRecoveredHelper() }
    private val onShizukuPermission = Shizuku.OnRequestPermissionResultListener { _, _ -> checkRecoveredHelper() }
    private val onShizukuDeath = Shizuku.OnBinderDeadListener {
        recovery?.cancel()
        disconnect(audio.get()?.socket)
        AgentLog.add("SHIZUKU_STOPPED")
        AgentUpdates.post()
    }

    private data class AudioClient(val socket: Socket, val callId: String?) {
        val finish = CompletableDeferred<AudioEndReason>()
    }
    private data class ControlClient(val socket: Socket, val peer: String?, val session: String?)

    override fun onCreate() {
        super.onCreate()
        current = this
        TelecomCalls.init(this)
        connection = ShizukuConnection(applicationContext)
        calls = CallControl(applicationContext, ::shizukuReady)
        trustedComputers = TrustedComputers(applicationContext)
        lan = LanNetwork(applicationContext, worker, ::serveRequest)
        endpointFile = bridgeEndpointFile(this)
        notices = getSystemService(NotificationManager::class.java)!!
        notices.createNotificationChannel(NotificationChannel(CHANNEL_ID, "Подключение VOKS", NotificationManager.IMPORTANCE_LOW))
        Shizuku.addBinderDeadListener(onShizukuDeath)
        Shizuku.addBinderReceivedListenerSticky(onShizukuAvailable)
        Shizuku.addRequestPermissionResultListener(onShizukuPermission)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            setEnabled(this, false)
            stopSelf()
            return START_NOT_STICKY
        }
        if (!enabled(this)) { stopSelf(); return START_NOT_STICKY }
        if (armed) return START_STICKY
        showForeground("Ожидание VOKS Desktop")
        armed = true
        status = "Запускается подключение к ПК…"
        startupFailed = false
        worker.launch { listen() }
        worker.launch { lan.run(applicationContext) }
        worker.launch(Dispatchers.Main.immediate) { AgentUpdates.changes.collect { if (armed) refreshNotice() } }
        checkRecoveredHelper()
        return START_STICKY
    }

    override fun onDestroy() {
        Shizuku.removeBinderDeadListener(onShizukuDeath)
        Shizuku.removeBinderReceivedListener(onShizukuAvailable)
        Shizuku.removeRequestPermissionResultListener(onShizukuPermission)
        if (current == this) {
            current = null
            armed = false
            inSession = false
            status = "Подключение к ПК отключено."
            TelecomCalls.controlLost()
            synchronized(endpointsLock) { endpointFile.delete() }
        }
        clients.forEach(::disconnect)
        lan.close()
        runCatching { server.getAndSet(null)?.close() }
        worker.cancel()
        stopForeground(STOP_FOREGROUND_REMOVE)
        AgentUpdates.post()
        super.onDestroy()
    }

    private suspend fun listen() {
        val token = ByteArray(32).also(random::nextBytes)
        try {
            val prefs = getSharedPreferences("bridge", Context.MODE_PRIVATE)
            val agentId = prefs.getString("agentId", null) ?: UUID.randomUUID().toString().also {
                check(prefs.edit().putString("agentId", it).commit()) { "AGENT_ID_WRITE_FAILED" }
            }
            ServerSocket().use { listener ->
                listener.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0), 5)
                server.set(listener)
                synchronized(endpointsLock) {
                    if (current != this || !armed) return
                    val content = JSONObject().put("version", 1).put("port", listener.localPort).put("agentId", agentId)
                        .put("token", token.joinToString("") { "%02x".format(it.toInt() and 0xFF) })
                    val file = endpointFile.startWrite()
                    try {
                        file.write(content.toString().toByteArray(Charsets.UTF_8))
                        endpointFile.finishWrite(file)
                    } catch (error: Exception) {
                        endpointFile.failWrite(file)
                        throw error
                    }
                }
                status = "Готово к подключению VOKS Desktop."
                while (current == this && armed) {
                    val socket = listener.accept()
                    if (!slots.tryAcquire()) {
                        disconnect(socket)
                        continue
                    }
                    clients.add(socket)
                    val job = worker.launch { handleClient(socket, token) }
                    job.invokeOnCompletion {
                        disconnect(socket)
                        clients.remove(socket)
                        slots.release()
                    }
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            if (current == this && armed) status = error.bridgeCode("BRIDGE_LISTENER_FAILED")
        } finally {
            token.fill(0)
            synchronized(endpointsLock) { if (current == this) endpointFile.delete() }
        }
    }

    private fun checkRecoveredHelper() {
        AgentUpdates.post()
        if (!armed || !shizukuReady() || inSession || recovery?.isActive == true) return
        recovery = worker.launch {
            try {
                // Verify the renewed binder without opening audio or keeping a helper idle.
                val service = withTimeoutOrNull(1_500) { connection.probe(allowActiveCall = false, serviceOnly = true) }
                if (service?.uid == SHELL_UID) AgentLog.add("SHIZUKU_HELPER_READY")
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                AgentLog.add("SHIZUKU_HELPER_RETRY_ON_CALL")
            }
        }
    }

    private suspend fun handleClient(socket: Socket, token: ByteArray) {
        try {
            socket.tcpNoDelay = true
            socket.sendBufferSize = 8192
            socket.receiveBufferSize = 8192
            socket.soTimeout = 2200
            val request = authenticateBridge(socket, token, random)
            serveRequest(socket, request, null, null)
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            // Invalid or disconnected clients cannot disarm the foreground service.
        }
    }

    private suspend fun serveRequest(socket: Socket, request: BridgeRequest, peer: String?, session: String?) {
        if (current != this || !armed) return
        when (request.backend) {
                BRIDGE_BACKEND_STATUS -> BridgeWriter(socket.getOutputStream()).text(BRIDGE_STATUS, phoneStatus())
                BRIDGE_BACKEND_CONTROL -> {
                    val link = ControlClient(socket, peer, peer?.let { UUID.randomUUID().toString() })
                    if (!control.compareAndSet(null, link)) {
                        BridgeWriter(socket.getOutputStream()).text(BRIDGE_ERROR, "CONTROL_ALREADY_CONNECTED")
                        return
                    }
                    try {
                        peer?.let(trustedComputers::connected)
                        AgentUpdates.post()
                        if (link.session != null) BridgeWriter(socket.getOutputStream()).text(BRIDGE_LINK_READY, link.session)
                        calls.serve(socket) { label -> if (peer != null) trustedComputers.name(peer, label) }
                    } finally {
                        withContext(NonCancellable + Dispatchers.Main.immediate) {
                            if (control.get() == link && current == this@BridgeService) {
                                TelecomCalls.liveCalls().firstOrNull { it.state == PhoneCallState.ACTIVE && it.audioTarget == AudioTarget.PC }?.let {
                                    returnedCall = it.id
                                    AgentLog.add("CONTROL_LOST_FALLBACK")
                                }
                                TelecomCalls.controlLost()
                                control.compareAndSet(link, null)
                                AgentUpdates.post()
                            }
                        }
                    }
                }
                else -> handleAudio(socket, request, peer, session)
        }
    }

    private suspend fun handleAudio(socket: Socket, request: BridgeRequest, peer: String?, session: String?) {
        val writer = BridgeWriter(socket.getOutputStream())
        val id = if (request.bindCall) {
            val reader = BridgeReader(DataInputStream(socket.getInputStream()))
            val header = reader.header()
            if (header.kind != BRIDGE_CALL_BIND || header.length != 36) {
                writer.text(BRIDGE_ERROR, "INVALID_CALL_ID")
                return
            }
            reader.text(header)
        } else null
        val client = AudioClient(socket, id)
        if (!audio.compareAndSet(null, client)) {
            writer.text(BRIDGE_ERROR, "AUDIO_BRIDGE_BUSY")
            return
        }
        try {
            if (id != null && !withContext(Dispatchers.Main.immediate) {
                    val link = control.get()
                    if (link == null || link.peer != peer || link.session != session || !TelecomCalls.allowsPcAudio(id)) false
                    else { TelecomCalls.audioBound(id); true }
                }) {
                writer.text(BRIDGE_ERROR, "CALL_NOT_ACTIVE_FOR_PC")
                return
            }
            serveCall(client, request)
        } finally {
            withContext(NonCancellable + Dispatchers.Main.immediate) {
                if (id != null && current == this@BridgeService) TelecomCalls.audioBound(null)
                audio.compareAndSet(client, null)
            }
        }
    }

    private fun phoneStatus(): String {
        val state = shizukuSnapshot(this)
        val mode = getSystemService(AudioManager::class.java)?.mode
        return JSONObject().put("armed", true).put("shizuku", state.optString("status"))
            .put("shizukuPermission", state.optBoolean("permission"))
            .put("callMode", mode ?: JSONObject.NULL)
            .put("callState", if (mode == AudioManager.MODE_IN_CALL) "MODE_IN_CALL" else "WAITING_FOR_CALL")
            .toString()
    }

    private suspend fun serveCall(client: AudioClient, request: BridgeRequest) = coroutineScope {
        val socket = client.socket
        val power = getSystemService(PowerManager::class.java)!!
        val wake = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "VOKS:AudioBridge")
        wake.setReferenceCounted(false)
        wake.acquire(90_000L)
        val renewal = launch {
            while (true) {
                delay(45_000L)
                wake.acquire(90_000L)
            }
        }
        inSession = true
        returnedCall = null
        status = "Аудиомост активен."
        AgentUpdates.post()
        try {
            socket.soTimeout = 4500
            connection.withService(onLost = { disconnect(socket) }) { helper ->
                check(helper.processUid() == SHELL_UID) { "WRONG_HELPER_UID" }
                relay(client, request, helper)
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            val code = error.bridgeCode("USER_SERVICE_FAILED")
            AgentLog.add(code.substringBefore('/'))
            runCatching { BridgeWriter(socket.getOutputStream()).text(BRIDGE_ERROR, code) }
        } finally {
            withContext(NonCancellable) { renewal.cancelAndJoin() }
            if (wake.isHeld) wake.release()
            if (current == this@BridgeService) {
                inSession = false
                if (armed) {
                    status = "Готово к подключению VOKS Desktop."
                }
                AgentUpdates.post()
            }
        }
    }

    private suspend fun relay(client: AudioClient, request: BridgeRequest, helper: IPrivilegedAudioService) = coroutineScope {
        val socket = client.socket
        val id = client.callId
        val input = ParcelFileDescriptor.createPipe()
        try {
            val output = ParcelFileDescriptor.createPipe()
            try {
                helper.startBridge(request.backend, request.rate, request.isolate, input[0], output[1])
                input[0].close()
                output[1].close()
                val phoneInput = ParcelFileDescriptor.AutoCloseOutputStream(input[1])
                val phoneOutput = ParcelFileDescriptor.AutoCloseInputStream(output[0])
                val tx = async { runCatching { phoneInput.use { socket.getInputStream().copyTo(it, 4096) } } }
                val rx = async {
                    runCatching {
                        phoneOutput.use {
                            val outputStream = socket.getOutputStream()
                            if (id != null) {
                                val reader = BridgeReader(DataInputStream(it))
                                val header = reader.header()
                                val body = ByteArray(header.length).also { bytes -> reader.body(bytes, bytes.size) }
                                BridgeWriter(outputStream).send(header.kind, header.number, header.micros, body)
                                if (header.kind == BRIDGE_READY) withContext(Dispatchers.Main.immediate) {
                                    if (current == this@BridgeService && audio.get() === client && !client.finish.isCompleted && !socket.isClosed) {
                                        TelecomCalls.audioBound(id, ready = true)
                                        AgentPreferences(this@BridgeService).rememberRoute(request.backend, request.rate)
                                        AgentUpdates.post()
                                    }
                                }
                            }
                            it.copyTo(outputStream, 4096)
                            outputStream.flush()
                        }
                    }
                }
                try {
                    select<Unit> {
                        client.finish.onAwait { reason ->
                            helper.finishBridge(reason.name)
                            withTimeoutOrNull(1500) { rx.await() }
                        }
                        tx.onAwait { result ->
                            if (result.isSuccess) withTimeoutOrNull(1500) { rx.await() }
                        }
                        rx.onAwait { }
                    }
                } finally {
                    disconnect(socket)
                    runCatching { phoneInput.close() }
                    runCatching { phoneOutput.close() }
                    runCatching { helper.stopBridge() }
                }
            } finally { output.forEach { runCatching { it.close() } } }
        } finally { input.forEach { runCatching { it.close() } } }
    }

    private fun showForeground(message: String) {
        val notice = notification(message)
        if (Build.VERSION.SDK_INT >= 34) startForeground(NOTICE_ID, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        else startForeground(NOTICE_ID, notice)
        lastNotice = message
    }

    private fun refreshNotice() {
        val message = when {
            TelecomCalls.liveCalls().any { it.state == PhoneCallState.ACTIVE || it.state == PhoneCallState.HOLDING } -> "Активный телефонный разговор"
            !Shizuku.pingBinder() -> "Требуется запуск Shizuku"
            !shizukuReady() -> "Требуется доступ к Shizuku"
            control.get() != null -> "Компьютер подключён"
            lan.state().error -> "Подключение восстанавливается"
            else -> "Ожидание компьютера"
        }
        if (message != lastNotice) runCatching { showForeground(message) }
    }

    private fun notification(message: String): Notification {
        val content = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE)
        val stop = Intent(this, BridgeService::class.java).setAction(ACTION_STOP)
        val stopAction = PendingIntent.getService(this, 1, stop, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL_ID).setContentTitle("VOKS")
            .setContentText(message).setOngoing(true).setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setSmallIcon(android.R.drawable.stat_sys_phone_call).setContentIntent(content)
            .addAction(Notification.Action.Builder(null, "Отключить ПК", stopAction).build())
            .build()
    }

    private fun disconnect(socket: Socket?) {
        if (socket !is SSLSocket) {
            runCatching { socket?.shutdownInput() }
            runCatching { socket?.shutdownOutput() }
        }
        runCatching { socket?.close() }
    }

    companion object {
        private const val ACTION_STOP = "dev.voks.agent.STOP_BRIDGE"
        private const val NOTICE_ID = 72
        private const val CHANNEL_ID = "voks_audio_bridge"
        @Volatile var armed = false
            private set
        @Volatile var inSession = false
            private set
        @Volatile var status = "Подключение к ПК отключено."
            private set
        @Volatile private var current: BridgeService? = null
        @Volatile var startupFailed = false
            private set
        @Volatile private var returnedCall: String? = null

        internal fun returnedToPhone() = returnedCall?.let { id -> TelecomCalls.liveCalls().any { it.id == id && it.state == PhoneCallState.ACTIVE } } == true

        fun enabled(context: Context) = context.getSharedPreferences("bridge", Context.MODE_PRIVATE).getBoolean("enabled", false)

        fun setEnabled(context: Context, enabled: Boolean) {
            context.getSharedPreferences("bridge", Context.MODE_PRIVATE).edit().putBoolean("enabled", enabled).apply()
            AgentUpdates.post()
        }

        fun resumeIfEnabled(context: Context) {
            if (!enabled(context) || !AgentPreferences(context).autoConnect || armed) return
            start(context)
        }

        fun start(context: Context): Boolean {
            if (armed) return true
            try {
                context.startForegroundService(Intent(context, BridgeService::class.java))
                startupFailed = false
                return true
            } catch (error: RuntimeException) {
                startupFailed = true
                AgentLog.add("BRIDGE_${error.javaClass.simpleName}")
                Log.w("VoksBridgeStartup", error.javaClass.simpleName)
                AgentUpdates.post()
                return false
            }
        }

        internal fun finishBoundAudio(callId: String, reason: AudioEndReason) {
            current?.audio?.get()?.takeIf { it.callId == callId }?.finish?.complete(reason)
        }

        internal fun lanState() = current?.lan?.state()
        internal fun beginLanPairing() { current?.lan?.begin() }
        internal fun approveLanPairing() { current?.lan?.approve() }
        internal fun cancelLanPairing() { current?.lan?.cancelPairing() }
        internal fun revokeLanPeer(context: Context, pin: String?) = current?.lan?.revoke(pin)
            ?: TrustedComputers(context).revoke(pin).also { AgentUpdates.post() }
        internal fun connected() = current?.control?.get()?.socket?.isClosed == false
        internal fun connectedPeer() = current?.control?.get()?.takeUnless { it.socket.isClosed }?.peer
        internal fun pausePeer(pin: String) { current?.lan?.pause(pin) }
        internal fun resumePeer(pin: String? = null) { current?.lan?.resume(pin) }
        internal fun peerPaused(pin: String) = current?.lan?.isPaused(pin) == true
    }
}

class BridgeStartupReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_BOOT_COMPLETED || intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
            BridgeService.resumeIfEnabled(context)
        }
    }
}

internal fun shizukuReady() = runCatching {
    Shizuku.pingBinder() && Shizuku.getUid() == SHELL_UID &&
        Shizuku.checkSelfPermission() == android.content.pm.PackageManager.PERMISSION_GRANTED
}.getOrDefault(false)

internal fun bridgeEndpointFile(context: Context) = AtomicFile(File(context.noBackupFilesDir, "voks-bridge.json"))
