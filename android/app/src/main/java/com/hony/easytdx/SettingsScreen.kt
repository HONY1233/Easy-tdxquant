package com.hony.easytdx

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

@Composable
fun SettingsScreen(
    settings: AppSettings,
    onSave: (AppSettings) -> Unit,
    onClearWatchlist: () -> Unit,
) {
    var endpoints by remember(settings.endpoints) { mutableStateOf(settings.endpoints.joinToString("\n")) }
    var timeout by remember(settings.timeoutMs) { mutableStateOf(settings.timeoutMs.toString()) }
    var poolSize by remember(settings.poolSize) { mutableStateOf(settings.poolSize.toString()) }
    var heartbeat by remember(settings.heartbeatIntervalMs) { mutableStateOf(settings.heartbeatIntervalMs.toString()) }
    var status by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val version = remember { TdxEngine.version() }

    fun buildCandidate(): AppSettings? {
        val timeoutValue = timeout.trim().toLongOrNull()
        val poolValue = poolSize.trim().toIntOrNull()
        val heartbeatValue = heartbeat.trim().toLongOrNull()
        if (timeoutValue == null || timeoutValue <= 0) {
            error = "超时必须为正整数（毫秒）"
            return null
        }
        if (poolValue == null || poolValue !in 1..8) {
            error = "连接池大小必须在 1 到 8 之间"
            return null
        }
        if (heartbeatValue == null || heartbeatValue < 0) {
            error = "心跳间隔必须为非负整数（毫秒）"
            return null
        }
        val list = endpoints.split('\n').map { it.trim() }.filter { it.isNotEmpty() }
        return AppSettings(
            endpoints = list,
            timeoutMs = timeoutValue,
            poolSize = poolValue,
            heartbeatIntervalMs = heartbeatValue,
            watchlist = settings.watchlist,
        )
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text("连接设置", fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        Text(
            "留空主站地址使用内置通达信主站；自定义时每行一个 host:port。",
            fontSize = 12.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        OutlinedTextField(
            value = endpoints,
            onValueChange = { endpoints = it },
            label = { Text("主站地址（可选）") },
            placeholder = { Text("例如 sz000001:7709") },
            minLines = 2,
            maxLines = 4,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                value = timeout,
                onValueChange = { timeout = it },
                label = { Text("超时 ms") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            OutlinedTextField(
                value = poolSize,
                onValueChange = { poolSize = it },
                label = { Text("连接池") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
        }
        OutlinedTextField(
            value = heartbeat,
            onValueChange = { heartbeat = it },
            label = { Text("心跳间隔 ms（0 关闭）") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                enabled = !busy,
                onClick = {
                    val candidate = buildCandidate() ?: return@Button
                    error = null
                    status = "正在保存并重连…"
                    busy = true
                    onSave(candidate)
                    scope.launch {
                        try {
                            val ping = TdxEngine.io { TdxEngine.reconnect(candidate); TdxEngine.call<String>("session.ping") }
                            status = "已保存并连接，服务器响应：$ping"
                        } catch (caught: Throwable) {
                            error = "保存完成，但连接失败：${caught.message ?: caught.javaClass.simpleName}"
                            status = null
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text("保存并重连") }
            OutlinedButton(
                enabled = !busy,
                onClick = {
                    val candidate = buildCandidate() ?: return@OutlinedButton
                    error = null
                    status = "正在测试连接…"
                    busy = true
                    scope.launch {
                        try {
                            val ping = TdxEngine.io { TdxEngine.testConnection(candidate) }
                            status = "连接成功，服务器响应：$ping"
                        } catch (caught: Throwable) {
                            error = caught.message ?: caught.javaClass.simpleName
                            status = null
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text("测试连接") }
        }

        status?.let {
            Surface(
                color = MaterialTheme.colorScheme.secondaryContainer,
                shape = MaterialTheme.shapes.small,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(it, modifier = Modifier.padding(10.dp), color = MaterialTheme.colorScheme.onSecondaryContainer)
            }
        }
        error?.let {
            Surface(
                color = MaterialTheme.colorScheme.errorContainer,
                shape = MaterialTheme.shapes.small,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(it, modifier = Modifier.padding(10.dp), color = MaterialTheme.colorScheme.onErrorContainer)
            }
        }

        Spacer(Modifier.height(4.dp))
        Text("自选股", fontWeight = FontWeight.Medium)
        Text(
            "当前共 ${settings.watchlist.size} 只证券。清空只删除本地列表，不删除其他设置。",
            fontSize = 12.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        TextButton(
            enabled = settings.watchlist.isNotEmpty(),
            onClick = { onClearWatchlist() },
        ) { Text("清空自选股") }

        Spacer(Modifier.height(12.dp))
        Text("关于", fontWeight = FontWeight.Medium)
        Text("应用版本：${BuildConfig.VERSION_NAME}", fontSize = 13.sp)
        Text("Rust 桥接版本：$version", fontSize = 13.sp)
        Text(
            "数据由手机直连通达信主站获取；仅保存自选和连接设置，不下载批量数据。",
            fontSize = 12.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        TextButton(
            enabled = !busy,
            onClick = {
                scope.launch {
                    TdxEngine.io { TdxEngine.close() }
                    status = "已关闭连接"
                }
            },
        ) { Text("关闭当前连接") }
    }
}
