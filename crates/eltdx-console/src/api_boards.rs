//! Real board (industry / concept) lookup for the demo and watch scopes.
//!
//! The gateway already decodes the TDX resource files (`tdxhy.cfg`,
//! `tdxzs*.cfg`, `infoharbor_block.dat`) and exposes them as
//! `helpers.board_quotes` and `helpers.board_member_quotes`. Both are expensive
//! (the first call downloads the resource files), so results are cached per
//! category and per board for ten minutes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{ApiError, ConsoleState};

const TTL: Duration = Duration::from_secs(600);

/// Category names accepted by `helpers.board_quotes`.
///
/// 只保留 HQ 资源真正能组成板块的分类：概念与风格来自
/// `infoharbor_block.dat`。行业/地区需要本地通达信的 `tdxzs.cfg`、`base.dbf`
/// 定义文件，HQ 不提供（`tdxzs*.cfg` 的下载尺寸为 0），所以不对外暴露。
pub const CATEGORIES: &[&str] = &["概念", "风格", "全部"];

#[derive(Clone)]
struct BoardEntry {
    code: String,
    name: String,
    change_pct: Option<f64>,
}

#[derive(Default)]
pub struct BoardService {
    boards: Mutex<HashMap<String, (Instant, Vec<BoardEntry>)>>,
    members: Mutex<HashMap<String, (Instant, Vec<String>)>>,
}

impl BoardService {
    pub fn new() -> Self {
        Self::default()
    }

    fn boards(&self) -> MutexGuard<'_, HashMap<String, (Instant, Vec<BoardEntry>)>> {
        self.boards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn members(&self) -> MutexGuard<'_, HashMap<String, (Instant, Vec<String>)>> {
        self.members
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn fresh_boards(&self, category: &str) -> Option<Vec<BoardEntry>> {
        self.boards()
            .get(category)
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, list)| list.clone())
    }

    fn store_boards(&self, category: &str, list: Vec<BoardEntry>) {
        self.boards()
            .insert(category.to_owned(), (Instant::now(), list));
    }

    fn fresh_members(&self, code: &str) -> Option<Vec<String>> {
        self.members()
            .get(code)
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, list)| list.clone())
    }

    fn store_members(&self, code: &str, list: Vec<String>) {
        self.members()
            .insert(code.to_owned(), (Instant::now(), list));
    }
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/boards", get(list))
        .route("/api/boards/{code}/members", get(members))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    category: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
}

async fn list(State(state): State<Arc<ConsoleState>>, Query(query): Query<ListQuery>) -> Response {
    let category = query
        .category
        .unwrap_or_else(|| "概念".to_owned())
        .trim()
        .to_owned();
    if !CATEGORIES.contains(&category.as_str()) {
        return ApiError::bad_request(format!(
            "未知的板块分类 {category}；当前可用：{}",
            CATEGORIES.join("、")
        ))
        .into_response();
    }
    let limit = query.limit.unwrap_or(80).clamp(1, 300);

    let entries = match state.boards().fresh_boards(&category) {
        Some(entries) => entries,
        None => match fetch_boards(&state, &category).await {
            Ok(entries) => {
                state.boards().store_boards(&category, entries.clone());
                entries
            }
            Err(message) => {
                return ApiError::new(StatusCode::BAD_GATEWAY, "boards_unavailable", message)
                    .with_hint("板块资料需要从数据源下载，请确认网络可用后重试")
                    .into_response()
            }
        },
    };

    let needle = query.q.unwrap_or_default().trim().to_lowercase();
    let items: Vec<Value> = entries
        .iter()
        .filter(|entry| {
            needle.is_empty()
                || entry.name.to_lowercase().contains(&needle)
                || entry.code.contains(&needle)
        })
        .take(limit)
        .map(|entry| {
            json!({
                "code": entry.code,
                "name": entry.name,
                "change_pct": entry.change_pct,
            })
        })
        .collect();
    Json(json!({ "category": category, "items": items })).into_response()
}

async fn fetch_boards(state: &ConsoleState, category: &str) -> Result<Vec<BoardEntry>, String> {
    // 冷进程里第一次要下载板块资源文件，失败一次很常见；重试一次即可命中缓存。
    let mut last = String::from("板块数据不可用");
    for attempt in 0..2 {
        let result = state
            .gateway()
            .call("helpers.board_quotes", json!({ "category": category }))
            .await;
        match result {
            Ok(value) => {
                let rows = value.get("rows").and_then(Value::as_array);
                let mut out = Vec::new();
                for row in rows.into_iter().flatten() {
                    let code = row.get("board_code").and_then(Value::as_str).unwrap_or("");
                    let name = row
                        .get("board_name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if code.len() == 6
                        && code.chars().all(|char| char.is_ascii_digit())
                        && !name.is_empty()
                    {
                        out.push(BoardEntry {
                            code: code.to_owned(),
                            name: name.to_owned(),
                            change_pct: row.get("change_pct").and_then(Value::as_f64),
                        });
                    }
                }
                if !out.is_empty() {
                    return Ok(out);
                }
                last = format!("分类「{category}」没有返回板块");
            }
            Err(error) => last = error.to_string(),
        }
        if attempt == 0 {
            continue;
        }
    }
    Err(last)
}

async fn members(State(state): State<Arc<ConsoleState>>, Path(code): Path<String>) -> Response {
    let code = code.trim().to_owned();
    if code.len() != 6 || !code.chars().all(|char| char.is_ascii_digit()) {
        return ApiError::bad_request("board code must be six digits").into_response();
    }
    match state.boards().fresh_members(&code) {
        Some(items) => Json(json!({ "code": code, "items": items })).into_response(),
        None => match fetch_members(&state, &code).await {
            Ok((name, items)) => {
                state.boards().store_members(&code, items.clone());
                Json(json!({ "code": code, "name": name, "items": items })).into_response()
            }
            Err(message) => ApiError::new(StatusCode::BAD_GATEWAY, "board_unavailable", message)
                .with_hint("成分股来自数据源，请稍后重试或换一个板块")
                .into_response(),
        },
    }
}

async fn fetch_members(
    state: &ConsoleState,
    code: &str,
) -> Result<(Option<String>, Vec<String>), String> {
    let mut last = String::from("板块成分不可用");
    for attempt in 0..2 {
        let result = state
            .gateway()
            .call(
                "helpers.board_member_quotes",
                json!({ "board_code": code, "refresh": false }),
            )
            .await;
        match result {
            Ok(value) => {
                let name = value
                    .get("board_name")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let display = value.get("display_members").and_then(Value::as_array);
                let raw = value.get("raw_members").and_then(Value::as_array);
                let rows = display.filter(|rows| !rows.is_empty()).or(raw);
                let mut seen = HashSet::new();
                let mut items = Vec::new();
                for row in rows.into_iter().flatten() {
                    let Some(market) = row.get("market").and_then(Value::as_i64) else {
                        continue;
                    };
                    let Some(number) = row.get("code").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(exchange) = exchange(market) else {
                        continue;
                    };
                    let full = format!("{exchange}{number}");
                    if seen.insert(full.clone()) {
                        items.push(full);
                    }
                }
                if !items.is_empty() {
                    return Ok((name, items));
                }
                last = format!("板块 {code} 没有返回成分股");
            }
            Err(error) => last = error.to_string(),
        }
        if attempt == 0 {
            continue;
        }
    }
    Err(last)
}

/// Gateway market ids: 0 深圳, 1 上海, 2 北京 (see `market_id` in eltdx-tools).
fn exchange(market: i64) -> Option<&'static str> {
    match market {
        0 => Some("sz"),
        1 => Some("sh"),
        2 => Some("bj"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_ids_map_to_the_exchange_prefix_used_by_quotes() {
        assert_eq!(exchange(0), Some("sz"));
        assert_eq!(exchange(1), Some("sh"));
        assert_eq!(exchange(2), Some("bj"));
        assert_eq!(exchange(9), None);
    }

    #[test]
    fn board_cache_expires() {
        let service = BoardService::new();
        service.store_boards(
            "概念",
            vec![BoardEntry {
                code: "880001".to_owned(),
                name: "示例".to_owned(),
                change_pct: None,
            }],
        );
        assert_eq!(service.fresh_boards("概念").map(|list| list.len()), Some(1));
        {
            let mut guard = service.boards();
            if let Some((at, _)) = guard.get_mut("概念") {
                *at = Instant::now() - TTL - Duration::from_secs(1);
            }
        }
        assert!(service.fresh_boards("概念").is_none());
    }
}
