package com.hony.easytdx

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val UpRed = Color(0xFFD92D20)
val DownGreen = Color(0xFF079455)
val NeutralGray = Color(0xFF667085)

private val LightColors = lightColorScheme(
    primary = Color(0xFFB42318),
    onPrimary = Color.White,
    secondary = Color(0xFF475467),
    background = Color(0xFFF8F9FB),
    surface = Color.White,
    surfaceVariant = Color(0xFFEEF2F6),
    onSurface = Color(0xFF101828),
    onSurfaceVariant = Color(0xFF475467),
    outline = Color(0xFFD0D5DD),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFFFF7A6B),
    onPrimary = Color(0xFF3A0A06),
    secondary = Color(0xFF98A2B3),
    background = Color(0xFF0C111D),
    surface = Color(0xFF161B26),
    surfaceVariant = Color(0xFF1F2937),
    onSurface = Color(0xFFF2F4F7),
    onSurfaceVariant = Color(0xFF98A2B3),
    outline = Color(0xFF344054),
)

@Composable
fun EtdxTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    MaterialTheme(
        colorScheme = if (darkTheme) DarkColors else LightColors,
        typography = Typography(),
        content = content,
    )
}

fun changeColor(change: Double): Color = when {
    change > 0.0 -> UpRed
    change < 0.0 -> DownGreen
    else -> NeutralGray
}
