package dev.voks.agent

import android.content.Context
import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
import java.io.DataInputStream
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.Principal
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocket
import javax.net.ssl.X509ExtendedKeyManager
import javax.net.ssl.X509TrustManager
import javax.security.auth.x500.X500Principal

internal val lanMagic = "VOKSLN03".toByteArray(Charsets.US_ASCII)
internal val pairMagic = "VOKSPR03".toByteArray(Charsets.US_ASCII)
internal const val LAN_TLS_KEY_ALIAS = "VOKS Lan TLS v2"
internal const val LEGACY_LAN_TLS_KEY_ALIAS = "VOKS Lan TLS v1"

internal fun certPin(der: ByteArray): String = MessageDigest.getInstance("SHA-256").digest(der).hex()
private fun ByteArray.hex() = joinToString("") { "%02X".format(it.toInt() and 255) }.lowercase()

internal fun pairingCode(server: String, desktop: String, clientNonce: ByteArray, serverNonce: ByteArray): String {
    val digest = MessageDigest.getInstance("SHA-256")
    digest.update("VOKS LAN pairing v1\n".toByteArray(Charsets.US_ASCII))
    digest.update(server.toByteArray(Charsets.US_ASCII))
    digest.update(desktop.toByteArray(Charsets.US_ASCII))
    digest.update(clientNonce)
    digest.update(serverNonce)
    return digest.digest().copyOf(16).hex().uppercase().chunked(4).joinToString(" ")
}

internal class LanIdentity(context: Context, private val pairing: LanPairing) {
    private val peers = TrustedComputers(context)
    private val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private val privateKey: PrivateKey
    val pin: String
    val ssl: SSLContext

    init {
        // Keep a compatible identity across updates. Keystore key policies cannot be changed in place.
        val alias = if (!keyStore.containsAlias(LAN_TLS_KEY_ALIAS) && acceptsTlsDigest(LEGACY_LAN_TLS_KEY_ALIAS)) {
            LEGACY_LAN_TLS_KEY_ALIAS
        } else LAN_TLS_KEY_ALIAS
        if (!keyStore.containsAlias(alias)) {
            KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").apply {
                initialize(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN or KeyProperties.PURPOSE_VERIFY)
                    .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                    // The TLS stack hashes the handshake and asks Keystore to sign the digest.
                    .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA384, KeyProperties.DIGEST_SHA512)
                    .setCertificateSubject(X500Principal("CN=VOKS Agent"))
                    .build())
                generateKeyPair()
            }
        }
        val chain = keyStore.getCertificateChain(alias).map { it as X509Certificate }.toTypedArray()
        privateKey = keyStore.getKey(alias, null) as PrivateKey
        pin = certPin(chain.first().encoded)
        val serverKeys = object : X509ExtendedKeyManager() {
            private fun aliasFor(keyType: String?) = alias.takeIf { keyType?.startsWith("EC") == true }
            override fun getClientAliases(keyType: String?, issuers: Array<out Principal>?) = null
            override fun chooseClientAlias(keyType: Array<out String>?, issuers: Array<out Principal>?, socket: java.net.Socket?) = null
            override fun getServerAliases(keyType: String?, issuers: Array<out Principal>?) = aliasFor(keyType)?.let { arrayOf(it) }
            override fun chooseServerAlias(keyType: String?, issuers: Array<out Principal>?, socket: java.net.Socket?) = aliasFor(keyType)
            override fun getPrivateKey(requested: String?) = privateKey.takeIf { requested == alias }
            override fun getCertificateChain(requested: String?) = chain.takeIf { requested == alias }
        }
        val trust = object : X509TrustManager {
            override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
            override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                throw CertificateException("Server trust is unused")
            }
            override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                val cert = chain?.singleOrNull() ?: throw CertificateException("Client certificate required")
                cert.checkValidity()
                if (cert.publicKey.algorithm != "EC") throw CertificateException("EC certificate required")
                if (!trusted(certPin(cert.encoded)) && !pairing.acceptTlsAttempt()) {
                    throw CertificateException("Unknown peer")
                }
            }
        }
        ssl = SSLContext.getInstance("TLSv1.3").apply { init(arrayOf(serverKeys), arrayOf(trust), null) }
    }

    private fun acceptsTlsDigest(alias: String): Boolean = runCatching {
        val key = keyStore.getKey(alias, null) as? PrivateKey ?: return false
        val info = KeyFactory.getInstance("EC", "AndroidKeyStore").getKeySpec(key, KeyInfo::class.java)
        KeyProperties.DIGEST_NONE in info.digests
    }.getOrDefault(false)

    fun trusted(fingerprint: String): Boolean = peers.has(fingerprint)
    fun trust(fingerprint: String): Boolean = peers.trust(fingerprint)
}

internal class LanPairing {
    data class Ui(val armed: Boolean, val code: String?, val expiresAt: Long)
    private data class Offer(val code: String, val approval: CompletableDeferred<Boolean>)
    private val random = SecureRandom()
    private var deadline = 0L
    private var remaining = 0
    private var offer: Offer? = null

    @Synchronized fun begin() {
        end()
        deadline = SystemClock.elapsedRealtime() + 120_000L
        remaining = 4
        AgentUpdates.post()
    }

    @Synchronized fun end() {
        deadline = 0L
        remaining = 0
        offer?.approval?.complete(false)
        offer = null
        AgentUpdates.post()
    }

    @Synchronized fun state(): Ui {
        val armed = SystemClock.elapsedRealtime() < deadline
        return Ui(armed, offer?.code.takeIf { armed }, deadline.takeIf { armed } ?: 0L)
    }

    @Synchronized fun approve() { if (SystemClock.elapsedRealtime() < deadline) offer?.approval?.complete(true) }

    @Synchronized fun acceptTlsAttempt(): Boolean {
        if (SystemClock.elapsedRealtime() >= deadline || remaining == 0 || offer != null) return false
        remaining--
        return true
    }

    @Synchronized private fun createOffer(code: String): Offer? {
        if (SystemClock.elapsedRealtime() >= deadline || offer != null) return null
        return Offer(code, CompletableDeferred()).also { offer = it; AgentUpdates.post() }
    }

    suspend fun serve(socket: SSLSocket, incoming: DataInputStream, identity: LanIdentity, peerPin: String) {
        socket.soTimeout = 2_500
        val clientNonce = ByteArray(16).also { incoming.readFully(it) }
        val serverNonce = ByteArray(16).also(random::nextBytes)
        val pending = createOffer(pairingCode(identity.pin, peerPin, clientNonce, serverNonce)) ?: return
        try {
            val output = socket.outputStream
            output.write(serverNonce)
            output.flush()
            socket.soTimeout = 90_000
            if (incoming.readUnsignedByte() != 1) return
            val approved = withTimeoutOrNull(remainingTime()) { pending.approval.await() } == true
            val accepted = approved && complete(pending, identity, peerPin)
            output.write(if (accepted) 1 else 0)
            output.flush()
        } finally {
            synchronized(this) { if (offer === pending) offer = null }
            AgentUpdates.post()
        }
    }

    @Synchronized private fun remainingTime() = (deadline - SystemClock.elapsedRealtime()).coerceAtLeast(1L)

    @Synchronized private fun complete(pending: Offer, identity: LanIdentity, peerPin: String): Boolean {
        if (offer !== pending || SystemClock.elapsedRealtime() >= deadline) return false
        val accepted = identity.trust(peerPin)
        if (accepted) end()
        return accepted
    }
}
