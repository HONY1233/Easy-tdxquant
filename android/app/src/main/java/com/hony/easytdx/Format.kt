package com.hony.easytdx

import java.util.Locale
import kotlin.math.abs

fun formatPrice(value: Double?, decimals: Int = 2): String {
    if (value == null || value == 0.0 || value.isNaN()) return "--"
    return String.format(Locale.US, "%.${decimals}f", value)
}

fun formatSigned(value: Double, decimals: Int = 2): String {
    val sign = if (value > 0.0) "+" else ""
    return sign + String.format(Locale.US, "%.${decimals}f", value)
}

fun formatPercent(value: Double): String {
    val sign = if (value > 0.0) "+" else ""
    return sign + String.format(Locale.US, "%.2f%%", value)
}

fun formatVolume(value: Double): String {
    val magnitude = abs(value)
    return when {
        magnitude >= 100_000_000.0 -> String.format(Locale.US, "%.2f亿", value / 100_000_000.0)
        magnitude >= 10_000.0 -> String.format(Locale.US, "%.2f万", value / 10_000.0)
        magnitude % 1.0 == 0.0 -> String.format(Locale.US, "%.0f", value)
        else -> String.format(Locale.US, "%.2f", value)
    }
}

fun formatAmount(value: Double): String {
    val magnitude = abs(value)
    return when {
        magnitude >= 100_000_000.0 -> String.format(Locale.US, "%.2f亿", value / 100_000_000.0)
        magnitude >= 10_000.0 -> String.format(Locale.US, "%.2f万", value / 10_000.0)
        else -> String.format(Locale.US, "%.0f", value)
    }
}

fun formatIntVolume(value: Long): String = formatVolume(value.toDouble())

fun normalizeInputCode(input: String): String {
    val text = input.trim().lowercase()
    if (text.length == 8 && (text.startsWith("sh") || text.startsWith("sz") || text.startsWith("bj")) && text.substring(2).all { it.isDigit() }) {
        return text
    }
    if (text.length == 6 && text.all { it.isDigit() }) {
        return when {
            text.startsWith("92") || text.startsWith("4") || text.startsWith("8") -> "bj$text"
            text.startsWith("5") || text.startsWith("6") || text.startsWith("9") -> "sh$text"
            text.startsWith("0") || text.startsWith("1") || text.startsWith("2") || text.startsWith("3") -> "sz$text"
            else -> text
        }
    }
    return input.trim()
}

fun isValidCodeInput(input: String): Boolean {
    val code = normalizeInputCode(input)
    return code.length == 8 &&
        (code.startsWith("sh") || code.startsWith("sz") || code.startsWith("bj")) &&
        code.substring(2).all { it.isDigit() }
}

fun isValidDateInput(input: String): Boolean {
    val text = input.trim().replace("-", "")
    return text.length == 8 && text.all { it.isDigit() }
}

fun formatDateInput(input: String): String {
    val text = input.trim().replace("-", "")
    return if (text.length == 8) "${text.substring(0, 4)}-${text.substring(4, 6)}-${text.substring(6, 8)}" else input.trim()
}
