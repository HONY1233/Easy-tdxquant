package com.hony.easytdx

import org.junit.Assert.assertEquals
import org.junit.Test

class AndroidRootsTest {
    @Test
    fun encodesDerAsLowercaseHex() {
        assertEquals("300102ff", AndroidRoots.hex(byteArrayOf(0x30, 0x01, 0x02, 0xff.toByte())))
        assertEquals("", AndroidRoots.hex(byteArrayOf()))
    }
}
