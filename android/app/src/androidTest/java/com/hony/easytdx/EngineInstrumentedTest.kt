package com.hony.easytdx

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class EngineInstrumentedTest {
    @Test
    fun f10QueriesUseSystemDnsThroughEngine() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assertTrue("no DNS from Android", AndroidDns.servers(context).isNotEmpty())
        TdxEngine.initialize(context)
        val settings = AppSettings(timeoutMs = 15_000L, poolSize = 1)
        try {
            val profile: F10ResponseDto = TdxEngine.io {
                TdxEngine.reconnect(settings)
                TdxEngine.call("f10.company_profile", buildJsonObject { put("code", "sh600000") })
            }
            assertTrue(profile.entry.isNotBlank() || profile.result_sets.isNotEmpty() || profile.raw != null)
            assertNotNull(profile)

            val companyNews: F10ResponseDto = TdxEngine.io {
                TdxEngine.call("f10.company_news", buildJsonObject { put("code", "sh600000") })
            }
            assertTrue(companyNews.entry.isNotBlank() || companyNews.result_sets.isNotEmpty() || companyNews.raw != null)

            val marketNews: F10ResponseDto = TdxEngine.io {
                TdxEngine.call("f10.market_news", buildJsonObject {})
            }
            assertTrue(marketNews.entry.isNotBlank() || marketNews.result_sets.isNotEmpty() || marketNews.raw != null)
        } finally {
            TdxEngine.io { TdxEngine.close() }
        }
    }
}
