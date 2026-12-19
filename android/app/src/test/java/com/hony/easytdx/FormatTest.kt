package com.hony.easytdx

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FormatTest {
    @Test
    fun normalizesBareAndPrefixedCodes() {
        assertEquals("sh600000", normalizeInputCode("600000"))
        assertEquals("sh600000", normalizeInputCode("SH600000"))
        assertEquals("sz000001", normalizeInputCode("000001"))
        assertEquals("sz300750", normalizeInputCode("300750"))
        assertEquals("bj920688", normalizeInputCode("920688"))
        assertEquals("bj430047", normalizeInputCode("430047"))
        assertEquals("bj830799", normalizeInputCode("830799"))
        assertTrue(isValidCodeInput("sh600000"))
        assertTrue(isValidCodeInput("600000"))
        assertFalse(isValidCodeInput("60000"))
        assertFalse(isValidCodeInput("hk00700"))
    }

    @Test
    fun formatsDatesAndNumbers() {
        assertTrue(isValidDateInput("2026-12-19"))
        assertFalse(isValidDateInput("2026-12"))
        assertEquals("2026-12-19", formatDateInput("20261219"))
        assertEquals("--", formatPrice(0.0))
        assertEquals("12.35", formatPrice(12.345))
        assertEquals("+1.20", formatSigned(1.2))
        assertEquals("-2.34%", formatPercent(-2.34))
        assertEquals("1.23亿", formatAmount(123_000_000.0))
        assertEquals("2.50万", formatAmount(25_000.0))
    }
}
