//! Stock lookup for the "我的数据" page.
//!
//! Two kinds of data meet here:
//!
//! - The code → name index comes from the gateway (`codes.latest_stock_list`).
//!   It is cached for ten minutes because scanning the whole market is not
//!   something a search box should do per keystroke.
//! - The per-security summary and the market-wide completeness read local
//!   SQLite only, so they still work when the gateway is unreachable.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{ApiError, ConsoleState};

const INDEX_TTL: Duration = Duration::from_secs(600);
const COVERAGE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct Stock {
    code: String,
    name: String,
}

/// Cached code → name list. `None` means "never fetched successfully".
#[derive(Default)]
pub struct StockIndex {
    entries: Mutex<Option<(Instant, Vec<Stock>)>>,
}

impl StockIndex {
    pub fn new() -> Self {
        Self::default()
    }

    fn fresh(&self) -> Option<Vec<Stock>> {
        let guard = self.lock();
        guard
            .as_ref()
            .and_then(|(at, list)| (at.elapsed() < INDEX_TTL).then(|| list.clone()))
    }

    fn store(&self, list: Vec<Stock>) {
        *self.lock() = Some((Instant::now(), list));
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Instant, Vec<Stock>)>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Market completeness is a handful of `COUNT(DISTINCT code)` scans; caching
/// keeps a page refresh from re-running them.
#[derive(Default)]
pub struct CoverageCache {
    entry: Mutex<Option<(Instant, Value)>>,
}

impl CoverageCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn fresh(&self) -> Option<Value> {
        let guard = self.lock();
        guard
            .as_ref()
            .and_then(|(at, value)| (at.elapsed() < COVERAGE_TTL).then(|| value.clone()))
    }

    fn store(&self, value: Value) {
        *self.lock() = Some((Instant::now(), value));
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Instant, Value)>> {
        self.entry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/stocks/search", get(search))
        .route("/api/stocks/{code}", get(summary))
        .route("/api/coverage", get(coverage))
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn search(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SearchQuery>,
) -> Response {
    let raw = query.q.unwrap_or_default().trim().to_owned();
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    if raw.is_empty() {
        return Json(json!({ "items": [], "source": "empty" })).into_response();
    }

    let needle = raw.to_ascii_lowercase();
    let normalized = normalize_code(&raw);
    let index = match state.stock_index().fresh() {
        Some(entries) => Some(entries),
        None => fetch_index(&state).await,
    };
    let source = if index.is_some() {
        "index"
    } else {
        "code_only"
    };
    let mut items: Vec<Value> = Vec::new();
    match index {
        Some(entries) => {
            for stock in entries {
                if items.len() >= limit {
                    break;
                }
                if stock.code.to_ascii_lowercase().contains(&needle)
                    || stock.name.to_lowercase().contains(&needle)
                {
                    items.push(json!({ "code": stock.code, "name": stock.name }));
                }
            }
            // 名称索引里没有这只票（新股、退市、名称刚改）时，仍允许按代码看本地数据。
            if let Some(code) = normalized {
                if items.len() < limit
                    && !items
                        .iter()
                        .any(|item| item["code"].as_str() == Some(code.as_str()))
                {
                    items.insert(0, json!({ "code": code, "name": Value::Null }));
                }
            }
        }
        None => {
            if let Some(code) = normalized {
                items.push(json!({ "code": code, "name": Value::Null }));
            }
        }
    }
    items.truncate(limit);
    Json(json!({ "items": items, "source": source })).into_response()
}

async fn fetch_index(state: &ConsoleState) -> Option<Vec<Stock>> {
    // 冷进程里第一次全市场扫描可能撞上操作截止时间；第二次通常已经在 SDK
    // 自己的缓存里，所以重试一次比把"名称未知"丢给用户更划算。
    for attempt in 0..2 {
        let value = match state
            .gateway()
            .call("codes.latest_stock_list", json!({}))
            .await
        {
            Ok(value) => value,
            Err(_) if attempt == 0 => continue,
            Err(_) => return None,
        };
        let rows = value.as_array()?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(exchange) = row.get("exchange").and_then(Value::as_str) else {
                continue;
            };
            let Some(number) = row.get("code").and_then(Value::as_str) else {
                continue;
            };
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if name.is_empty() {
                continue;
            }
            out.push(Stock {
                code: format!("{}{number}", exchange.to_ascii_lowercase()),
                name: name.to_owned(),
            });
        }
        if !out.is_empty() {
            state.stock_index().store(out.clone());
            return Some(out);
        }
        if attempt == 0 {
            continue;
        }
    }
    None
}

async fn summary(State(state): State<Arc<ConsoleState>>, Path(code): Path<String>) -> Response {
    let code = normalize_code(&code).unwrap_or_else(|| code.to_ascii_lowercase());
    // 名称只从已有缓存里取，不在详情请求里联网：详情页不该因为网关慢而转圈。
    let name = state
        .stock_index()
        .fresh()
        .and_then(|list| list.into_iter().find(|stock| stock.code == code))
        .map(|stock| stock.name);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || store.summarize_symbol(&lookup)).await;
    match result {
        Ok(Ok(datasets)) => {
            Json(json!({ "code": code, "name": name, "datasets": datasets })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Warms the code → name index in the background.
///
/// The first `codes.latest_stock_list` of a process can take long enough to
/// fail; doing it once at startup means the first search a user types already
/// hits the cache instead of returning "名称未知".
pub fn spawn_prefetch(state: Arc<ConsoleState>) {
    tokio::spawn(async move {
        if state.stock_index().fresh().is_none() {
            let _ = fetch_index(&state).await;
        }
    });
}

async fn coverage(State(state): State<Arc<ConsoleState>>) -> Response {
    if let Some(value) = state.coverage().fresh() {
        return Json(value).into_response();
    }
    let store = state.store_handle();
    let bars = tokio::task::spawn_blocking(move || store.market_coverage()).await;
    match bars {
        Ok(Ok(bars)) => {
            let value = json!({ "items": bars });
            state.coverage().store(value.clone());
            Json(value).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// `600519` / `sh600519` / `SH600519` → `sh600519`. Anything else is returned
/// as `None` so the caller can fall back to name matching.
pub(crate) fn normalize_code(raw: &str) -> Option<String> {
    let text = raw.trim().to_ascii_lowercase();
    for prefix in ["sh", "sz", "bj"] {
        if let Some(digits) = text.strip_prefix(prefix) {
            return (digits.len() == 6 && digits.chars().all(|char| char.is_ascii_digit()))
                .then(|| format!("{prefix}{digits}"));
        }
    }
    if text.len() == 6 && text.chars().all(|char| char.is_ascii_digit()) {
        let prefix = match text.as_bytes()[0] {
            b'6' => "sh",
            b'0' | b'3' => "sz",
            b'4' | b'8' | b'9' => "bj",
            _ => "sz",
        };
        return Some(format!("{prefix}{text}"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_codes_gain_the_right_exchange() {
        assert_eq!(normalize_code("600519").as_deref(), Some("sh600519"));
        assert_eq!(normalize_code("000001").as_deref(), Some("sz000001"));
        assert_eq!(normalize_code("300750").as_deref(), Some("sz300750"));
        assert_eq!(normalize_code("830799").as_deref(), Some("bj830799"));
    }

    #[test]
    fn prefixed_and_upper_case_codes_are_normalised() {
        assert_eq!(normalize_code("SH600519").as_deref(), Some("sh600519"));
        assert_eq!(normalize_code(" sz000001 ").as_deref(), Some("sz000001"));
        assert_eq!(normalize_code("sh60051"), None);
        assert_eq!(normalize_code("贵州茅台"), None);
    }

    #[test]
    fn the_index_cache_is_used_until_it_expires() {
        let index = StockIndex::new();
        assert!(index.fresh().is_none());
        index.store(vec![Stock {
            code: "sh600519".to_owned(),
            name: "贵州茅台".to_owned(),
        }]);
        assert_eq!(index.fresh().map(|list| list.len()), Some(1));
        // 手动把时间戳推回过期之前，验证 fresh 只看 TTL。
        {
            let mut guard = index.lock();
            if let Some((at, _)) = guard.as_mut() {
                *at = Instant::now() - INDEX_TTL - Duration::from_secs(1);
            }
        }
        assert!(index.fresh().is_none());
    }
}
