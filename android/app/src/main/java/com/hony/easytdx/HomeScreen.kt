package com.hony.easytdx

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

@Composable
fun HomeScreen(
    settings: AppSettings,
    onOpenDetail: (String, String) -> Unit,
    onOpenSearch: () -> Unit,
    onOpenSettings: () -> Unit,
    onRemove: (String) -> Unit,
) {
    var snapshots by remember { mutableStateOf<Map<String, SnapshotDto>>(emptyMap()) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var lastUpdated by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    suspend fun load(showSpinner: Boolean) {
        if (settings.watchlist.isEmpty()) {
            snapshots = emptyMap()
            error = null
            return
        }
        if (showSpinner) loading = true
        try {
            val result: List<SnapshotDto> = TdxEngine.io {
                TdxEngine.ensureOpen(settings)
                val params = buildJsonObject {
                    put("codes", buildJsonArray {
                        settings.watchlist.forEach { add(JsonPrimitive(it.code)) }
                    })
                    put("on_missing", "skip")
                }
                TdxEngine.call("quotes.get_snapshots", params)
            }
            snapshots = result.associateBy { it.fullCode }
            error = null
            lastUpdated = java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.getDefault()).format(java.util.Date())
        } catch (caught: Throwable) {
            error = caught.message ?: caught.javaClass.simpleName
        } finally {
            if (showSpinner) loading = false
        }
    }

    LaunchedEffect(
        settings.watchlist,
        settings.endpoints,
        settings.timeoutMs,
        settings.poolSize,
        settings.heartbeatIntervalMs,
    ) {
        while (isActive) {
            load(settings.watchlist.isEmpty())
            delay(5000)
        }
    }

    Column(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        Surface(tonalElevation = 2.dp) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("自选行情", fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                    Text(
                        text = when {
                            settings.watchlist.isEmpty() -> "添加证券后开始查询"
                            lastUpdated != null -> "更新于 ${lastUpdated} · 每 5 秒刷新"
                            else -> "正在加载…"
                        },
                        fontSize = 12.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                TextButton(onClick = { scope.launch { load(true) } }) { Text("刷新") }
                TextButton(onClick = onOpenSettings) { Text("设置") }
            }
        }

        error?.let { message ->
            Surface(
                color = MaterialTheme.colorScheme.errorContainer,
                modifier = Modifier.fillMaxWidth().padding(12.dp),
            ) {
                Column(modifier = Modifier.padding(12.dp)) {
                    Text("查询失败", fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onErrorContainer)
                    Text(message, fontSize = 13.sp, color = MaterialTheme.colorScheme.onErrorContainer)
                }
            }
        }

        if (settings.watchlist.isEmpty()) {
            Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                    modifier = Modifier.padding(32.dp),
                ) {
                    Text("还没有自选证券", fontSize = 18.sp, fontWeight = FontWeight.Medium)
                    Text(
                        "可在搜索页输入 6 位代码或浏览市场列表后添加。",
                        textAlign = TextAlign.Center,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Button(onClick = onOpenSearch) { Text("搜索证券") }
                }
            }
        } else {
            if (loading) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(8.dp),
                    horizontalArrangement = Arrangement.Center,
                ) {
                    CircularProgressIndicator(modifier = Modifier.width(22.dp).height(22.dp), strokeWidth = 2.dp)
                }
            }
            LazyColumn(
                contentPadding = PaddingValues(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxSize(),
            ) {
                items(settings.watchlist, key = { it.code }) { item ->
                    val snapshot = snapshots[item.code]
                    QuoteRow(
                        item = item,
                        snapshot = snapshot,
                        onClick = { onOpenDetail(item.code, item.name) },
                        onRemove = { onRemove(item.code) },
                    )
                }
            }
        }
    }
}

@Composable
private fun QuoteRow(
    item: WatchItem,
    snapshot: SnapshotDto?,
    onClick: () -> Unit,
    onRemove: () -> Unit,
) {
    val change = snapshot?.change ?: 0.0
    val changePct = snapshot?.changePct ?: 0.0
    val color = changeColor(change)
    Surface(
        shape = MaterialTheme.shapes.medium,
        tonalElevation = 1.dp,
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = item.name.ifBlank { item.code },
                    fontWeight = FontWeight.Medium,
                    fontSize = 16.sp,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = item.code,
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (snapshot != null) {
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = "开 ${formatPrice(snapshot.open_price)}  高 ${formatPrice(snapshot.high_price)}  低 ${formatPrice(snapshot.low_price)}",
                        fontSize = 12.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Column(horizontalAlignment = Alignment.End) {
                Text(
                    text = formatPrice(snapshot?.last_price),
                    color = color,
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = if (snapshot != null) "${formatSigned(change)}  ${formatPercent(changePct)}" else "--",
                    color = color,
                    fontSize = 12.sp,
                )
                Spacer(Modifier.height(4.dp))
                TextButton(
                    onClick = onRemove,
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 0.dp),
                ) {
                    Text("移除", fontSize = 12.sp)
                }
            }
        }
    }
}
