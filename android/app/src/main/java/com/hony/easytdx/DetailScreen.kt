package com.hony.easytdx

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.TabRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

private val DETAIL_TABS = listOf("行情", "日K", "分时", "逐笔", "竞价", "资料")

@Composable
fun DetailScreen(
    settings: AppSettings,
    code: String,
    name: String,
    onBack: () -> Unit,
) {
    var selectedTab by remember(code) { mutableStateOf(0) }
    val fullCode = remember(code) { normalizeInputCode(code) }

    Column(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        Surface(tonalElevation = 2.dp) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = onBack) { Text("返回") }
                Column(modifier = Modifier.weight(1f)) {
                    Text(name.ifBlank { fullCode }, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
                    Text(fullCode, fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        TabRow(selectedTabIndex = selectedTab) {
            DETAIL_TABS.forEachIndexed { index, title ->
                Tab(
                    selected = selectedTab == index,
                    onClick = { selectedTab = index },
                    text = { Text(title) },
                )
            }
        }
        when (selectedTab) {
            0 -> QuoteTab(settings, fullCode)
            1 -> KlineTab(settings, fullCode)
            2 -> MinuteTab(settings, fullCode)
            3 -> TradesTab(settings, fullCode)
            4 -> AuctionTab(settings, fullCode)
            else -> InfoTab(settings, fullCode)
        }
    }
}

private fun errorText(caught: Throwable): String = caught.message ?: caught.javaClass.simpleName

@Composable
private fun LoadingRow() {
    Row(
        modifier = Modifier.fillMaxWidth().padding(16.dp),
        horizontalArrangement = Arrangement.Center,
    ) {
        CircularProgressIndicator(strokeWidth = 2.dp)
    }
}

@Composable
private fun ErrorCard(message: String) {
    Surface(
        color = MaterialTheme.colorScheme.errorContainer,
        shape = MaterialTheme.shapes.small,
        modifier = Modifier.fillMaxWidth().padding(12.dp),
    ) {
        Text(message, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.padding(10.dp))
    }
}

@Composable
private fun QuoteTab(settings: AppSettings, code: String) {
    var snapshot by remember { mutableStateOf<SnapshotDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var refreshTick by remember { mutableStateOf(0) }
    val scope = rememberCoroutineScope()

    suspend fun load(showSpinner: Boolean) {
        if (showSpinner) loading = true
        try {
            val rows: List<SnapshotDto> = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("codes", buildJsonArray { add(JsonPrimitive(code)) })
                    put("on_missing", "skip")
                }
                TdxEngine.call("quotes.get_snapshots", params)
            }
            snapshot = rows.firstOrNull()
            error = if (snapshot == null) "未获取到该证券的行情" else null
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            if (showSpinner) loading = false
        }
    }

    LaunchedEffect(code, settings.endpoints, settings.timeoutMs, settings.poolSize, settings.heartbeatIntervalMs, refreshTick) {
        while (isActive) {
            load(snapshot == null)
            delay(5000)
        }
    }

    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("实时行情", fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
            TextButton(onClick = { scope.launch { load(true) } }) { Text("刷新") }
        }
        if (loading) LoadingRow()
        error?.let { ErrorCard(it) }
        val row = snapshot
        if (row != null) {
            Surface(shape = MaterialTheme.shapes.medium, tonalElevation = 1.dp, modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(verticalAlignment = Alignment.Bottom) {
                        Text(
                            formatPrice(row.last_price),
                            fontSize = 30.sp,
                            fontWeight = FontWeight.Bold,
                            color = changeColor(row.change),
                        )
                        Spacer(Modifier.width(10.dp))
                        Text(
                            "${formatSigned(row.change)}  ${formatPercent(row.changePct)}",
                            color = changeColor(row.change),
                            fontSize = 15.sp,
                            modifier = Modifier.padding(bottom = 5.dp),
                        )
                    }
                    InfoRow("今开", formatPrice(row.open_price), "最高", formatPrice(row.high_price))
                    InfoRow("昨收", formatPrice(row.pre_close_price), "最低", formatPrice(row.low_price))
                    InfoRow("成交量(手)", formatIntVolume(row.total_hand), "成交额", formatAmount(row.amount))
                    InfoRow("内盘", formatIntVolume(row.inside_dish), "外盘", formatIntVolume(row.outer_disc))
                }
            }
            Surface(shape = MaterialTheme.shapes.medium, tonalElevation = 1.dp, modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("五档盘口", fontWeight = FontWeight.Medium)
                    row.sell_levels.asReversed().forEachIndexed { index, level ->
                        val label = "卖${row.sell_levels.size - index}"
                        OrderBookRow(label, formatPrice(level.price), formatIntVolume(level.volume))
                    }
                    Spacer(Modifier.height(4.dp))
                    row.buy_levels.forEachIndexed { index, level ->
                        OrderBookRow("买${index + 1}", formatPrice(level.price), formatIntVolume(level.volume))
                    }
                }
            }
        }
    }
}

@Composable
private fun InfoRow(label1: String, value1: String, label2: String, value2: String) {
    Row(modifier = Modifier.fillMaxWidth()) {
        Text("$label1  ", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
        Text(value1, fontSize = 13.sp, modifier = Modifier.weight(1f))
        Text("$label2  ", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
        Text(value2, fontSize = 13.sp)
    }
}

@Composable
private fun OrderBookRow(label: String, price: String, volume: String) {
    Row(modifier = Modifier.fillMaxWidth().padding(vertical = 2.dp)) {
        Text(label, fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.width(44.dp))
        Text(price, fontSize = 13.sp, modifier = Modifier.weight(1f))
        Text(volume, fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

private val PERIOD_OPTIONS = listOf(
    "day" to "日K",
    "week" to "周K",
    "month" to "月K",
    "1m" to "1分",
    "5m" to "5分",
    "15m" to "15分",
    "30m" to "30分",
    "60m" to "60分",
)
private val ADJUST_OPTIONS = listOf("none" to "不复权", "qfq" to "前复权", "hfq" to "后复权")

@Composable
private fun KlineTab(settings: AppSettings, code: String) {
    var period by remember { mutableStateOf("day") }
    var adjust by remember { mutableStateOf("qfq") }
    var response by remember { mutableStateOf<BarsResponseDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var refreshTick by remember { mutableStateOf(0) }
    val scope = rememberCoroutineScope()

    suspend fun load() {
        loading = true
        error = null
        try {
            val result: BarsResponseDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("code", code)
                    put("period", period)
                    put("adjust", adjust)
                    put("count", 160)
                }
                TdxEngine.call("bars.get", params)
            }
            response = result
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    LaunchedEffect(code, period, adjust, settings.endpoints, settings.timeoutMs, settings.poolSize, settings.heartbeatIntervalMs, refreshTick) {
        load()
    }

    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.horizontalScroll(rememberScrollState())) {
            PERIOD_OPTIONS.forEach { (value, label) ->
                FilterChip(selected = period == value, onClick = { period = value }, label = { Text(label) })
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ADJUST_OPTIONS.forEach { (value, label) ->
                FilterChip(selected = adjust == value, onClick = { adjust = value }, label = { Text(label) })
            }
            TextButton(onClick = { scope.launch { load() } }) { Text("刷新") }
        }
        if (loading) LoadingRow()
        error?.let { ErrorCard(it) }
        val data = response
        if (data != null) {
            CandlestickChart(bars = data.bars)
            val last = data.bars.lastOrNull()
            if (last != null) {
                Surface(shape = MaterialTheme.shapes.small, tonalElevation = 1.dp, modifier = Modifier.fillMaxWidth()) {
                    Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text("最新K线", fontWeight = FontWeight.Medium)
                        Text("时间：${last.time ?: "--"}", fontSize = 13.sp)
                        Text(
                            "开 ${formatPrice(last.open)}  高 ${formatPrice(last.high)}  低 ${formatPrice(last.low)}  收 ${formatPrice(last.close)}",
                            fontSize = 13.sp,
                        )
                        Text(
                            "成交量 ${formatVolume(last.volume_lots ?: 0.0)}  成交额 ${formatAmount(last.amount ?: 0.0)}",
                            fontSize = 13.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Text(
                            "周期 ${data.period_name} · 复权 ${data.adjust_mode} · ${data.bars.size} 根",
                            fontSize = 12.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun MinuteTab(settings: AppSettings, code: String) {
    var mode by remember { mutableStateOf("today") }
    var dateInput by remember { mutableStateOf("") }
    var series by remember { mutableStateOf<MinuteSeriesDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var refreshTick by remember { mutableStateOf(0) }
    val scope = rememberCoroutineScope()

    suspend fun load() {
        loading = true
        error = null
        try {
            val result: MinuteSeriesDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("code", code)
                    when (mode) {
                        "history" -> {
                            if (!isValidDateInput(dateInput)) throw BridgeException("ValueError", "历史分时需要日期 YYYY-MM-DD")
                            put("trading_date", formatDateInput(dateInput))
                        }
                        "recent" -> if (dateInput.isNotBlank()) {
                            if (!isValidDateInput(dateInput)) throw BridgeException("ValueError", "日期格式应为 YYYY-MM-DD")
                            put("trading_date", formatDateInput(dateInput))
                        }
                    }
                }
                val method = when (mode) {
                    "history" -> "minutes.history"
                    "recent" -> "minutes.recent"
                    else -> "minutes.today"
                }
                TdxEngine.call(method, params)
            }
            series = result
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    LaunchedEffect(code, mode, dateInput, settings.endpoints, settings.timeoutMs, settings.poolSize, settings.heartbeatIntervalMs, refreshTick) {
        if (mode == "today") load()
    }

    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf("today" to "今日", "history" to "历史", "recent" to "近期").forEach { (value, label) ->
                FilterChip(selected = mode == value, onClick = { mode = value }, label = { Text(label) })
            }
            TextButton(onClick = { scope.launch { load() } }) { Text("查询") }
        }
        if (mode != "today") {
            OutlinedTextField(
                value = dateInput,
                onValueChange = { dateInput = it },
                label = { Text(if (mode == "history") "交易日 YYYY-MM-DD" else "交易日（可留空）") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (loading) LoadingRow()
        error?.let { ErrorCard(it) }
        val data = series
        if (data != null) {
            LineChart(
                values = data.points.map { it.price },
                averageValues = data.points.map { it.avg_price },
                baseline = data.prev_close,
            )
            Text(
                "交易日 ${data.trading_date ?: "--"} · 昨收 ${formatPrice(data.prev_close)} · ${data.points.size} 点",
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            val lastPoint = data.points.lastOrNull()
            if (lastPoint != null) {
                Text(
                    "最新 ${lastPoint.time_label}  价 ${formatPrice(lastPoint.price)}  均 ${formatPrice(lastPoint.avg_price)}  量 ${formatVolume(lastPoint.volume)}",
                    fontSize = 13.sp,
                )
            }
        }
    }
}

@Composable
private fun TradesTab(settings: AppSettings, code: String) {
    var mode by remember { mutableStateOf("today") }
    var dateInput by remember { mutableStateOf("") }
    var pageStart by remember { mutableStateOf(0) }
    var page by remember { mutableStateOf<TradePageDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val pageSize = 200

    suspend fun load(start: Int) {
        loading = true
        error = null
        try {
            val result: TradePageDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("code", code)
                    put("start", start)
                    put("count", pageSize)
                    if (mode == "history") {
                        if (!isValidDateInput(dateInput)) throw BridgeException("ValueError", "历史逐笔需要日期 YYYY-MM-DD")
                        put("trading_date", formatDateInput(dateInput))
                    }
                }
                val method = if (mode == "history") "trades.history" else "trades.today"
                TdxEngine.call(method, params)
            }
            page = result
            pageStart = start
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    Column(modifier = Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            listOf("today" to "今日", "history" to "历史").forEach { (value, label) ->
                FilterChip(selected = mode == value, onClick = {
                    mode = value
                    pageStart = 0
                }, label = { Text(label) })
            }
            Button(onClick = { scope.launch { load(0) } }) { Text("查询") }
        }
        if (mode == "history") {
            OutlinedTextField(
                value = dateInput,
                onValueChange = { dateInput = it },
                label = { Text("交易日 YYYY-MM-DD") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (loading) LoadingRow()
        error?.let { ErrorCard(it) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                "第 ${pageStart + 1} - ${pageStart + (page?.ticks?.size ?: 0)} 笔",
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(1f),
            )
            TextButton(
                enabled = pageStart > 0 && !loading,
                onClick = { scope.launch { load((pageStart - pageSize).coerceAtLeast(0)) } },
            ) { Text("上一页") }
            TextButton(
                enabled = (page?.ticks?.size ?: 0) >= pageSize && !loading,
                onClick = { scope.launch { load(pageStart + pageSize) } },
            ) { Text("下一页") }
        }
        val ticks = page?.ticks ?: emptyList()
        LazyColumn(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(4.dp),
            contentPadding = PaddingValues(bottom = 12.dp),
        ) {
            items(ticks) { tick ->
                val color = when (tick.side) {
                    "buy" -> UpRed
                    "sell" -> DownGreen
                    else -> MaterialTheme.colorScheme.onSurface
                }
                Surface(shape = MaterialTheme.shapes.small, tonalElevation = 1.dp) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(tick.time_label.ifBlank { "--" }, fontSize = 12.sp, modifier = Modifier.width(56.dp))
                        Text(formatPrice(tick.price), fontSize = 13.sp, color = color, modifier = Modifier.weight(1f))
                        Text(formatVolume(tick.volume), fontSize = 12.sp, modifier = Modifier.width(70.dp))
                        Text(
                            when (tick.side) {
                                "buy" -> "买"
                                "sell" -> "卖"
                                else -> "中"
                            },
                            fontSize = 12.sp,
                            color = color,
                            modifier = Modifier.width(24.dp),
                        )
                        Text(
                            if (tick.event_kind == "opening_match") "竞价" else "",
                            fontSize = 11.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun AuctionTab(settings: AppSettings, code: String) {
    var dateInput by remember { mutableStateOf("") }
    var series by remember { mutableStateOf<AuctionSeriesDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    suspend fun load() {
        loading = true
        error = null
        try {
            val result: AuctionSeriesDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("code", code)
                    if (dateInput.isNotBlank()) {
                        if (!isValidDateInput(dateInput)) throw BridgeException("ValueError", "日期格式应为 YYYY-MM-DD")
                        put("date", formatDateInput(dateInput))
                    }
                }
                TdxEngine.call("auctions.series", params)
            }
            series = result
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = dateInput,
                onValueChange = { dateInput = it },
                label = { Text("日期（可留空）") },
                placeholder = { Text("YYYY-MM-DD") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            Spacer(Modifier.width(8.dp))
            Button(onClick = { scope.launch { load() } }) { Text("查询") }
        }
        if (loading) LoadingRow()
        error?.let { ErrorCard(it) }
        val data = series
        if (data != null) {
            LineChart(values = data.points.map { it.price })
            Text(
                "交易日 ${data.trading_date ?: "--"} · ${data.points.size} 点",
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            data.points.takeLast(30).reversed().forEach { point ->
                Surface(shape = MaterialTheme.shapes.small, tonalElevation = 1.dp) {
                    Row(modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp)) {
                        Text(point.time_label, fontSize = 12.sp, modifier = Modifier.width(64.dp))
                        Text(formatPrice(point.price), fontSize = 13.sp, modifier = Modifier.weight(1f))
                        Text("匹配 ${formatVolume(point.matched_volume)}", fontSize = 12.sp, modifier = Modifier.width(100.dp))
                        Text("未匹配 ${formatVolume(point.unmatched_volume)}", fontSize = 12.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun InfoTab(settings: AppSettings, code: String) {
    var mode by remember { mutableStateOf("company") }
    var sections by remember { mutableStateOf<List<CompanySectionDto>>(emptyList()) }
    var selectedSection by remember { mutableStateOf<CompanySectionDto?>(null) }
    var content by remember { mutableStateOf<CompanyContentDto?>(null) }
    var f10 by remember { mutableStateOf<F10ResponseDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    suspend fun loadCompanySections() {
        loading = true
        error = null
        try {
            val result: CompanyCategoryDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject { put("code", code) }
                TdxEngine.call("company_info.category", params)
            }
            sections = result.sections
            selectedSection = null
            content = null
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    suspend fun loadSection(section: CompanySectionDto) {
        loading = true
        error = null
        try {
            val result: CompanyContentDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("code", code)
                    put("section", section.name)
                    put("length", 16384)
                }
                TdxEngine.call("company_info.content", params)
            }
            selectedSection = section
            content = result
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    suspend fun loadF10(method: String) {
        loading = true
        error = null
        f10 = null
        try {
            val result: F10ResponseDto = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    if (method == "f10.company_profile" || method == "f10.company_news") {
                        put("code", code)
                    }
                }
                TdxEngine.call(method, params)
            }
            f10 = result
        } catch (caught: Throwable) {
            error = errorText(caught)
        } finally {
            loading = false
        }
    }

    LaunchedEffect(code, settings.endpoints, settings.timeoutMs, settings.poolSize, settings.heartbeatIntervalMs, mode) {
        when (mode) {
            "company" -> loadCompanySections()
            "profile" -> loadF10("f10.company_profile")
            "company_news" -> loadF10("f10.company_news")
            "market_news" -> loadF10("f10.market_news")
        }
    }

    Column(modifier = Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.horizontalScroll(rememberScrollState())) {
            listOf(
                "company" to "公司资料",
                "profile" to "F10概况",
                "company_news" to "公司新闻",
                "market_news" to "市场资讯",
            ).forEach { (value, label) ->
                FilterChip(selected = mode == value, onClick = { mode = value }, label = { Text(label) })
            }
        }
        if (loading) LoadingRow()
        error?.let { ErrorCard(it) }
        when (mode) {
            "company" -> {
                if (sections.isEmpty()) {
                    TextButton(onClick = { scope.launch { loadCompanySections() } }) { Text("加载公司资料目录") }
                } else if (content == null) {
                    LazyColumn(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        items(sections) { section ->
                            Surface(
                                shape = MaterialTheme.shapes.small,
                                tonalElevation = 1.dp,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(section.name.ifBlank { section.filename }, modifier = Modifier.weight(1f))
                                    TextButton(onClick = { scope.launch { loadSection(section) } }) { Text("查看") }
                                }
                            }
                        }
                    }
                } else {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(selectedSection?.name ?: "资料", fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                        TextButton(onClick = { content = null; selectedSection = null }) { Text("返回目录") }
                    }
                    Column(
                        modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = 12.dp),
                    ) {
                        SelectionContainer {
                            Text(content?.text ?: "", fontSize = 13.sp)
                        }
                    }
                }
            }
            "profile", "company_news", "market_news" -> {
                val data = f10
                if (data == null && !loading) {
                    TextButton(onClick = {
                        scope.launch {
                            loadF10(
                                when (mode) {
                                    "profile" -> "f10.company_profile"
                                    "company_news" -> "f10.company_news"
                                    else -> "f10.market_news"
                                }
                            )
                        }
                    }) { Text("加载数据") }
                }
                if (data != null) {
                    F10View(data)
                }
            }
        }
    }
}

@Composable
private fun F10View(response: F10ResponseDto) {
    Column(
        modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            "${response.entry} · ${response.result_sets.size} 张表" +
                (response.error_code?.asDisplayText()?.takeIf { it.isNotBlank() }?.let { " · 错误码 $it" } ?: ""),
            fontSize = 12.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (response.result_sets.isEmpty()) {
            SelectionContainer {
                Text(response.raw?.asDisplayText()?.ifBlank { "暂无数据" } ?: "暂无数据", fontSize = 13.sp)
            }
        }
        response.result_sets.forEach { table ->
            Surface(shape = MaterialTheme.shapes.small, tonalElevation = 1.dp, modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        "表 ${table.key} · ${table.rows.size} 行",
                        fontWeight = FontWeight.Medium,
                        fontSize = 13.sp,
                    )
                    table.rows.take(60).forEachIndexed { index, row ->
                        Column(
                            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text("#${index + 1}", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            SelectionContainer {
                                Text(
                                    row.entries.joinToString("\n") { (key, value) ->
                                        val text = value.asDisplayText()
                                        if (text.isBlank()) key else "$key：$text"
                                    },
                                    fontSize = 12.sp,
                                )
                            }
                        }
                    }
                    if (table.rows.size > 60) {
                        Text("仅展示前 60 行，共 ${table.rows.size} 行", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
        }
    }
}
