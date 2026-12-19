package com.hony.easytdx

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            EtdxTheme {
                val viewModel: MainViewModel = viewModel()
                AppRoot(viewModel)
            }
        }
    }
}

@Composable
private fun AppRoot(vm: MainViewModel) {
    val settings by vm.settings.collectAsStateWithLifecycle()
    var route by rememberSaveable { mutableStateOf("home") }
    var previousRoute by rememberSaveable { mutableStateOf("home") }
    var detailCode by rememberSaveable { mutableStateOf("") }
    var detailName by rememberSaveable { mutableStateOf("") }

    fun openDetail(code: String, name: String, from: String) {
        detailCode = code
        detailName = name
        previousRoute = from
        route = "detail"
    }

    BackHandler(enabled = route != "home") {
        route = if (route == "detail") previousRoute else "home"
    }

    Scaffold(
        bottomBar = {
            if (route != "detail") {
                NavigationBar {
                    NavigationBarItem(
                        selected = route == "home",
                        onClick = { route = "home" },
                        icon = { Icon(Icons.Default.Star, contentDescription = "自选") },
                        label = { Text("自选") },
                    )
                    NavigationBarItem(
                        selected = route == "search",
                        onClick = { route = "search" },
                        icon = { Icon(Icons.Default.Search, contentDescription = "搜索") },
                        label = { Text("搜索") },
                    )
                    NavigationBarItem(
                        selected = route == "settings",
                        onClick = { route = "settings" },
                        icon = { Icon(Icons.Default.Settings, contentDescription = "设置") },
                        label = { Text("设置") },
                    )
                }
            }
        },
    ) { padding ->
        Box(modifier = Modifier.padding(padding)) {
            when (route) {
                "home" -> HomeScreen(
                    settings = settings,
                    onOpenDetail = { code, name -> openDetail(code, name, "home") },
                    onOpenSearch = { route = "search" },
                    onOpenSettings = { route = "settings" },
                    onRemove = vm::removeWatch,
                )
                "search" -> SearchScreen(
                    settings = settings,
                    onOpenDetail = { code, name -> openDetail(code, name, "search") },
                    onAddWatch = vm::addWatch,
                )
                "settings" -> SettingsScreen(
                    settings = settings,
                    onSave = { vm.save(it) },
                    onClearWatchlist = vm::clearWatchlist,
                )
                "detail" -> DetailScreen(
                    settings = settings,
                    code = detailCode,
                    name = detailName,
                    onBack = { route = previousRoute },
                )
            }
        }
    }
}
