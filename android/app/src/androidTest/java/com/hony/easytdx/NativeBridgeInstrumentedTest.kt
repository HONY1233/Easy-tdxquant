package com.hony.easytdx

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NativeBridgeInstrumentedTest {
    private val json = RpcCodec.json

    private fun callJson(handle: Long, method: String, params: String = "{}"): JsonElement =
        RpcCodec.call(NativeBridge.nativeCall(handle, method, params))

    private fun callError(handle: Long, method: String, params: String = "{}"): BridgeException {
        val failure = runCatching { callJson(handle, method, params) }.exceptionOrNull()
        assertTrue("expected BridgeException, got $failure", failure is BridgeException)
        return failure as BridgeException
    }

    @Test
    fun reportsRustBridgeVersion() {
        assertEquals("3.3.8", NativeBridge.nativeVersion())
    }

    @Test
    fun queriesLiveTdxDataThroughJni() {
        val handle = RpcCodec.open(
            NativeBridge.nativeOpen("""{"timeoutMs":10000,"poolSize":2,"connect":true}"""),
        )
        try {
            val ping = callJson(handle, "session.ping")
            assertTrue(ping is JsonPrimitive)

            val count = callJson(handle, "codes.count", """{"market":"sh"}""")
            assertTrue("unexpected sh count $count", count is JsonPrimitive && count.int > 0)

            val snapshots = callJson(
                handle,
                "quotes.get_snapshots",
                """{"codes":["sh600000","sz000001"],"on_missing":"skip"}""",
            ).jsonArray
            assertFalse("empty quotes", snapshots.isEmpty())
            val snapshot = snapshots.first().jsonObject
            assertTrue(snapshot["code"]?.let { (it as JsonPrimitive).content }?.isNotBlank() == true)
            assertTrue((snapshot["last_price"] as JsonPrimitive).content.toDouble() > 0.0)
            val typedSnapshots: List<SnapshotDto> = json.decodeFromJsonElement(JsonArray(snapshots))
            assertTrue(typedSnapshots.first().fullCode.isNotBlank())

            val bars = callJson(
                handle,
                "bars.get",
                """{"code":"sh600000","period":"day","adjust":"qfq","count":20}""",
            ).jsonObject
            assertTrue("empty bars", bars["bars"]!!.jsonArray.isNotEmpty())
            val typedBars: BarsResponseDto = json.decodeFromJsonElement(bars)
            assertTrue(typedBars.bars.isNotEmpty())

            val barsRaw = callJson(
                handle,
                "bars.get",
                """{"code":"000001","period":"5m","adjust":"none","count":10}""",
            )
            assertTrue((barsRaw as JsonObject)["bars"] is JsonArray)

            val minutes = callJson(handle, "minutes.today", """{"code":"sh600000"}""").jsonObject
            assertTrue(minutes.containsKey("points"))
            val typedMinutes: MinuteSeriesDto = json.decodeFromJsonElement(minutes)
            assertTrue(typedMinutes.fullCode.isNotBlank())

            val trades = callJson(
                handle,
                "trades.today",
                """{"code":"sh600000","start":0,"count":10}""",
            ).jsonObject
            assertTrue(trades["ticks"] is JsonArray)
            val typedTrades: TradePageDto = json.decodeFromJsonElement(trades)
            assertTrue(typedTrades.fullCode.isNotBlank())

            val auction = callJson(handle, "auctions.series", """{"code":"sh600000"}""").jsonObject
            assertTrue(auction["points"] is JsonArray)
            val typedAuction: AuctionSeriesDto = json.decodeFromJsonElement(auction)
            assertTrue(typedAuction.code.isNotBlank())

            val sections = callJson(handle, "company_info.category", """{"code":"sh600000"}""").jsonObject
            assertTrue("empty company sections", sections["sections"]!!.jsonArray.isNotEmpty())
            val typedSections: CompanyCategoryDto = json.decodeFromJsonElement(sections)
            val firstSection = typedSections.sections.first()
            val contentParams = buildJsonObject {
                put("code", "sh600000")
                put("section", firstSection.name)
                put("length", 1024)
            }.toString()
            val content = callJson(handle, "company_info.content", contentParams).jsonObject
            val typedContent: CompanyContentDto = json.decodeFromJsonElement(content)
            assertTrue(typedContent.code.isNotBlank())
        } finally {
            RpcCodec.close(NativeBridge.nativeClose(handle))
        }
    }

    @Test
    fun handlesErrorsAndCloseLifecycle() {
        val blocked = RpcCodec.open(
            NativeBridge.nativeOpen("""{"connect":false,"poolSize":1}"""),
        )
        try {
            assertEquals("GatewayMethodError", callError(blocked, "resources.read", """{"path":"/etc/passwd"}""").type)
            assertEquals("GatewayMethodError", callError(blocked, "quotes.subscribe", """{"codes":["000001"]}""").type)
            assertEquals("GatewayRequestError", callError(blocked, "clear_cache", "{").type)
            assertEquals("GatewayMethodError", callError(blocked, "not.a_method").type)
            RpcCodec.close(NativeBridge.nativeClose(blocked))
            assertEquals("TransportError", callError(blocked, "clear_cache").type)
        } finally {
            runCatching { RpcCodec.close(NativeBridge.nativeClose(blocked)) }
        }

        val unreachable = runCatching {
            RpcCodec.open(
                NativeBridge.nativeOpen(
                    """{"endpoints":["127.0.0.1:1"],"timeoutMs":300,"connect":true}""",
                ),
            )
        }.exceptionOrNull()
        assertTrue("expected connection failure, got $unreachable", unreachable is BridgeException)

        val invalidConfig = runCatching { RpcCodec.open(NativeBridge.nativeOpen("not-json")) }.exceptionOrNull()
        assertTrue("expected config error, got $invalidConfig", invalidConfig is BridgeException)
        assertEquals("BridgeError", (invalidConfig as BridgeException).type)
    }

    @Test
    fun queriesF10OverHttpWithAndroidDns() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val dns = AndroidDns.servers(context)
        assertTrue("no DNS servers from Android ConnectivityManager", dns.isNotEmpty())
        val config = buildJsonObject {
            put("timeoutMs", 15000)
            put("poolSize", 1)
            put("connect", true)
            put("dnsServers", buildJsonArray { dns.forEach { add(JsonPrimitive(it)) } })
            put("caCertificates", buildJsonArray {
                AndroidRoots.certificates().forEach { add(JsonPrimitive(it)) }
            })
        }.toString()
        val handle = RpcCodec.open(NativeBridge.nativeOpen(config))
        try {
            val profile = runCatching {
                callJson(handle, "f10.company_profile", """{"code":"sh600000"}""")
            }
            assertTrue("F10 company_profile failed: ${profile.exceptionOrNull()}", profile.isSuccess)
            val root = profile.getOrThrow().jsonObject
            assertTrue(root.containsKey("result_sets") || root.containsKey("raw"))
            val typed: F10ResponseDto = json.decodeFromJsonElement(root)
            assertTrue(typed.entry.isNotBlank() || typed.result_sets.isNotEmpty() || typed.raw != null)
        } finally {
            runCatching { RpcCodec.close(NativeBridge.nativeClose(handle)) }
        }
    }
}
