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

use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/presets", get(list))
        .route("/api/presets/{id}", put(toggle))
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
    let loaded = tokio::task::spawn_blocking(move || store.list_tasks()).await;
    let tasks = match loaded {
        Ok(Ok(tasks)) => tasks,
        Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };

    let mut presets = Vec::new();
    for id in ["market", "financial", "news"] {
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
        presets.push(json!({
            "id": id,
            "name": preset_name(id).unwrap_or(id),
            "task_count": members.len(),
            "enabled_count": enabled,
            "enabled": !members.is_empty() && enabled == members.len(),
            "task_ids": members.iter().map(|task| task.id).collect::<Vec<_>>(),
            "facets": facets,
        }));
    }
    Json(json!({ "presets": presets })).into_response()
}

#[derive(Deserialize)]
struct ToggleRequest {
    enabled: bool,
}

async fn toggle(
    State(state): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    Json(body): Json<ToggleRequest>,
) -> Response {
    let Some(name) = scope_name(&id) else {
        return ApiError::bad_request(format!("未知的采集套餐或细化项 {id}")).into_response();
    };
    let store = state.store_handle();
    let target_id = id.clone();
    let enabled = body.enabled;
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
}
