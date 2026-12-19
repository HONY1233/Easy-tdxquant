package com.hony.easytdx

import android.graphics.Rect
import android.os.Bundle
import android.view.accessibility.AccessibilityNodeInfo
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MainActivityInstrumentedTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()

    private fun shell(command: String) {
        instrumentation.uiAutomation.executeShellCommand(command).close()
    }

    private fun roots(): List<AccessibilityNodeInfo> {
        val automation = instrumentation.uiAutomation
        val list = mutableListOf<AccessibilityNodeInfo>()
        automation.rootInActiveWindow?.let { list.add(it) }
        automation.windows.mapNotNull { it.root }.forEach { root ->
            if (list.none { it == root }) list.add(root)
        }
        return list
    }

    private fun collectTexts(node: AccessibilityNodeInfo?, out: MutableList<String>, depth: Int = 0) {
        if (node == null || depth > 30) return
        node.text?.let { out.add(it.toString()) }
        node.contentDescription?.let { out.add(it.toString()) }
        for (index in 0 until node.childCount) {
            collectTexts(node.getChild(index), out, depth + 1)
        }
    }

    private fun dumpNodes(): String {
        val lines = mutableListOf<String>()
        fun walk(node: AccessibilityNodeInfo?, depth: Int = 0) {
            if (node == null || depth > 12) return
            lines.add(
                "  ".repeat(depth) + "class=${node.className} text=${node.text} desc=${node.contentDescription} " +
                    "editable=${node.isEditable} clickable=${node.isClickable} focusable=${node.isFocusable}"
            )
            for (index in 0 until node.childCount) walk(node.getChild(index), depth + 1)
        }
        roots().forEach { walk(it) }
        return lines.take(120).joinToString("\n")
    }

    private fun visibleTexts(): List<String> {
        val out = mutableListOf<String>()
        roots().forEach { collectTexts(it, out) }
        return out
    }

    private fun waitForText(expected: String, timeoutMs: Long = 20_000): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (visibleTexts().any { it.contains(expected) }) return true
            Thread.sleep(300)
        }
        return false
    }

    private fun findNode(predicate: (AccessibilityNodeInfo) -> Boolean): AccessibilityNodeInfo? {
        fun walk(node: AccessibilityNodeInfo?, depth: Int = 0): AccessibilityNodeInfo? {
            if (node == null || depth > 30) return null
            if (predicate(node)) return node
            for (index in 0 until node.childCount) {
                walk(node.getChild(index), depth + 1)?.let { return it }
            }
            return null
        }
        roots().forEach { root -> walk(root)?.let { return it } }
        return null
    }

    private fun clickText(text: String): Boolean {
        val node = findNode { node ->
            node.text?.toString() == text || node.contentDescription?.toString() == text
        } ?: return false
        var current: AccessibilityNodeInfo? = node
        while (current != null) {
            if (current.isClickable) return current.performAction(AccessibilityNodeInfo.ACTION_CLICK)
            current = current.parent
        }
        return node.performAction(AccessibilityNodeInfo.ACTION_CLICK)
    }

    private fun swipeLeftOn(text: String): Boolean {
        val node = findNode { it.text?.toString() == text } ?: return false
        val bounds = Rect()
        node.getBoundsInScreen(bounds)
        if (bounds.width() <= 0) return false
        shell("input swipe 980 ${bounds.centerY()} 80 ${bounds.centerY()} 300")
        Thread.sleep(500)
        return true
    }

    private fun clickContains(text: String): Boolean {
        val node = findNode { node ->
            node.text?.toString()?.contains(text) == true ||
                node.contentDescription?.toString()?.contains(text) == true
        } ?: return false
        var current: AccessibilityNodeInfo? = node
        while (current != null) {
            if (current.isClickable) return current.performAction(AccessibilityNodeInfo.ACTION_CLICK)
            current = current.parent
        }
        return false
    }

    private fun setInputText(hintOrLabel: String, value: String): Boolean {
        val node = findNode { it.isEditable } ?: findNode { node ->
            val text = node.text?.toString().orEmpty()
            val description = node.contentDescription?.toString().orEmpty()
            text.contains(hintOrLabel) || description.contains(hintOrLabel) ||
                node.className?.toString()?.contains("EditText") == true
        } ?: return false
        node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
        val args = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, value)
        }
        return node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
    }

    @Test
    fun mainScreensAndLiveLookupWork() {
        shell("input keyevent KEYCODE_WAKEUP")
        shell("wm dismiss-keyguard")
        shell("settings put system screen_off_timeout 2147483647")
        Thread.sleep(1500)
        ActivityScenario.launch(MainActivity::class.java).use {
            assertTrue("home title not visible: ${visibleTexts()}", waitForText("自选行情"))
            assertTrue("search nav missing", waitForText("搜索"))
            assertTrue("settings nav missing", waitForText("设置"))

            assertTrue("search click failed", clickText("搜索"))
            assertTrue("search screen missing: ${visibleTexts()}", waitForText("按代码查询"))

            assertTrue("search input missing\n${dumpNodes()}", setInputText("代码 / 名称筛选", "sh600000"))
            assertTrue("lookup button missing", clickText("按代码查询"))
            assertTrue("live quote missing: ${visibleTexts()}", waitForText("详情", 25_000))
            assertTrue("detail click failed", clickText("详情"))
            assertTrue("quote tab missing: ${visibleTexts()}", waitForText("五档盘口", 25_000))
            assertTrue("kline tab click failed", clickText("日K"))
            assertTrue("kline tab missing: ${visibleTexts()}", waitForText("最新K线", 25_000))
            assertTrue("minute tab click failed", clickText("分时"))
            assertTrue("minute tab missing: ${visibleTexts()}", waitForText("昨收", 25_000))
            assertTrue("info tab click failed\n${dumpNodes()}", clickText("资料"))
            assertTrue("info tab missing: ${visibleTexts()}", waitForText("加载公司资料目录", 10_000) || waitForText("查看", 10_000))
            assertTrue("f10 profile chip missing", clickText("F10概况"))
            assertTrue("f10 profile missing: ${visibleTexts()}", waitForText("张表", 25_000) || waitForText("暂无数据", 5_000))
            assertTrue("detail back failed", clickText("返回"))
            assertTrue("search screen after back missing", waitForText("按代码查询", 5_000))
            assertTrue("search input missing after back", setInputText("代码 / 名称筛选", "sh600000"))
            assertTrue("requery after back failed", clickText("按代码查询"))
            assertTrue("live quote after back missing: ${visibleTexts()}", waitForText("详情", 25_000))
            assertTrue("add watch missing", clickText("加自选"))
            assertTrue("watch added message missing", waitForText("已添加到自选", 5_000))

            assertTrue("home tab missing", clickText("自选"))
            assertTrue("home screen missing", waitForText("自选行情", 5_000))
            assertTrue("watchlist entry missing: ${visibleTexts()}", waitForText("sh600000"))

            assertTrue("settings tab missing", clickText("设置"))
            assertTrue("settings screen missing", waitForText("连接设置"))
            assertTrue("test button missing", clickText("测试连接"))
            assertTrue("connection status missing: ${visibleTexts()}", waitForText("连接成功", 25_000))
            assertNotNull(instrumentation)
        }
    }
}
