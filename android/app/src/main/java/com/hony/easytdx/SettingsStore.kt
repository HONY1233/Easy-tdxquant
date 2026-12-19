package com.hony.easytdx

import android.app.Application
import android.content.Context
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private val Context.dataStore by preferencesDataStore(name = "etdx_settings")

class SettingsRepository(private val context: Context) {
    private val json = Json { ignoreUnknownKeys = true }
    private object Keys {
        val ENDPOINTS = stringPreferencesKey("endpoints")
        val TIMEOUT_MS = longPreferencesKey("timeout_ms")
        val POOL_SIZE = longPreferencesKey("pool_size")
        val HEARTBEAT_MS = longPreferencesKey("heartbeat_ms")
        val WATCHLIST = stringPreferencesKey("watchlist")
    }

    val flow: Flow<AppSettings> = context.dataStore.data.map { prefs ->
        val endpoints = prefs[Keys.ENDPOINTS]
            ?.split('\n')
            ?.map { it.trim() }
            ?.filter { it.isNotEmpty() }
            ?: emptyList()
        val watchlist = runCatching {
            json.decodeFromString<List<WatchItem>>(prefs[Keys.WATCHLIST] ?: "[]")
        }.getOrDefault(emptyList())
        AppSettings(
            endpoints = endpoints,
            timeoutMs = prefs[Keys.TIMEOUT_MS] ?: 8000L,
            poolSize = (prefs[Keys.POOL_SIZE] ?: 2L).toInt().coerceIn(1, 8),
            heartbeatIntervalMs = prefs[Keys.HEARTBEAT_MS] ?: 30000L,
            watchlist = watchlist,
        )
    }

    suspend fun save(settings: AppSettings) {
        context.dataStore.edit { prefs ->
            prefs[Keys.ENDPOINTS] = settings.endpoints.joinToString("\n")
            prefs[Keys.TIMEOUT_MS] = settings.timeoutMs
            prefs[Keys.POOL_SIZE] = settings.poolSize.toLong()
            prefs[Keys.HEARTBEAT_MS] = settings.heartbeatIntervalMs
            prefs[Keys.WATCHLIST] = json.encodeToString(settings.watchlist)
        }
    }
}

class MainViewModel(application: Application) : AndroidViewModel(application) {
    private val repository = SettingsRepository(application)
    val settings = MutableStateFlow(AppSettings())

    init {
        TdxEngine.initialize(application)
        viewModelScope.launch {
            repository.flow.collect { settings.value = it }
        }
    }

    fun save(settings: AppSettings, reconnect: Boolean = false) {
        viewModelScope.launch {
            repository.save(settings)
            if (reconnect) {
                runCatching { TdxEngine.reconnect(settings) }
                    .onFailure { TdxEngine.close() }
            }
        }
    }

    fun addWatch(item: WatchItem) {
        viewModelScope.launch {
            val current = settings.value
            if (current.watchlist.none { it.code == item.code }) {
                repository.save(current.copy(watchlist = current.watchlist + item))
            }
        }
    }

    fun removeWatch(code: String) {
        viewModelScope.launch {
            val current = settings.value
            repository.save(current.copy(watchlist = current.watchlist.filterNot { it.code == code }))
        }
    }

    fun clearWatchlist() {
        viewModelScope.launch {
            repository.save(settings.value.copy(watchlist = emptyList()))
        }
    }

    override fun onCleared() {
        TdxEngine.close()
        super.onCleared()
    }
}
