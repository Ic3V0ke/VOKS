package dev.voks.agent

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import java.io.DataInputStream
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.Socket
import java.security.cert.X509Certificate
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Semaphore
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket

internal class LanNetwork(
    context: Context,
    private val worker: CoroutineScope,
    private val useBridge: suspend (Socket, BridgeRequest, String, String?) -> Unit,
) {
    data class Ui(val address: String?, val online: Boolean, val paired: Boolean, val pairing: LanPairing.Ui, val error: Boolean)
    private data class Wifi(val network: Network, val ip: Inet4Address)
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)!!
    private val nsd = context.getSystemService(NsdManager::class.java)!!
    private val events = Channel<Unit>(Channel.CONFLATED)
    private val clients = ConcurrentHashMap.newKeySet<Socket>()
    private val peers = TrustedComputers(context)
    private val clientPeers = ConcurrentHashMap<Socket, String>()
    private val paused = ConcurrentHashMap.newKeySet<String>()
    private val handshakeSlots = Semaphore(5)
    private val pairing = LanPairing()
    @Volatile private var identity: LanIdentity? = null
    @Volatile private var bound: SSLServerSocket? = null
    @Volatile private var advertised = false
    @Volatile private var failed = false
    private var callbackRegistered = false
    @Volatile private var listener: NsdManager.RegistrationListener? = null
    private var closed = false
    private var accepting: Job? = null
    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) { events.trySend(Unit) }
        override fun onLost(network: Network) { events.trySend(Unit) }
        override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) { events.trySend(Unit) }
    }

    suspend fun run(context: Context) {
        try {
            identity = LanIdentity(context, pairing)
            val filter = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build()
            connectivity.registerNetworkCallback(filter, callback)
            callbackRegistered = true
            events.trySend(Unit)
            var current: Wifi? = null
            var retry: Job? = null
            for (event in events) {
                val next = wifi()
                if (next == current && bound?.isClosed == false) continue
                retry?.cancel()
                closeEndpoint()
                current = next
                failed = false
                if (next != null) {
                    listen(next, checkNotNull(identity))
                    if (failed) retry = worker.launch { delay(3_000); events.trySend(Unit) }
                }
                AgentUpdates.post()
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            failed = true
            AgentLog.add("LAN_${error.javaClass.simpleName}")
            Log.w("VoksLan", error.javaClass.simpleName)
        } finally {
            close()
        }
    }

    @Suppress("DEPRECATION")
    private fun wifi(): Wifi? = connectivity.allNetworks.firstNotNullOfOrNull { network ->
        if (connectivity.getNetworkCapabilities(network)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) != true) return@firstNotNullOfOrNull null
        val ip = connectivity.getLinkProperties(network)?.linkAddresses?.map { it.address }
            ?.filterIsInstance<Inet4Address>()?.firstOrNull { it.isSiteLocalAddress || it.isLinkLocalAddress }
        ip?.let { Wifi(network, it) }
    }

    @Synchronized private fun listen(wifi: Wifi, id: LanIdentity) {
        if (closed) return
        val socket = id.ssl.serverSocketFactory.createServerSocket() as SSLServerSocket
        try {
            socket.enabledProtocols = arrayOf("TLSv1.3")
            socket.needClientAuth = true
            socket.reuseAddress = true
            socket.bind(InetSocketAddress(wifi.ip, 54725), 5)
            bound = socket
            advertise(wifi, socket.localPort, id)
            accepting = worker.launch {
                try {
                    while (!socket.isClosed) {
                        val client = socket.accept() as SSLSocket
                        if (!handshakeSlots.tryAcquire()) {
                            runCatching { client.close() }
                            continue
                        }
                        clients.add(client)
                        val job = worker.launch { handle(client, id) }
                        job.invokeOnCompletion {
                            runCatching { client.close() }
                            clients.remove(client)
                            clientPeers.remove(client)
                            handshakeSlots.release()
                        }
                    }
                } catch (_: java.io.IOException) { /* Network endpoint being replaced. */ }
            }
        } catch (error: Exception) {
            failed = true
            AgentLog.add("LAN_LISTENER_FAILED")
            runCatching { socket.close() }
            Log.w("VoksLan", error.javaClass.simpleName)
        }
    }

    @Suppress("DEPRECATION")
    private fun advertise(wifi: Wifi, port: Int, id: LanIdentity) {
        val info = NsdServiceInfo().apply {
            serviceName = "VOKS-${id.pin.take(8)}"
            serviceType = "_voks._tcp."
            setPort(port)
            setAttribute("id", id.pin.take(32))
            setAttribute("v", "3")
            if (Build.VERSION.SDK_INT >= 33) network = wifi.network
        }
        val registration = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) { if (listener === this) { advertised = true; AgentUpdates.post() } }
            override fun onRegistrationFailed(info: NsdServiceInfo, code: Int) { if (listener === this) advertised = false }
            override fun onServiceUnregistered(info: NsdServiceInfo) = Unit
            override fun onUnregistrationFailed(info: NsdServiceInfo, code: Int) = Unit
        }
        listener = registration
        runCatching { nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, registration) }
    }

    private suspend fun handle(socket: SSLSocket, id: LanIdentity) {
        try {
            socket.tcpNoDelay = true
            socket.sendBufferSize = 8192
            socket.receiveBufferSize = 8192
            socket.soTimeout = 2_500
            socket.startHandshake()
            val peer = certPin(socket.session.peerCertificates.single().let { (it as X509Certificate).encoded })
            clientPeers[socket] = peer
            val input = DataInputStream(socket.inputStream)
            val magic = ByteArray(8).also { input.readFully(it) }
            if (magic.contentEquals(pairMagic)) {
                pairing.serve(socket, input, id, peer)
                return
            }
            if (!magic.contentEquals(lanMagic) || !id.trusted(peer) || peer in paused) return
            val request = decodeBridgeRequest(ByteArray(6).also { input.readFully(it) })
            if (request.backend == BRIDGE_BACKEND_STATUS) return
            val session = if (request.backend != BRIDGE_BACKEND_CONTROL && request.bindCall) {
                ByteArray(36).also { input.readFully(it) }.toString(Charsets.US_ASCII)
            } else null
            if (request.backend != BRIDGE_BACKEND_CONTROL && session == null) return
            useBridge(socket, request, peer, session)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) { /* Untrusted or interrupted connections release their slot. */ }
    }

    fun state() = Ui(bound?.takeUnless { it.isClosed }?.let { "${it.inetAddress.hostAddress}:${it.localPort}" }, advertised,
        peers.list().isNotEmpty(), pairing.state(), failed)
    fun begin() { if (bound?.isClosed == false && peers.list().size < TrustedComputers.MAX_COMPUTERS) pairing.begin() }
    fun approve() = pairing.approve()
    fun cancelPairing() = pairing.end()
    fun revoke(pin: String?): Boolean {
        pairing.end()
        if (!peers.revoke(pin)) return false
        if (pin == null) paused.clear() else paused.remove(pin)
        disconnectPeer(pin)
        AgentUpdates.post()
        return true
    }

    fun pause(pin: String) { paused += pin; disconnectPeer(pin); AgentUpdates.post() }
    fun resume(pin: String?) { if (pin == null) paused.clear() else paused.remove(pin); AgentUpdates.post() }
    fun isPaused(pin: String) = pin in paused
    private fun disconnectPeer(pin: String?) {
        clientPeers.forEach { (socket, peer) -> if (pin == null || peer == pin) runCatching { socket.close() } }
    }

    @Synchronized private fun closeEndpoint() {
        advertised = false
        listener?.let { runCatching { nsd.unregisterService(it) } }
        listener = null
        runCatching { bound?.close() }
        bound = null
        accepting?.cancel()
        accepting = null
        clients.forEach { runCatching { it.close() } }
        pairing.end()
    }

    @Synchronized fun close() {
        closed = true
        events.close()
        if (callbackRegistered) runCatching { connectivity.unregisterNetworkCallback(callback) }
        callbackRegistered = false
        closeEndpoint()
    }
}
