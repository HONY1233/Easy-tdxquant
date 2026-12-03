//! Collection presets: one switch per data family.
//!
//! A preset is a *view* over existing tasks, not a second task store. Enabling
//! one turns on every task underneath it; disabling turns them all off. That
//! keeps the advanced editor authoritative and means a preset can never drift
//! from what the scheduler actually runs.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::clock::{format_iso_utc, now_epoch, shanghai_day_start};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/presets", get(list))
        .route("/api/presets/{id}", put(update))
}

/// Which family a dataset belongs to. Unknown datasets are not part of any
/// preset — the advanced page still owns them.
pub(crate) fn preset_of(dataset: &str) -> Option<&'static str> {
    let dataset = dataset.trim().to_ascii_lowercase();
    if dataset.starts_with("news") {
        Some("news")
    } else if dataset.starts_with("f10")
        || dataset.contains("financ")
        || dataset.contains("capital")
    {
        Some("financial")
    } else if dataset.starts_with("kline")
        || dataset.starts_with("quote")
        || dataset.starts_with("minute")
        || dataset.starts_with("tick")
        || dataset.starts_with("trade")
    {
        Some("market")
    } else {
        None
    }
}

fn preset_name(id: &str) -> Option<&'static str> {
    match id {
        "market" => Some("行情数据"),
        "financial" => Some("财务与公司资料"),
        "news" => Some("新闻与公告"),
        _ => None,
    }
}

/// Second level under each preset. A facet is still a view over datasets —
/// there is no separate storage layer, so a facet can never drift from the
/// tasks the scheduler actually runs.
struct Facet {
    id: &'static str,
    family: &'static str,
    name: &'static str,
}

const FACETS: &[Facet] = &[
    Facet {
        id: "market.kline",
        family: "market",
        name: "日 K 线",
    },
    Facet {
        id: "market.quote",
        family: "market",
        name: "实时快照",
    },
    Facet {
        id: "market.minute",
        family: "market",
        name: "分时",
    },
    Facet {
        id: "market.tick",
        family: "market",
        name: "逐笔成交",
    },
    Facet {
        id: "financial.f10",
        family: "financial",
        name: "公司资料 F10",
    },
    Facet {
        id: "financial.report",
        family: "financial",
        name: "财务报表",
    },
    Facet {
        id: "financial.capital",
        family: "financial",
        name: "股本变迁",
    },
    Facet {
        id: "news.market",
        family: "news",
        name: "市场快讯",
    },
    Facet {
        id: "news.announcement",
        family: "news",
        name: "公司公告",
    },
    Facet {
        id: "news.roadshow",
        family: "news",
        name: "路演",
    },
    Facet {
        id: "news.company",
        family: "news",
        name: "公司新闻",
    },
];

/// Throughput profiles. The numbers are the whole contract, so they live in
/// one table instead of being sprinkled through the UI:
///
/// - 50 symbols take about 2.9 s on one connection, 100 about 5.9 s, against
///   the gateway's 8 s request deadline. `fast` therefore stops at 100 and
///   spends parallelism instead of a longer shard.
/// - The default pool is 8 connections, two of them reserved for live quotes,
///   so four concurrent shards still leave room for collection retries.
struct SpeedProfile {
    id: &'static str,
    shard_size: i64,
    concurrency: i64,
}

const SPEEDS: &[SpeedProfile] = &[
    SpeedProfile {
        id: "steady",
        shard_size: 50,
        concurrency: 1,
    },
    SpeedProfile {
        id: "fast",
        shard_size: 100,
        concurrency: 4,
    },
    SpeedProfile {
        id: "safe",
        shard_size: 20,
        concurrency: 1,
    },
];

fn speed_profile(id: &str) -> Option<&'static SpeedProfile> {
    SPEEDS.iter().find(|profile| profile.id == id)
}

/// Finer bucket than [`preset_of`]; `None` means the dataset is only reachable
/// through the advanced editor.
pub(crate) fn facet_of(dataset: &str) -> Option<&'static str> {
    let dataset = dataset.trim().to_ascii_lowercase();
    if dataset.starts_with("news") {
        return Some(match dataset.as_str() {
            "news.announcement" => "news.announcement",
            "news.roadshow" => "news.roadshow",
            "news.company" => "news.company",
            _ => "news.market",
        });
    }
    if dataset.starts_with("kline") {
        Some("market.kline")
    } else if dataset.starts_with("quote") {
        Some("market.quote")
    } else if dataset.starts_with("minute") {
        Some("market.minute")
    } else if dataset.starts_with("tick") || dataset.starts_with("trade") {
        Some("market.tick")
    } else if dataset.starts_with("f10") {
        Some("financial.f10")
    } else if dataset.contains("capital") {
        Some("financial.capital")
    } else if dataset.contains("financ") {
        Some("financial.report")
    } else {
        None
    }
}

/// Accepts either a family id (`market`) or a facet id (`market.kline`).
fn scope_name(id: &str) -> Option<&'static str> {
    if let Some(name) = preset_name(id) {
        return Some(name);
    }
    FACETS
        .iter()
        .find(|facet| facet.id == id)
        .map(|facet| facet.name)
}

fn scope_matches(scope: &str, dataset: &str) -> bool {
    if scope.contains('.') {
        facet_of(dataset) == Some(scope)
    } else {
        preset_of(dataset) == Some(scope)
    }
}

async fn list(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let now = now_epoch();
    let loaded = tokio::task::spawn_blocking(move || {
        let tasks = store.list_tasks()?;
        let states = store.list_dataset_states()?;
        let expectations = store.list_dataset_expectations()?;
        // 覆盖率只用绝对标的总数：控制台没有"全市场标的全集"表，编一个分母
        // 只会让百分比看起来精确、实际无法解释。
        let market_symbols = store.count_distinct_kline_codes()?;
        let financial_symbols = store.count_distinct_financial_codes()?;
        let day_start = format_iso_utc(shanghai_day_start(now));
        let rows_today = |family: &str| -> Result<i64, eltdx_store::StoreError> {
            let ids: Vec<i64> = tasks
                .iter()
                .filter(|task| preset_of(&task.dataset) == Some(family))
                .map(|task| task.id)
                .collect();
            store.rows_written_since(&ids, &day_start)
        };
        let rows = (
            rows_today("market")?,
            rows_today("financial")?,
            rows_today("news")?,
        );
        let speeds = ["market", "financial", "news"]
            .iter()
            .map(|family| {
                store
                    .get_setting(&format!("preset.{family}.speed"))
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "steady".to_owned())
            })
            .collect::<Vec<_>>();
        Ok::<_, eltdx_store::StoreError>((
            tasks,
            states,
            expectations,
            market_symbols,
            financial_symbols,
            rows,
            speeds,
        ))
    })
    .await;
    let (tasks, states, expectations, market_symbols, financial_symbols, rows, speeds) =
        match loaded {
            Ok(Ok(values)) => values,
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        };

    let mut presets = Vec::new();
    for (index, id) in ["market", "financial", "news"].into_iter().enumerate() {
        let members: Vec<_> = tasks
            .iter()
            .filter(|task| preset_of(&task.dataset) == Some(id))
            .collect();
        let enabled = members.iter().filter(|task| task.enabled).count();
        let facets: Vec<Value> = FACETS
            .iter()
            .filter(|facet| facet.family == id)
            .map(|facet| {
                let members: Vec<_> = tasks
                    .iter()
                    .filter(|task| facet_of(&task.dataset) == Some(facet.id))
                    .collect();
                let enabled = members.iter().filter(|task| task.enabled).count();
                json!({
                    "id": facet.id,
                    "name": facet.name,
                    "task_count": members.len(),
                    "enabled_count": enabled,
                    "enabled": !members.is_empty() && enabled == members.len(),
                })
            })
            .collect();

        // 复用监控页的健康判定，首页"新鲜"与采集页"新鲜"不会各算一套。
        let (mut fresh, mut stale, mut dead, mut unknown) = (0_u64, 0_u64, 0_u64, 0_u64);
        let mut freshness_at: Option<String> = None;
        let mut dataset_total = 0_u64;
        for dataset_state in states
            .iter()
            .filter(|dataset_state| preset_of(&dataset_state.dataset) == Some(id))
        {
            dataset_total += 1;
            let expectation =
                crate::api_monitor::expectation_for(&expectations, &dataset_state.dataset);
            let payload = crate::api_monitor::dataset_payload(dataset_state, expectation, now);
            match payload["health"].as_str() {
                Some("fresh") => fresh += 1,
                Some("stale") => stale += 1,
                Some("dead") => dead += 1,
                _ => unknown += 1,
            }
            if let Some(at) = dataset_state
                .last_full_at
                .clone()
                .or_else(|| dataset_state.last_incremental_at.clone())
            {
                freshness_at = Some(freshness_at.map_or(at.clone(), |current| current.max(at)));
            }
        }

        let symbols = match id {
            "market" => Some(market_symbols),
            "financial" => Some(financial_symbols),
            _ => None,
        };
        let rows_today = match id {
            "market" => rows.0,
            "financial" => rows.1,
            _ => rows.2,
        };
        presets.push(json!({
            "id": id,
            "name": preset_name(id).unwrap_or(id),
            "task_count": members.len(),
            "enabled_count": enabled,
            "enabled": !members.is_empty() && enabled == members.len(),
            "task_ids": members.iter().map(|task| task.id).collect::<Vec<_>>(),
            "facets": facets,
            "speed": speeds[index],
            "coverage": {
                "symbols": symbols,
                // 没有标的全集，不编百分比。
                "percent": Value::Null,
                "freshness_at": freshness_at,
                "rows_today": rows_today,
                "datasets": {
                    "total": dataset_total,
                    "fresh": fresh,
                    "stale": stale,
                    "dead": dead,
                    "unknown": unknown,
                },
            },
        }));
    }
    Json(json!({ "presets": presets })).into_response()
}

#[derive(Deserialize)]
struct PresetRequest {
    /// Family or facet switch. Optional when only `speed` changes.
    enabled: Option<bool>,
    /// Family-level throughput profile.
    speed: Option<String>,
}

async fn update(
    State(state): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    Json(body): Json<PresetRequest>,
) -> Response {
    if let Some(speed) = body.speed {
        return set_speed(state, id, speed).await;
    }
    let Some(enabled) = body.enabled else {
        return ApiError::bad_request("enabled 或 speed 至少要给一个").into_response();
    };
    toggle(state, id, enabled).await
}

/// Applies one throughput profile to every task under a family.
///
/// Only `shard_size` and `concurrency` move: params, schedule and retention are
/// how the operator described *what* to collect, and a speed click must never
/// resend them. Facets share the family profile, so a facet id is rejected
/// instead of silently doing nothing.
async fn set_speed(state: Arc<ConsoleState>, id: String, speed: String) -> Response {
    if preset_name(&id).is_none() {
        return ApiError::bad_request("速度档只能设在套餐一级").into_response();
    }
    let Some(profile) = speed_profile(&speed) else {
        return ApiError::bad_request(format!("未知的速度档 {speed}")).into_response();
    };
    let store = state.store_handle();
    let scope = id.clone();
    let value = speed.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<usize, eltdx_store::StoreError> {
        let tasks = store.list_tasks()?;
        let mut changed = 0;
        for task in tasks {
            if preset_of(&task.dataset) != Some(scope.as_str()) {
                continue;
            }
            store.set_task_speed(task.id, profile.shard_size, profile.concurrency)?;
            changed += 1;
        }
        store.set_setting(&format!("preset.{scope}.speed"), &value)?;
        Ok(changed)
    })
    .await;

    match outcome {
        Ok(Ok(changed)) => {
            audit(
                &state,
                &require_actor(),
                "preset.speed",
                format!("preset/{id}").as_str(),
                json!({
                    "speed": speed,
                    "shard_size": profile.shard_size,
                    "concurrency": profile.concurrency,
                    "changed": changed,
                }),
                None,
            );
            Json(json!({
                "id": id,
                "speed": speed,
                "shard_size": profile.shard_size,
                "concurrency": profile.concurrency,
                "changed": changed,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn toggle(state: Arc<ConsoleState>, id: String, enabled: bool) -> Response {
    let Some(name) = scope_name(&id) else {
        return ApiError::bad_request(format!("未知的采集套餐或细化项 {id}")).into_response();
    };
    let store = state.store_handle();
    let target_id = id.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<usize, eltdx_store::StoreError> {
        let tasks = store.list_tasks()?;
        let mut changed = 0;
        for task in tasks {
            if !scope_matches(&target_id, &task.dataset) {
                continue;
            }
            if task.enabled != enabled {
                store.set_task_enabled(task.id, enabled)?;
                changed += 1;
            }
        }
        Ok(changed)
    })
    .await;

    match outcome {
        Ok(Ok(changed)) => {
            audit(
                &state,
                &require_actor(),
                "preset.update",
                format!("preset/{id}").as_str(),
                json!({ "enabled": enabled, "changed": changed }),
                None,
            );
            Json(json!({ "id": id, "name": name, "enabled": enabled, "changed": changed }))
                .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datasets_map_to_the_expected_family() {
        assert_eq!(preset_of("kline.daily"), Some("market"));
        assert_eq!(preset_of("quote.snapshot"), Some("market"));
        assert_eq!(preset_of("news.home"), Some("news"));
        assert_eq!(preset_of("f10.company"), Some("financial"));
        assert_eq!(preset_of("financial_reports"), Some("financial"));
        assert_eq!(preset_of("something.else"), None);
    }

    #[test]
    fn facets_split_each_family_further() {
        assert_eq!(facet_of("kline.daily"), Some("market.kline"));
        assert_eq!(facet_of("quote.snapshot"), Some("market.quote"));
        assert_eq!(facet_of("minute.bars"), Some("market.minute"));
        assert_eq!(facet_of("tick.trade"), Some("market.tick"));
        assert_eq!(facet_of("f10.company"), Some("financial.f10"));
        assert_eq!(facet_of("financial_reports"), Some("financial.report"));
        assert_eq!(facet_of("capital_changes"), Some("financial.capital"));
        assert_eq!(facet_of("news.announcement"), Some("news.announcement"));
        assert_eq!(facet_of("news.market"), Some("news.market"));
        assert_eq!(facet_of("something.else"), None);
    }

    #[test]
    fn scopes_accept_families_and_facets_only() {
        assert_eq!(scope_name("market"), Some("行情数据"));
        assert_eq!(scope_name("market.kline"), Some("日 K 线"));
        assert_eq!(scope_name("market.unknown"), None);
        assert!(scope_matches("market", "kline.daily"));
        assert!(scope_matches("market.kline", "kline.daily"));
        assert!(!scope_matches("market.quote", "kline.daily"));
    }

    #[test]
    fn speed_profiles_match_the_documented_throughput() {
        let values = |id: &str| speed_profile(id).map(|p| (p.shard_size, p.concurrency));
        assert_eq!(values("steady"), Some((50, 1)));
        assert_eq!(values("fast"), Some((100, 4)));
        assert_eq!(values("safe"), Some((20, 1)));
        assert!(values("turbo").is_none());
        // 100 只约 5.9 s，已贴近网关 8 s 截止时间；再大就会开始超时。
        assert!(SPEEDS.iter().all(|profile| profile.shard_size <= 100));
    }
}
