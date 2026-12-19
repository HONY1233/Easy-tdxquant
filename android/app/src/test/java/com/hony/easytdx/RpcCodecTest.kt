package com.hony.easytdx

import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RpcCodecTest {
    @Test
    fun parsesOpenAndCallEnvelopes() {
        assertEquals(7L, RpcCodec.open("""{"ok":true,"result":{"handle":7}}"""))
        val result = RpcCodec.call("""{"ok":true,"result":{"count":3}}""")
        assertEquals(3, result.jsonObject["count"]?.let { (it as JsonPrimitive).content }?.toInt())
        RpcCodec.close("""{"ok":true,"result":null}""")
    }

    @Test
    fun surfacesNativeErrorEnvelopes() {
        val error = runCatching {
            RpcCodec.call("""{"ok":false,"error":{"type":"RpcError","message":"boom"}}""")
        }.exceptionOrNull()
        assertTrue(error is BridgeException)
        assertEquals("RpcError", (error as BridgeException).type)
        assertEquals("boom", error.message)
    }

    @Test
    fun rejectsMalformedNativeResponses() {
        val error = runCatching { RpcCodec.call("not-json") }.exceptionOrNull()
        assertTrue(error is BridgeException)
        assertEquals("BridgeError", (error as BridgeException).type)
        val missingHandle = runCatching { RpcCodec.open("""{"ok":true,"result":{}}""") }.exceptionOrNull()
        assertTrue(missingHandle is BridgeException)
    }
}
