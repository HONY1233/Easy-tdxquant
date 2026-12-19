package com.hony.easytdx

import android.graphics.Paint
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.max
import kotlin.math.min

@Composable
fun CandlestickChart(
    bars: List<BarDto>,
    modifier: Modifier = Modifier,
) {
    val gridColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.25f)
    val labelColor = MaterialTheme.colorScheme.onSurfaceVariant
    val density = LocalDensity.current
    val labelSize = with(density) { 10.sp.toPx() }
    val paint = remember { Paint().apply { isAntiAlias = true } }

    Canvas(modifier = modifier.fillMaxWidth().height(280.dp)) {
        val width = size.width
        val height = size.height
        if (width <= 0f || height <= 0f) return@Canvas
        drawGrid(width, height, gridColor)
        if (bars.isEmpty()) {
            drawEmptyHint(width, height, labelColor, paint, labelSize)
            return@Canvas
        }
        val visible = bars.filter { bar ->
            bar.open != null && bar.close != null && bar.high != null && bar.low != null
        }
        if (visible.isEmpty()) {
            drawEmptyHint(width, height, labelColor, paint, labelSize)
            return@Canvas
        }
        val chartHeight = height * 0.76f
        val volumeTop = height * 0.82f
        val maxPrice = visible.maxOf { it.high ?: 0.0 }
        val minPrice = visible.minOf { it.low ?: 0.0 }
        val priceSpan = max(maxPrice - minPrice, 0.01)
        val maxVolume = max(visible.maxOf { it.volume_lots ?: 0.0 }, 1.0)
        val step = width / visible.size
        val bodyWidth = max(step * 0.62f, 1.5f)

        fun yOf(price: Double): Float =
            (chartHeight * (1.0 - (price - minPrice) / priceSpan)).toFloat()

        visible.forEachIndexed { index, bar ->
            val open = bar.open ?: 0.0
            val close = bar.close ?: 0.0
            val high = bar.high ?: max(open, close)
            val low = bar.low ?: min(open, close)
            val up = close >= open
            val color = if (up) UpRed else DownGreen
            val centerX = step * index + step / 2f
            drawLine(color, Offset(centerX, yOf(high)), Offset(centerX, yOf(low)), strokeWidth = 1.2f)
            val top = min(yOf(open), yOf(close))
            val bottom = max(yOf(open), yOf(close))
            val bodyHeight = max(bottom - top, 1.2f)
            drawRect(
                color = color,
                topLeft = Offset(centerX - bodyWidth / 2f, top),
                size = Size(bodyWidth, bodyHeight),
            )
            val volume = bar.volume_lots ?: 0.0
            val volumeHeight = (volume / maxVolume * (height - volumeTop - 4f)).toFloat()
            drawRect(
                color = color.copy(alpha = 0.45f),
                topLeft = Offset(centerX - bodyWidth / 2f, height - 2f - volumeHeight),
                size = Size(bodyWidth, max(volumeHeight, 1f)),
            )
        }
        paint.color = labelColor.toArgb()
        paint.textSize = labelSize
        drawContext.canvas.nativeCanvas.drawText(
            formatPrice(maxPrice),
            6f,
            labelSize + 4f,
            paint,
        )
        drawContext.canvas.nativeCanvas.drawText(
            formatPrice(minPrice),
            6f,
            chartHeight - 4f,
            paint,
        )
    }
}

@Composable
fun LineChart(
    values: List<Double>,
    modifier: Modifier = Modifier,
    averageValues: List<Double?> = emptyList(),
    baseline: Double? = null,
) {
    val gridColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.25f)
    val labelColor = MaterialTheme.colorScheme.onSurfaceVariant
    val lineColor = MaterialTheme.colorScheme.primary
    val averageColor = MaterialTheme.colorScheme.secondary
    val density = LocalDensity.current
    val labelSize = with(density) { 10.sp.toPx() }
    val paint = remember { Paint().apply { isAntiAlias = true } }

    Canvas(modifier = modifier.fillMaxWidth().height(240.dp)) {
        val width = size.width
        val height = size.height
        if (width <= 0f || height <= 0f) return@Canvas
        drawGrid(width, height, gridColor)
        if (values.isEmpty()) {
            drawEmptyHint(width, height, labelColor, paint, labelSize)
            return@Canvas
        }
        val allValues = buildList {
            addAll(values)
            addAll(averageValues.filterNotNull())
            baseline?.let { add(it) }
        }
        val maxValue = allValues.maxOrNull() ?: 0.0
        val minValue = allValues.minOrNull() ?: 0.0
        val span = max(maxValue - minValue, 0.01)
        fun xOf(index: Int): Float =
            if (values.size <= 1) width / 2f else width * index / (values.size - 1).toFloat()
        fun yOf(value: Double): Float =
            (height * (1.0 - (value - minValue) / span)).toFloat()
        baseline?.let { base ->
            val y = yOf(base)
            drawLine(gridColor, Offset(0f, y), Offset(width, y), strokeWidth = 1f)
        }
        if (values.size == 1) {
            drawCircle(lineColor, radius = 4f, center = Offset(xOf(0), yOf(values[0])))
        } else {
            val path = Path()
            values.forEachIndexed { index, value ->
                val x = xOf(index)
                val y = yOf(value)
                if (index == 0) path.moveTo(x, y) else path.lineTo(x, y)
            }
            drawPath(path, lineColor, style = Stroke(width = 2f))
        }
        if (averageValues.isNotEmpty()) {
            val path = Path()
            var started = false
            averageValues.forEachIndexed { index, value ->
                if (value != null && index < values.size) {
                    val x = xOf(index)
                    val y = yOf(value)
                    if (!started) {
                        path.moveTo(x, y)
                        started = true
                    } else {
                        path.lineTo(x, y)
                    }
                }
            }
            if (started) {
                drawPath(path, averageColor, style = Stroke(width = 1.4f))
            }
        }
        paint.color = labelColor.toArgb()
        paint.textSize = labelSize
        drawContext.canvas.nativeCanvas.drawText(formatPrice(maxValue), 6f, labelSize + 4f, paint)
        drawContext.canvas.nativeCanvas.drawText(formatPrice(minValue), 6f, height - 4f, paint)
    }
}

private fun DrawScope.drawGrid(width: Float, height: Float, color: Color) {
    for (index in 1..3) {
        val y = height * index / 4f
        drawLine(color, Offset(0f, y), Offset(width, y), strokeWidth = 1f)
    }
}

private fun DrawScope.drawEmptyHint(
    width: Float,
    height: Float,
    color: Color,
    paint: Paint,
    textSize: Float,
) {
    paint.color = color.toArgb()
    paint.textSize = textSize
    drawContext.canvas.nativeCanvas.drawText(
        "暂无数据",
        width / 2f - textSize * 2f,
        height / 2f,
        paint,
    )
}
