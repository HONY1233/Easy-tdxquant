package com.hony.easytdx

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import java.security.KeyStore
import java.security.cert.X509Certificate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

object AndroidDns {
    /** System DNS resolvers for hickory; Android does not expose /etc/resolv.conf. */
    @Suppress("DEPRECATION")
    fun servers(context: Context): List<String> {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return emptyList()
        fun fromNetwork(network: Network?): List<String> {
            if (network == null) return emptyList()
            val properties = runCatching { manager.getLinkProperties(network) }.getOrNull() ?: return emptyList()
            return properties.dnsServers.mapNotNull { address ->
                address.hostAddress?.substringBefore('%')?.trim()?.takeIf { it.isNotEmpty() }
            }
        }
        val active = fromNetwork(manager.activeNetwork)
        if (active.isNotEmpty()) return active.distinct().take(8)
        val fallback = mutableListOf<String>()
        val networks = runCatching { manager.allNetworks }.getOrDefault(emptyArray())
        for (network in networks) {
            fallback.addAll(fromNetwork(network))
            if (fallback.size >= 8) break
        }
        return fallback.distinct().take(8)
    }
}

object AndroidRoots {
    private const val MAX_CERTIFICATES = 256

    internal fun hex(bytes: ByteArray): String {
        val digits = "0123456789abcdef"
        val out = StringBuilder(bytes.size * 2)
        for (byte in bytes) {
            val value = byte.toInt() and 0xff
            out.append(digits[value ushr 4])
            out.append(digits[value and 0x0f])
        }
        return out.toString()
    }

    /** System CA roots for Rust `TlsPolicy::CustomRoots`; user-installed CAs are excluded. */
    fun certificates(): List<String> {
        val store = runCatching { KeyStore.getInstance("AndroidCAStore") }.getOrNull() ?: return emptyList()
        runCatching { store.load(null, null) }.onFailure { return emptyList() }
        val aliases = runCatching { store.aliases() }.getOrNull() ?: return emptyList()
        val out = mutableListOf<String>()
        while (aliases.hasMoreElements() && out.size < MAX_CERTIFICATES) {
            val alias = aliases.nextElement() ?: continue
            if (!alias.startsWith("system:")) continue
            val certificate = runCatching { store.getCertificate(alias) as? X509Certificate }
                .getOrNull() ?: continue
            val encoded = runCatching { certificate.encoded }.getOrNull() ?: continue
            if (encoded.isNotEmpty()) out.add(hex(encoded))
        }
        return out
    }
}

object TdxEngine {
    private val lock = Any()
    private var handle: Long? = null

    @Volatile
    private var appContext: Context? = null

    fun initialize(context: Context) {
        appContext = context.applicationContext
    }

    private fun configJson(settings: AppSettings): String = buildJsonObject {
        put("endpoints", buildJsonArray {
            settings.endpoints.forEach { add(JsonPrimitive(it)) }
        })
        put("timeoutMs", settings.timeoutMs)
        put("poolSize", settings.poolSize)
        put("closeTimeoutMs", 1000L)
        put("cleanupTimeoutMs", 1000L)
        put("heartbeatIntervalMs", settings.heartbeatIntervalMs)
        put("connect", true)
        put("dnsServers", buildJsonArray {
            appContext?.let { context -> AndroidDns.servers(context).forEach { add(JsonPrimitive(it)) } }
        })
        put("caCertificates", buildJsonArray {
            AndroidRoots.certificates().forEach { add(JsonPrimitive(it)) }
        })
    }.toString()

    fun ensureOpen(settings: AppSettings) {
        synchronized(lock) {
            if (handle != null) return
            handle = RpcCodec.open(NativeBridge.nativeOpen(configJson(settings)))
        }
    }

    fun reconnect(settings: AppSettings) {
        synchronized(lock) {
            val old = handle
            handle = null
            if (old != null) {
                runCatching { RpcCodec.close(NativeBridge.nativeClose(old)) }
            }
            handle = RpcCodec.open(NativeBridge.nativeOpen(configJson(settings)))
        }
    }

    fun close() {
        synchronized(lock) {
            val old = handle
            handle = null
            if (old != null) {
                runCatching { RpcCodec.close(NativeBridge.nativeClose(old)) }
            }
        }
    }

    private fun callText(method: String, params: JsonObject = buildJsonObject {}): String {
        val current = synchronized(lock) { handle }
            ?: throw BridgeException("TransportError", "尚未连接主站，请先在设置中连接")
        return NativeBridge.nativeCall(current, method, params.toString())
    }

    fun <T> call(method: String, params: JsonObject, decode: (String) -> T): T =
        decode(callText(method, params))

    inline fun <reified T> call(method: String, params: JsonObject = buildJsonObject {}): T =
        call(method, params) { text -> RpcCodec.decode<T>(text) }

    suspend fun <T> io(block: () -> T): T = withContext(Dispatchers.IO) { block() }

    fun testConnection(settings: AppSettings): String {
        val temp = RpcCodec.open(NativeBridge.nativeOpen(configJson(settings)))
        try {
            return RpcCodec.decode<String>(NativeBridge.nativeCall(temp, "session.ping", "{}"))
        } finally {
            runCatching { RpcCodec.close(NativeBridge.nativeClose(temp)) }
        }
    }

    fun version(): String = runCatching { NativeBridge.nativeVersion() }.getOrDefault("unknown")
}
