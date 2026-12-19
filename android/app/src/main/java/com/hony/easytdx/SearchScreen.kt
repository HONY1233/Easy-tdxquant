package com.hony.easytdx

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

private val MARKETS = listOf("sz" to "深市", "sh" to "沪市", "bj" to "北交所")

@Composable
fun SearchScreen(
    settings: AppSettings,
    onOpenDetail: (String, String) -> Unit,
    onAddWatch: (WatchItem) -> Unit,
) {
    var query by rememberSaveable { mutableStateOf("") }
    var market by rememberSaveable { mutableStateOf("sz") }
    var pageStart by rememberSaveable { mutableStateOf(0) }
    var securities by remember { mutableStateOf<List<SecurityDto>>(emptyList()) }
    var directQuote by remember { mutableStateOf<SnapshotDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val pageSize = 80

    suspend fun loadPage(start: Int) {
        loading = true
        error = null
        message = null
        try {
            val rows: List<SecurityDto> = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("market", market)
                    put("start", start)
                    put("limit", pageSize)
                }
                TdxEngine.call("codes.list", params)
            }
            securities = rows
            pageStart = start
        } catch (caught: Throwable) {
            error = caught.message ?: caught.javaClass.simpleName
        } finally {
            loading = false
        }
    }

    suspend fun lookupCode() {
        val normalized = normalizeInputCode(query)
        if (!isValidCodeInput(normalized)) {
            error = "请输入 6 位证券代码或带 sh/sz/bj 前缀的代码"
            directQuote = null
            return
        }
        loading = true
        error = null
        message = null
        try {
            val rows: List<SnapshotDto> = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("codes", buildJsonArray { add(JsonPrimitive(normalized)) })
                    put("on_missing", "skip")
                }
                TdxEngine.call("quotes.get_snapshots", params)
            }
            directQuote = rows.firstOrNull()
            if (directQuote == null) error = "未查询到该代码的行情"
        } catch (caught: Throwable) {
            error = caught.message ?: caught.javaClass.simpleName
            directQuote = null
        } finally {
            loading = false
        }
    }

    val inputValid = isValidCodeInput(query)
    val filtered = if (query.isBlank() || inputValid) securities else securities.filter {
        it.code.contains(query.trim(), ignoreCase = true) || it.name.contains(query.trim(), ignoreCase = true)
    }

    Column(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        Surface(tonalElevation = 2.dp) {
            Column(modifier = Modifier.fillMaxWidth().padding(16.dp)) {
                Text("搜索证券", fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = query,
                    onValueChange = {
                        query = it
                        directQuote = null
                        error = null
                        message = null
                    },
                    label = { Text("代码 / 名称筛选") },
                    placeholder = { Text("如 600000、sz000001 或 浦发") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Button(onClick = { scope.launch { lookupCode() } }) { Text("按代码查询") }
                    Spacer(Modifier.width(8.dp))
                    TextButton(onClick = { scope.launch { loadPage(pageStart) } }) { Text("加载当前市场页") }
                }
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    MARKETS.forEach { (code, label) ->
                        FilterChip(
                            selected = market == code,
                            onClick = {
                                market = code
                                scope.launch { loadPage(0) }
                            },
                            label = { Text(label) },
                        )
                    }
                }
            }
        }

        error?.let {
            Surface(
                color = MaterialTheme.colorScheme.errorContainer,
                modifier = Modifier.fillMaxWidth().padding(12.dp),
            ) {
                Text(it, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.padding(12.dp))
            }
        }
        message?.let {
            Surface(
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
            ) {
                Text(it, color = MaterialTheme.colorScheme.onSecondaryContainer, modifier = Modifier.padding(10.dp))
            }
        }
        if (loading) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(12.dp),
                horizontalArrangement = Arrangement.Center,
            ) {
                CircularProgressIndicator(strokeWidth = 2.dp)
            }
        }

        directQuote?.let { quote ->
            Surface(
                tonalElevation = 2.dp,
                shape = MaterialTheme.shapes.medium,
                modifier = Modifier.fillMaxWidth().padding(12.dp),
            ) {
                Column(modifier = Modifier.padding(14.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(quote.fullCode, fontWeight = FontWeight.SemiBold, fontSize = 16.sp)
                            Text(
                                "最新 ${formatPrice(quote.last_price)}  ${formatSigned(quote.change)}  ${formatPercent(quote.changePct)}",
                                color = changeColor(quote.change),
                                fontSize = 14.sp,
                            )
                        }
                        TextButton(onClick = {
                            onAddWatch(WatchItem(quote.fullCode, ""))
                            message = "已添加到自选：${quote.fullCode}"
                        }) { Text("加自选") }
                        TextButton(onClick = { onOpenDetail(quote.fullCode, "") }) { Text("详情") }
                    }
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "第 ${pageStart + 1} - ${pageStart + securities.size} 条",
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(1f),
            )
            TextButton(
                enabled = pageStart > 0 && !loading,
                onClick = { scope.launch { loadPage((pageStart - pageSize).coerceAtLeast(0)) } },
            ) { Text("上一页") }
            TextButton(
                enabled = securities.size >= pageSize && !loading,
                onClick = { scope.launch { loadPage(pageStart + pageSize) } },
            ) { Text("下一页") }
        }

        LazyColumn(
            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
            if (securities.isEmpty() && !loading) {
                item {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(
                            "点击“加载当前市场页”按页浏览证券，并可在输入框筛选当前页。",
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            items(filtered, key = { it.fullCode }) { security ->
                Surface(
                    shape = MaterialTheme.shapes.small,
                    tonalElevation = 1.dp,
                    modifier = Modifier.fillMaxWidth().clickable { onOpenDetail(security.fullCode, security.name) },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(security.name.ifBlank { security.code }, fontWeight = FontWeight.Medium)
                            Text(
                                "${security.fullCode} · ${security.category.ifBlank { security.board }}",
                                fontSize = 12.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        TextButton(onClick = {
                            onAddWatch(WatchItem(security.fullCode, security.name))
                            message = "已添加到自选：${security.name.ifBlank { security.fullCode }}"
                        }) { Text("加自选") }
                    }
                }
            }
        }
    }
}
