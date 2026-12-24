//! Read-only market-radar API backed by the embedded gateway.
//!
//! All routes are GET-only and never write local state. Responses are cached
//! briefly so tab switches and multiple browser clients cannot multiply
//! upstream public-API requests; the client itself also enforces a shared
//! minimum interval, jitter, retries and cooldown.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{ApiError, ConsoleState};

const CACHE_TTL: Duration = Duration::from_secs(15);
const HOT_RANK_CACHE_TTL: Duration = Duration::from_secs(60);
const HISTORY_CACHE_TTL: Duration = Duration::from_secs(300);
const WIND_CACHE_TTL: Duration = Duration::from_secs(30);
const DETAIL_CACHE_TTL: Duration = Duration::from_secs(60);

const MAX_CACHE_ENTRIES: usize = 256;

type SharedMarketResult = Arc<Result<Value, ApiError>>;

struct CacheEntry {
    stored_at: Instant,
    expires_at: Instant,
    value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarketCacheStats {
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub coalesced: u64,
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<String, CacheEntry>,
    in_flight: HashMap<String, watch::Sender<Option<SharedMarketResult>>>,
    hits: u64,
    misses: u64,
    coalesced: u64,
}

enum CacheClaim {
    Hit(Value),
    Wait(watch::Receiver<Option<SharedMarketResult>>),
    Lead,
}

#[derive(Default)]
pub struct MarketCache {
    state: Mutex<CacheState>,
}

impl MarketCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn prune_locked(state: &mut CacheState, now: Instant) {
        state.entries.retain(|_, entry| entry.expires_at > now);
    }

    fn evict_oldest_locked(state: &mut CacheState) {
        while state.entries.len() > MAX_CACHE_ENTRIES {
            let oldest = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.stored_at)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    state.entries.remove(&key);
                }
                None => break,
            }
        }
    }

    /// Reads a fresh cached value without touching hit/miss counters. Used by
    /// optional LLM context assembly so it never triggers extra upstream calls.
    pub fn peek(&self, key: &str) -> Option<Value> {
        let state = self.state.lock().ok()?;
        let entry = state.entries.get(key)?;
        (Instant::now() < entry.expires_at).then(|| entry.value.clone())
    }

    #[cfg(test)]
    fn get(&self, key: &str, ttl: Duration) -> Option<Value> {
        let state = self.state.lock().ok()?;
        let entry = state.entries.get(key)?;
        let now = Instant::now();
        (now < entry.expires_at && now.duration_since(entry.stored_at) < ttl)
            .then(|| entry.value.clone())
    }

    /// Single-flight TTL cache used by Sector Center refreshes. Concurrent
    /// callers for the same key share one loader invocation; a failed loader
    /// is propagated to every waiter and is never cached. Dropping the leading
    /// future cancels the in-flight entry so waiters receive an error instead
    /// of hanging and the next caller can lead a fresh load.
    pub(crate) async fn get_or_load<F, Fut>(
        &self,
        key: &str,
        ttl: Duration,
        loader: F,
    ) -> Result<Value, ApiError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Value, ApiError>>,
    {
        match self.claim(key, ttl) {
            CacheClaim::Hit(value) => return Ok(value),
            CacheClaim::Wait(mut receiver) => loop {
                let ready = receiver.borrow().clone();
                if let Some(result) = ready {
                    return match result.as_ref() {
                        Ok(value) => Ok(value.clone()),
                        Err(error) => Err(error.clone()),
                    };
                }
                if receiver.changed().await.is_err() {
                    return Err(ApiError::internal(format!(
                        "sector cache loader for {key} was cancelled"
                    )));
                }
            },
            CacheClaim::Lead => {}
        }
        let pending = PendingMarket {
            cache: self,
            key: key.to_owned(),
            finished: false,
        };
        let outcome = loader().await;
        if let Ok(value) = &outcome {
            self.put(key.to_owned(), ttl, value.clone());
        }
        pending.finish(Arc::new(outcome.clone()));
        outcome
    }

    pub(crate) fn put(&self, key: String, ttl: Duration, value: Value) {
        if let Ok(mut state) = self.state.lock() {
            let now = Instant::now();
            Self::prune_locked(&mut state, now);
            state.entries.insert(
                key,
                CacheEntry {
                    stored_at: now,
                    expires_at: now + ttl,
                    value,
                },
            );
            Self::evict_oldest_locked(&mut state);
        }
    }

    fn claim(&self, key: &str, ttl: Duration) -> CacheClaim {
        let Ok(mut state) = self.state.lock() else {
            return CacheClaim::Lead;
        };
        let now = Instant::now();
        let hit = state.entries.get(key).and_then(|entry| {
            (now < entry.expires_at && now.duration_since(entry.stored_at) < ttl)
                .then(|| entry.value.clone())
        });
        if let Some(value) = hit {
            state.hits += 1;
            return CacheClaim::Hit(value);
        }
        state.entries.remove(key);
        if let Some(sender) = state.in_flight.get(key) {
            let receiver = sender.subscribe();
            state.coalesced += 1;
            return CacheClaim::Wait(receiver);
        }
        let (sender, _) = watch::channel(None);
        state.in_flight.insert(key.to_owned(), sender);
        state.misses += 1;
        CacheClaim::Lead
    }

    fn complete(&self, key: &str, result: SharedMarketResult) {
        let sender = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.in_flight.remove(key));
        if let Some(sender) = sender {
            let _ = sender.send(Some(result));
        }
    }

    fn cancel(&self, key: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.in_flight.remove(key);
        }
    }

    pub fn stats(&self) -> MarketCacheStats {
        let Ok(state) = self.state.lock() else {
            return MarketCacheStats::default();
        };
        MarketCacheStats {
            entries: state.entries.len(),
            hits: state.hits,
            misses: state.misses,
            coalesced: state.coalesced,
        }
    }
}

struct PendingMarket<'a> {
    cache: &'a MarketCache,
    key: String,
    finished: bool,
}

impl PendingMarket<'_> {
    fn finish(mut self, result: SharedMarketResult) {
        self.cache.complete(&self.key, result);
        self.finished = true;
    }
}

impl Drop for PendingMarket<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.cache.cancel(&self.key);
        }
    }
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/market/emotion", get(emotion))
        .route("/api/market/sector-heat", get(sector_heat))
        .route("/api/market/sector-rotation", get(sector_rotation))
        .route("/api/market/limit-up", get(limit_up))
        .route("/api/market/limit-down", get(limit_down))
        .route("/api/market/yesterday-limit-up", get(yesterday_limit_up))
        .route("/api/market/hot-rank", get(hot_rank))
        .route("/api/market/zt-reasons", get(zt_reasons))
        .route("/api/market/status", get(status))
        .route("/api/market/emotion-kph", get(emotion_kph))
        .route("/api/market/kph/sector-ranking", get(kph_sector_ranking))
        .route("/api/market/kph/sector-stocks", get(kph_sector_stocks))
        .route("/api/market/kph/limit-history", get(kph_limit_history))
        .route("/api/market/kph/limit-ladder", get(kph_limit_ladder))
        .route("/api/market/kph/market-review", get(kph_market_review))
        .route(
            "/api/market/kph/limit-resumption",
            get(kph_limit_resumption),
        )
        .route("/api/market/cls/wind", get(cls_wind))
        .route("/api/market/cls/wind-stocks", get(cls_wind_stocks))
        .route("/api/market/cls/mainline", get(cls_mainline))
        .route("/api/market/changes", get(em_changes))
        .route("/api/market/changes/detail", get(em_change_detail))
        .route("/api/market/em/index-quotes", get(em_index_quotes))
        .route("/api/market/em/sectors", get(em_sectors))
        .route("/api/market/em/sector-stocks", get(em_sector_stocks))
        .route("/api/market/em/stock-belongs", get(em_stock_belongs))
        .route("/api/market/cls/sector-industry", get(cls_sector_industry))
        .route("/api/market/cls/stock-kline", get(cls_stock_kline))
        .route("/api/market/cls/stock-timeline", get(cls_stock_timeline))
        .route("/api/market/wencai", get(wencai_query))
}

#[derive(Debug, Deserialize)]
struct DateQuery {
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RotationQuery {
    days: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct HotQuery {
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct SectorRankingQuery {
    date: Option<String>,
    zs_type: Option<String>,
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct SectorStocksQuery {
    plate_id: Option<String>,
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LimitHistoryQuery {
    date: Option<String>,
    kind: Option<String>,
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ReviewQuery {
    date: Option<String>,
    st: Option<u32>,
    page: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct WindStocksQuery {
    plate_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChangesQuery {
    change_type: Option<String>,
    filter_st: Option<bool>,
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ChangeDetailQuery {
    code: Option<String>,
    market: Option<String>,
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IndexQuotesQuery {
    all: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct SectorTypeQuery {
    sector_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SectorStocksEmQuery {
    sector_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StockBelongsQuery {
    codes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StockCodeQuery {
    stock_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StockKlineQuery {
    stock_code: Option<String>,
    kline_type: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct WencaiQuery {
    query: Option<String>,
    page: Option<u32>,
    perpage: Option<u32>,
}

async fn fetch(
    state: &Arc<ConsoleState>,
    key: String,
    ttl: Duration,
    method: &str,
    params: Value,
) -> Result<Value, ApiError> {
    let cache = state.market_cache();
    match cache.claim(&key, ttl) {
        CacheClaim::Hit(value) => return Ok(value),
        CacheClaim::Wait(mut receiver) => loop {
            let ready = receiver.borrow().clone();
            if let Some(result) = ready {
                return match result.as_ref() {
                    Ok(value) => Ok(value.clone()),
                    Err(error) => Err(error.clone()),
                };
            }
            if receiver.changed().await.is_err() {
                return Err(ApiError::internal(format!(
                    "市场雷达接口 {method} 的上游请求已取消"
                )));
            }
        },
        CacheClaim::Lead => {}
    }
    let pending = PendingMarket {
        cache,
        key: key.clone(),
        finished: false,
    };
    let outcome = state.gateway().call(method, params).await.map_err(|error| {
        ApiError::new(
            error.status,
            "market_gateway_error",
            format!("市场雷达接口 {method} 失败：{}", error.message()),
        )
        .with_hint("稍后重试；若持续失败请检查网络、代理与设置页的市场雷达限流配置")
    });
    if let Ok(value) = &outcome {
        cache.put(key, ttl, value.clone());
    }
    pending.finish(Arc::new(outcome.clone()));
    outcome
}

async fn emotion(State(state): State<Arc<ConsoleState>>) -> Response {
    match fetch(
        &state,
        "emotion".to_owned(),
        CACHE_TTL,
        "market.emotion",
        json!({}),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn sector_heat(State(state): State<Arc<ConsoleState>>) -> Response {
    match fetch(
        &state,
        "sector_heat".to_owned(),
        CACHE_TTL,
        "market.sector_heat",
        json!({}),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn sector_rotation(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<RotationQuery>,
) -> Response {
    let days = query.days.unwrap_or(4);
    match fetch(
        &state,
        format!("sector_rotation:{days}"),
        CACHE_TTL,
        "market.sector_rotation",
        json!({ "days": days }),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn limit_up(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DateQuery>,
) -> Response {
    let date = normalized_date(query.date);
    let key_date = date.as_deref().unwrap_or("today").to_owned();
    match fetch(
        &state,
        format!("limit_up:{key_date}"),
        CACHE_TTL,
        "market.limit_up_pool",
        params_for_date(date),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn limit_down(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DateQuery>,
) -> Response {
    let date = normalized_date(query.date);
    let key_date = date.as_deref().unwrap_or("today").to_owned();
    match fetch(
        &state,
        format!("limit_down:{key_date}"),
        CACHE_TTL,
        "market.limit_down_pool",
        params_for_date(date),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn yesterday_limit_up(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DateQuery>,
) -> Response {
    let date = normalized_date(query.date);
    let key_date = date.as_deref().unwrap_or("today").to_owned();
    match fetch(
        &state,
        format!("yesterday_limit_up:{key_date}"),
        CACHE_TTL,
        "market.yesterday_limit_up",
        params_for_date(date),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn hot_rank(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<HotQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(100);
    match fetch(
        &state,
        format!("hot_rank:{limit}"),
        HOT_RANK_CACHE_TTL,
        "market.hot_rank",
        json!({ "limit": limit }),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn zt_reasons(State(state): State<Arc<ConsoleState>>) -> Response {
    match fetch(
        &state,
        "zt_reasons".to_owned(),
        CACHE_TTL,
        "market.zt_reasons",
        json!({}),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn status(State(state): State<Arc<ConsoleState>>) -> Response {
    match state.gateway().call("market.diagnostics", json!({})).await {
        Ok(value) => Json(attach_cache_stats(value, state.market_cache().stats())).into_response(),
        Err(error) => ApiError::new(
            error.status,
            "market_gateway_error",
            format!("读取市场雷达状态失败：{}", error.message()),
        )
        .into_response(),
    }
}

fn attach_cache_stats(mut value: Value, stats: MarketCacheStats) -> Value {
    if let Some(map) = value.as_object_mut() {
        map.insert("cache_entries".to_owned(), json!(stats.entries));
        map.insert("cache_hits".to_owned(), json!(stats.hits));
        map.insert("cache_misses".to_owned(), json!(stats.misses));
        map.insert("cache_coalesced".to_owned(), json!(stats.coalesced));
    }
    value
}

fn required_query(value: Option<String>, name: &str) -> Result<String, ApiError> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("missing required query parameter: {name}"),
            )
        })
}

fn insert_opt(params: &mut serde_json::Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        params.insert(key.to_owned(), value);
    }
}

async fn emotion_kph(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DateQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = normalized_date(query.date);
    let key = format!("emotion_kph:{}", date.as_deref().unwrap_or("today"));
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "date", date.map(Value::String));
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.emotion_kph",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn kph_sector_ranking(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SectorRankingQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = normalized_date(query.date);
    let zs_type = normalized_date(query.zs_type);
    let limit = query.limit.unwrap_or(50);
    let key = format!(
        "kph_sector_ranking:{}:{}:{}",
        date.as_deref().unwrap_or("today"),
        zs_type.as_deref().unwrap_or("industry"),
        limit
    );
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "date", date.map(Value::String));
    insert_opt(&mut params, "zs_type", zs_type.map(Value::String));
    params.insert("limit".to_owned(), json!(limit));
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.kph_sector_ranking",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn kph_sector_stocks(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SectorStocksQuery>,
) -> Result<Json<Value>, ApiError> {
    let plate_id = required_query(query.plate_id, "plate_id")?;
    let date = normalized_date(query.date);
    let key = format!(
        "kph_sector_stocks:{plate_id}:{}",
        date.as_deref().unwrap_or("missing")
    );
    let mut params = serde_json::Map::new();
    params.insert("plate_id".to_owned(), json!(plate_id));
    insert_opt(&mut params, "date", date.map(Value::String));
    Ok(Json(
        fetch(
            &state,
            key,
            HISTORY_CACHE_TTL,
            "market.kph_sector_stocks",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn kph_limit_history(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<LimitHistoryQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = normalized_date(query.date);
    let kind = normalized_date(query.kind);
    let limit = query.limit.unwrap_or(50);
    let key = format!(
        "kph_limit_history:{}:{}:{}",
        date.as_deref().unwrap_or("missing"),
        kind.as_deref().unwrap_or("limit_up"),
        limit
    );
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "date", date.map(Value::String));
    insert_opt(&mut params, "kind", kind.map(Value::String));
    params.insert("limit".to_owned(), json!(limit));
    Ok(Json(
        fetch(
            &state,
            key,
            HISTORY_CACHE_TTL,
            "market.kph_limit_history",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn kph_limit_ladder(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DateQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = normalized_date(query.date);
    let key = format!("kph_limit_ladder:{}", date.as_deref().unwrap_or("today"));
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "date", date.map(Value::String));
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.kph_limit_ladder",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn kph_market_review(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ReviewQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = normalized_date(query.date);
    let st = query.st.unwrap_or(30);
    let page = query.page.unwrap_or(1);
    let key = format!(
        "kph_market_review:{}:{st}:{page}",
        date.as_deref().unwrap_or("today")
    );
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "date", date.map(Value::String));
    params.insert("st".to_owned(), json!(st));
    params.insert("page".to_owned(), json!(page));
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.kph_market_review",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn kph_limit_resumption(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ReviewQuery>,
) -> Result<Json<Value>, ApiError> {
    let date = normalized_date(query.date);
    let st = query.st.unwrap_or(100);
    let page = query.page.unwrap_or(1);
    let key = format!(
        "kph_limit_resumption:{}:{st}:{page}",
        date.as_deref().unwrap_or("missing")
    );
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "date", date.map(Value::String));
    params.insert("st".to_owned(), json!(st));
    params.insert("page".to_owned(), json!(page));
    Ok(Json(
        fetch(
            &state,
            key,
            HISTORY_CACHE_TTL,
            "market.kph_limit_resumption",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn cls_wind(State(state): State<Arc<ConsoleState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        fetch(
            &state,
            "cls_wind".to_owned(),
            WIND_CACHE_TTL,
            "market.cls_wind",
            json!({}),
        )
        .await?,
    ))
}

async fn cls_wind_stocks(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<WindStocksQuery>,
) -> Result<Json<Value>, ApiError> {
    let plate_code = required_query(query.plate_code, "plate_code")?;
    let key = format!("cls_wind_stocks:{plate_code}");
    Ok(Json(
        fetch(
            &state,
            key,
            WIND_CACHE_TTL,
            "market.cls_wind_stocks",
            json!({ "plate_code": plate_code }),
        )
        .await?,
    ))
}

async fn cls_mainline(State(state): State<Arc<ConsoleState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        fetch(
            &state,
            "cls_mainline".to_owned(),
            WIND_CACHE_TTL,
            "market.cls_mainline",
            json!({}),
        )
        .await?,
    ))
}

async fn em_changes(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ChangesQuery>,
) -> Result<Json<Value>, ApiError> {
    let change_type = normalized_date(query.change_type);
    let filter_st = query.filter_st.unwrap_or(true);
    let limit = query.limit.unwrap_or(200);
    let key = format!(
        "em_changes:{}:{filter_st}:{limit}",
        change_type.as_deref().unwrap_or("8201")
    );
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "change_type", change_type.map(Value::String));
    params.insert("filter_st".to_owned(), json!(filter_st));
    params.insert("limit".to_owned(), json!(limit));
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.em_changes",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn em_change_detail(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ChangeDetailQuery>,
) -> Result<Json<Value>, ApiError> {
    let code = required_query(query.code, "code")?;
    let market = required_query(query.market, "market")?;
    let date = normalized_date(query.date);
    let key = format!(
        "em_change_detail:{code}:{market}:{}",
        date.as_deref().unwrap_or("today")
    );
    let mut params = serde_json::Map::new();
    params.insert("code".to_owned(), json!(code));
    params.insert("market".to_owned(), json!(market));
    insert_opt(&mut params, "date", date.map(Value::String));
    Ok(Json(
        fetch(
            &state,
            key,
            DETAIL_CACHE_TTL,
            "market.em_change_detail",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn em_index_quotes(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<IndexQuotesQuery>,
) -> Result<Json<Value>, ApiError> {
    let all = query.all.unwrap_or(false);
    Ok(Json(
        fetch(
            &state,
            format!("em_index_quotes:{all}"),
            CACHE_TTL,
            "market.em_index_quotes",
            json!({ "all": all }),
        )
        .await?,
    ))
}

async fn em_sectors(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SectorTypeQuery>,
) -> Result<Json<Value>, ApiError> {
    let sector_type = normalized_date(query.sector_type);
    let key = format!(
        "em_sectors:{}",
        sector_type.as_deref().unwrap_or("industry")
    );
    let mut params = serde_json::Map::new();
    insert_opt(&mut params, "sector_type", sector_type.map(Value::String));
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.em_sectors",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn em_sector_stocks(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SectorStocksEmQuery>,
) -> Result<Json<Value>, ApiError> {
    let sector_code = required_query(query.sector_code, "sector_code")?;
    let key = format!("em_sector_stocks:{sector_code}");
    Ok(Json(
        fetch(
            &state,
            key,
            DETAIL_CACHE_TTL,
            "market.em_sector_stocks",
            json!({ "sector_code": sector_code }),
        )
        .await?,
    ))
}

async fn em_stock_belongs(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<StockBelongsQuery>,
) -> Result<Json<Value>, ApiError> {
    let codes = required_query(query.codes, "codes")?;
    let key = format!("em_stock_belongs:{codes}");
    Ok(Json(
        fetch(
            &state,
            key,
            HISTORY_CACHE_TTL,
            "market.em_stock_belongs",
            json!({ "stock_codes": codes }),
        )
        .await?,
    ))
}

async fn cls_sector_industry(
    State(state): State<Arc<ConsoleState>>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        fetch(
            &state,
            "cls_sector_industry".to_owned(),
            WIND_CACHE_TTL,
            "market.cls_sector_industry",
            json!({}),
        )
        .await?,
    ))
}

async fn cls_stock_kline(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<StockKlineQuery>,
) -> Result<Json<Value>, ApiError> {
    let stock_code = required_query(query.stock_code, "stock_code")?;
    let kline_type = normalized_date(query.kline_type);
    let limit = query.limit.unwrap_or(50);
    let offset = query.offset.unwrap_or(0);
    let key = format!(
        "cls_stock_kline:{stock_code}:{}:{limit}:{offset}",
        kline_type.as_deref().unwrap_or("daily")
    );
    let mut params = serde_json::Map::new();
    params.insert("stock_code".to_owned(), json!(stock_code));
    insert_opt(&mut params, "kline_type", kline_type.map(Value::String));
    params.insert("limit".to_owned(), json!(limit));
    params.insert("offset".to_owned(), json!(offset));
    Ok(Json(
        fetch(
            &state,
            key,
            DETAIL_CACHE_TTL,
            "market.cls_stock_kline",
            Value::Object(params),
        )
        .await?,
    ))
}

async fn cls_stock_timeline(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<StockCodeQuery>,
) -> Result<Json<Value>, ApiError> {
    let stock_code = required_query(query.stock_code, "stock_code")?;
    let key = format!("cls_stock_timeline:{stock_code}");
    Ok(Json(
        fetch(
            &state,
            key,
            CACHE_TTL,
            "market.cls_stock_timeline",
            json!({ "stock_code": stock_code }),
        )
        .await?,
    ))
}

async fn wencai_query(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<WencaiQuery>,
) -> Result<Json<Value>, ApiError> {
    let text = required_query(query.query, "query")?;
    let page = query.page.unwrap_or(1);
    let perpage = query.perpage.unwrap_or(50);
    let key = format!("wencai:{text}:{page}:{perpage}");
    Ok(Json(
        fetch(
            &state,
            key,
            DETAIL_CACHE_TTL,
            "market.wencai_query",
            json!({ "query": text, "page": page, "perpage": perpage }),
        )
        .await?,
    ))
}

fn normalized_date(date: Option<String>) -> Option<String> {
    date.map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn params_for_date(date: Option<String>) -> Value {
    match date {
        Some(date) => json!({ "date": date }),
        None => json!({}),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx::market::MarketClient;
    use etdx_store::Store;
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn cache_returns_fresh_values_and_expires_them() {
        let cache = MarketCache::new();
        cache.put(
            "emotion".to_owned(),
            Duration::from_secs(60),
            json!({"market_degree": "59"}),
        );
        assert_eq!(
            cache.get("emotion", Duration::from_secs(60)).unwrap()["market_degree"],
            "59"
        );
        assert!(cache.get("emotion", Duration::ZERO).is_none());
        assert!(cache.get("missing", Duration::from_secs(60)).is_none());
    }

    #[test]
    fn cache_is_bounded_and_prunes_expired_entries() {
        let cache = MarketCache::new();
        for index in 0..MAX_CACHE_ENTRIES + 8 {
            cache.put(
                format!("key-{index}"),
                Duration::from_secs(60),
                json!(index),
            );
        }
        assert_eq!(cache.stats().entries, MAX_CACHE_ENTRIES);
        assert!(cache.get("key-0", Duration::from_secs(60)).is_none());
        assert!(cache
            .get(
                &format!("key-{}", MAX_CACHE_ENTRIES + 7),
                Duration::from_secs(60)
            )
            .is_some());

        let cache = MarketCache::new();
        cache.put(
            "expired".to_owned(),
            Duration::from_millis(1),
            json!({"old": true}),
        );
        thread::sleep(Duration::from_millis(8));
        cache.put(
            "fresh".to_owned(),
            Duration::from_secs(60),
            json!({"new": true}),
        );
        assert_eq!(cache.stats().entries, 1);
        assert!(cache.get("expired", Duration::from_secs(60)).is_none());
        assert!(cache.get("fresh", Duration::from_secs(60)).is_some());
    }

    #[test]
    fn cache_claim_coalesces_waiters_and_reports_counters() {
        let cache = MarketCache::new();
        assert!(matches!(
            cache.claim("shared", Duration::from_secs(15)),
            CacheClaim::Lead
        ));
        let CacheClaim::Wait(receiver) = cache.claim("shared", Duration::from_secs(15)) else {
            panic!("second claim must wait on the in-flight request");
        };
        assert!(receiver.borrow().is_none());
        let result = Arc::new(Ok(json!({"ok": true})));
        cache.complete("shared", Arc::clone(&result));
        let ready = receiver.borrow().clone().unwrap();
        assert_eq!(ready.as_ref().as_ref().unwrap()["ok"], true);

        let stats = cache.stats();
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.coalesced, 1);
        assert_eq!(stats.hits, 0);
    }

    #[test]
    fn failed_result_is_shared_but_never_cached() {
        let cache = MarketCache::new();
        assert!(matches!(
            cache.claim("failure", Duration::from_secs(15)),
            CacheClaim::Lead
        ));
        let CacheClaim::Wait(receiver) = cache.claim("failure", Duration::from_secs(15)) else {
            panic!("second claim must wait on the in-flight failure");
        };
        cache.complete(
            "failure",
            Arc::new(Err(ApiError::internal("upstream failed"))),
        );
        let ready = receiver.borrow().clone().unwrap();
        assert!(ready.as_ref().is_err());
        assert_eq!(cache.stats().entries, 0);
        assert!(matches!(
            cache.claim("failure", Duration::from_secs(15)),
            CacheClaim::Lead
        ));
    }

    #[tokio::test]
    async fn emotion_route_uses_cache_and_reports_diagnostics() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = r#"{"code":200,"data":{"market_degree":"59","up_ratio":"76.00%","up_down_dis":{"rise_num":3520,"fall_num":1832},"limit_up_board":{"row1":["一板","二板"],"row2":[50,30],"row3":["连板率","20%","30%"]}}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let market = MarketClient::builder()
            .with_cls_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_market(Arc::clone(&store), market);
        let app = crate::server::router(Arc::clone(&state));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/market/emotion")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["market_degree"], "59");
        assert_eq!(payload["limit_up_board"][0]["name"], "一板");

        // The server thread is gone; a second request can only succeed from cache.
        server.join().unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/market/emotion")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/market/status")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let status: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status["completed_requests"], 1);
        assert_eq!(status["min_interval_ms"], 1);
        assert_eq!(status["cache_entries"], 1);
        assert_eq!(status["cache_hits"], 1);
        assert_eq!(status["cache_misses"], 1);
        assert_eq!(status["cache_coalesced"], 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_emotion_requests_share_one_upstream_call() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 2048];
            let _ = stream.read(&mut buffer);
            thread::sleep(Duration::from_millis(150));
            let body = r#"{"code":200,"data":{"market_degree":"61","up_ratio":"70.00%","up_down_dis":{"rise_num":3500,"fall_num":1900},"limit_up_board":{"row1":["一板","二板"],"row2":[45,28],"row3":["连板率","18%","22%"]}}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let market = MarketClient::builder()
            .with_cls_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_market(Arc::clone(&store), market);
        let app = crate::server::router(Arc::clone(&state));
        let request = || {
            Request::builder()
                .uri("/api/market/emotion")
                .header("host", "127.0.0.1:8787")
                .body(Body::empty())
                .unwrap()
        };
        let (first, second) = tokio::join!(
            app.clone().oneshot(request()),
            app.clone().oneshot(request())
        );
        assert_eq!(first.unwrap().status(), StatusCode::OK);
        assert_eq!(second.unwrap().status(), StatusCode::OK);
        server.join().unwrap();

        let stats = state.market_cache().stats();
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.coalesced, 1);
        assert_eq!(stats.hits, 0);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/market/status")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let status: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status["completed_requests"], 1);
        assert_eq!(status["cache_entries"], 1);
        assert_eq!(status["cache_hits"], 0);
        assert_eq!(status["cache_misses"], 1);
        assert_eq!(status["cache_coalesced"], 1);
    }

    #[tokio::test]
    async fn kph_emotion_route_and_required_query_validation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = r#"{"errcode":"0","info":{"ZT":112,"DT":2,"SJZT":95,"SJDT":2,"STZT":17,"STDT":0,"SZJS":3036,"XDJS":2008,"sign":"题材炒作热度高","0":139,"1":500,"-1":300,"szln":12345,"qscln":45678,"s_zrcs":10000,"q_zrcs":20000}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let market = MarketClient::builder()
            .with_kph_realtime_base_url(format!("http://{address}/"))
            .with_kph_history_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_market(Arc::clone(&store), market);
        let app = crate::server::router(Arc::clone(&state));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/market/emotion-kph")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["zt"], 112);
        assert_eq!(payload["realtime"], true);
        assert_eq!(payload["rise_dist"]["1"], 500);
        server.join().unwrap();

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/market/kph/sector-stocks")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/market/changes/detail")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    #[tokio::test]
    async fn em_index_route_works_and_new_required_queries_are_validated() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = r#"{"rc":0,"data":{"total":1,"diff":[{"f12":"000001","f14":"上证指数","f2":312345,"f3":123,"f4":380,"f5":1,"f6":2,"f15":313000,"f16":311000,"f17":312000,"f18":311965}]}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let market = MarketClient::builder()
            .with_eastmoney_delay_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_market(Arc::clone(&store), market);
        let app = crate::server::router(Arc::clone(&state));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/market/em/index-quotes?all=false")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["items"][0]["name"], "上证指数");
        assert_eq!(payload["items"][0]["price"], 3123.45);
        server.join().unwrap();

        for uri in [
            "/api/market/em/sector-stocks",
            "/api/market/em/stock-belongs",
            "/api/market/cls/stock-kline",
            "/api/market/cls/stock-timeline",
            "/api/market/wencai",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("host", "127.0.0.1:8787")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "uri {uri}");
        }
    }
    #[tokio::test]
    async fn get_or_load_coalesces_concurrent_callers_and_caches_success() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cache = Arc::new(MarketCache::new());
        let loads = Arc::new(AtomicUsize::new(0));
        let lead = {
            let cache = Arc::clone(&cache);
            let loads = Arc::clone(&loads);
            tokio::spawn(async move {
                cache
                    .get_or_load("sector:key", Duration::from_secs(60), || async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        Ok(json!({"value": 7}))
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
        let waiter = {
            let cache = Arc::clone(&cache);
            let loads = Arc::clone(&loads);
            tokio::spawn(async move {
                cache
                    .get_or_load("sector:key", Duration::from_secs(60), || async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        Ok(json!({"value": 99}))
                    })
                    .await
            })
        };
        let first = lead.await.unwrap().unwrap();
        let second = waiter.await.unwrap().unwrap();
        assert_eq!(first["value"], 7);
        assert_eq!(second["value"], 7);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        let stats = cache.stats();
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.coalesced, 1);
        assert_eq!(stats.entries, 1);

        let hit_loads = Arc::clone(&loads);
        let hit = cache
            .get_or_load("sector:key", Duration::from_secs(60), || async move {
                hit_loads.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"value": 100}))
            })
            .await
            .unwrap();
        assert_eq!(hit["value"], 7);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(cache.stats().hits, 1);
    }

    #[tokio::test]
    async fn get_or_load_propagates_loader_failure_without_caching() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cache = Arc::new(MarketCache::new());
        let loads = Arc::new(AtomicUsize::new(0));
        let lead = {
            let cache = Arc::clone(&cache);
            let loads = Arc::clone(&loads);
            tokio::spawn(async move {
                cache
                    .get_or_load("sector:fail", Duration::from_secs(60), || async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Err(ApiError::internal("upstream boom"))
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
        let waiter = {
            let cache = Arc::clone(&cache);
            tokio::spawn(async move {
                cache
                    .get_or_load("sector:fail", Duration::from_secs(60), || async move {
                        Ok(json!({"unexpected": true}))
                    })
                    .await
            })
        };
        let first = lead.await.unwrap();
        let second = waiter.await.unwrap();
        assert!(first.is_err());
        assert!(second.is_err());
        assert!(first.unwrap_err().message().contains("upstream boom"));
        assert_eq!(cache.stats().entries, 0);
        assert_eq!(loads.load(Ordering::SeqCst), 1);

        let recovered_loads = Arc::clone(&loads);
        let recovered = cache
            .get_or_load("sector:fail", Duration::from_secs(60), || async move {
                recovered_loads.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"ok": true}))
            })
            .await
            .unwrap();
        assert_eq!(recovered["ok"], true);
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn get_or_load_cancellation_unblocks_waiters_without_hanging() {
        let cache = Arc::new(MarketCache::new());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let lead = {
            let cache = Arc::clone(&cache);
            tokio::spawn(async move {
                cache
                    .get_or_load("sector:cancel", Duration::from_secs(60), || async move {
                        let _ = started_tx.send(());
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        Ok(json!({"never": true}))
                    })
                    .await
            })
        };
        started_rx.await.unwrap();
        let waiter = {
            let cache = Arc::clone(&cache);
            tokio::spawn(async move {
                cache
                    .get_or_load("sector:cancel", Duration::from_secs(60), || async move {
                        Ok(json!({"should_not_run": true}))
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        lead.abort();
        let outcome = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter must not hang")
            .unwrap();
        assert!(outcome.is_err());
        assert_eq!(cache.stats().entries, 0);
        // The key is free again and a new caller can lead a fresh load.
        let next = cache
            .get_or_load("sector:cancel", Duration::from_secs(60), || async move {
                Ok(json!({"fresh": true}))
            })
            .await
            .unwrap();
        assert_eq!(next["fresh"], true);
    }
}
