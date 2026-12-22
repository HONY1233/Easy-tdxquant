//! Local JSON import for T1 market facts and Shanghai Composite daily bars.
//!
//! This is an explicit local data-ingestion boundary: it writes only
//! `market_daily_fact` and `sh000001` daily `kline_bars` rows plus one audit
//! entry. It never derives missing fields, mutates rules/parameters/gates, calls
//! an external model, or places orders.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use etdx_store::{KlineRow, MarketDailyFact, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api_decision::{store_error, valid_date};
use crate::clock::{format_iso_utc, now_epoch, parse_iso_utc};
use crate::decision::INDEX_CODE;
use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub const FACTS_IMPORT_BOUNDARY: &str = "T1 事实本地导入：仅把显式提供的市场日事实与 sh000001 指数日线写入本地库并写审计；不推导/不补造缺失字段，不改规则/参数/门控，不调用外部模型，不下单。";
pub const FACTS_IMPORT_DISCLAIMER: &str =
    "本地导入数据仅用于确定性规则计算，不代表投资建议或交易指令；数据真实性与口径由导入方负责。";

const MAX_FACTS: usize = 1000;
const MAX_INDEX_BARS: usize = 5000;
const DEFAULT_DATA_VERSION: &str = "manual-import-v1";
const DEFAULT_SOURCE: &str = "manual-json";
const INDEX_IMPORT_SOURCE: &str = "import";

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/decision/facts/import", post(import_facts))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactImportRequest {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    facts: Vec<FactInput>,
    #[serde(default)]
    index_bars: Vec<IndexBarInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactInput {
    trade_date: String,
    #[serde(default)]
    up_count: Option<i64>,
    #[serde(default)]
    down_count: Option<i64>,
    #[serde(default)]
    limit_up_count: Option<i64>,
    #[serde(default)]
    limit_down_count: Option<i64>,
    #[serde(default)]
    broken_count: Option<i64>,
    #[serde(default)]
    broken_rate: Option<f64>,
    #[serde(default)]
    promotion_1to2: Option<f64>,
    #[serde(default)]
    promotion_2to3: Option<f64>,
    #[serde(default)]
    prev_limit_premium: Option<f64>,
    #[serde(default)]
    prev_lianban_premium: Option<f64>,
    #[serde(default)]
    max_ladder_height: Option<i64>,
    #[serde(default)]
    big_loss_count: Option<i64>,
    #[serde(default)]
    heat_synthetic: Option<f64>,
    #[serde(default)]
    turnover_wan_yi: Option<f64>,
    #[serde(default)]
    index_pct: Option<f64>,
    #[serde(default)]
    data_version: Option<String>,
    #[serde(default)]
    source_run_ids: Option<String>,
    #[serde(default)]
    available_at: Option<String>,
    #[serde(default)]
    captured_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexBarInput {
    trade_date: String,
    #[serde(default)]
    open: Option<f64>,
    #[serde(default)]
    high: Option<f64>,
    #[serde(default)]
    low: Option<f64>,
    #[serde(default)]
    close: Option<f64>,
    #[serde(default)]
    volume: Option<f64>,
    #[serde(default)]
    amount: Option<f64>,
}

struct ValidatedImport {
    source: String,
    facts: Vec<MarketDailyFact>,
    index_bars: Vec<KlineRow>,
    same_day_unavailable: Vec<String>,
    missing_core_by_date: Vec<Value>,
}

fn bad_request(message: impl Into<String>) -> ApiError {
    ApiError::bad_request(message)
}

fn non_negative_count(name: &str, value: Option<i64>) -> Result<(), ApiError> {
    if let Some(value) = value {
        if value < 0 {
            return Err(bad_request(format!("{name} 必须为非负整数")));
        }
    }
    Ok(())
}

fn finite(name: &str, value: Option<f64>) -> Result<(), ApiError> {
    if let Some(value) = value {
        if !value.is_finite() {
            return Err(bad_request(format!("{name} 必须为有限数值")));
        }
    }
    Ok(())
}

fn finite_range(name: &str, value: Option<f64>, min: f64, max: f64) -> Result<(), ApiError> {
    finite(name, value)?;
    if let Some(value) = value {
        if !(min..=max).contains(&value) {
            return Err(bad_request(format!("{name} 必须在 {min}..={max} 之间")));
        }
    }
    Ok(())
}

fn bounded_text(
    field: &str,
    value: Option<&str>,
    default: Option<&str>,
    max_chars: usize,
) -> Result<Option<String>, ApiError> {
    let text = value.map(str::trim).filter(|text| !text.is_empty());
    match text {
        Some(text) if text.chars().count() > max_chars => {
            Err(bad_request(format!("{field} 不能超过 {max_chars} 个字符")))
        }
        Some(text) => Ok(Some(text.to_owned())),
        None => Ok(default.map(str::to_owned)),
    }
}

fn parse_fact(
    input: FactInput,
    now: i64,
    source: &str,
) -> Result<(MarketDailyFact, bool), ApiError> {
    let trade_date = valid_date(&input.trade_date)?;
    for (name, value) in [
        ("up_count", input.up_count),
        ("down_count", input.down_count),
        ("limit_up_count", input.limit_up_count),
        ("limit_down_count", input.limit_down_count),
        ("broken_count", input.broken_count),
        ("max_ladder_height", input.max_ladder_height),
        ("big_loss_count", input.big_loss_count),
    ] {
        non_negative_count(name, value)?;
    }
    for (name, value) in [
        ("prev_limit_premium", input.prev_limit_premium),
        ("prev_lianban_premium", input.prev_lianban_premium),
        ("index_pct", input.index_pct),
    ] {
        finite(name, value)?;
    }
    finite_range("broken_rate", input.broken_rate, 0.0, 100.0)?;
    finite_range("promotion_1to2", input.promotion_1to2, 0.0, 1.0)?;
    finite_range("promotion_2to3", input.promotion_2to3, 0.0, 1.0)?;
    finite_range("heat_synthetic", input.heat_synthetic, 0.0, 100.0)?;
    finite("turnover_wan_yi", input.turnover_wan_yi)?;
    if input.turnover_wan_yi.is_some_and(|value| value < 0.0) {
        return Err(bad_request("turnover_wan_yi 必须为非负有限数值"));
    }

    let data_version = bounded_text(
        "data_version",
        input.data_version.as_deref(),
        Some(DEFAULT_DATA_VERSION),
        64,
    )?
    .unwrap_or_else(|| DEFAULT_DATA_VERSION.to_owned());
    let source_run_ids =
        bounded_text("source_run_ids", input.source_run_ids.as_deref(), None, 256)?;
    let cutoff = format!("{trade_date}T07:00:00.000Z");
    let available_at = input
        .available_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| cutoff.clone());
    let available_epoch = parse_iso_utc(&available_at).ok_or_else(|| {
        bad_request("available_at 必须为 UTC ISO 时间，例如 2026-04-02T07:00:00.000Z")
    })?;
    let captured_at = input
        .captured_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format_iso_utc(now));
    let captured_epoch = parse_iso_utc(&captured_at)
        .ok_or_else(|| bad_request("captured_at 必须为 UTC ISO 时间"))?;
    if captured_epoch < available_epoch {
        return Err(bad_request("captured_at 不能早于 available_at"));
    }
    let cutoff_epoch =
        parse_iso_utc(&cutoff).ok_or_else(|| ApiError::internal("无法构造事实决策时点"))?;
    let same_day_unavailable = available_epoch > cutoff_epoch;

    let fact = MarketDailyFact {
        trade_date,
        up_count: input.up_count,
        down_count: input.down_count,
        limit_up_count: input.limit_up_count,
        limit_down_count: input.limit_down_count,
        broken_count: input.broken_count,
        broken_rate: input.broken_rate,
        promotion_1to2: input.promotion_1to2,
        promotion_2to3: input.promotion_2to3,
        prev_limit_premium: input.prev_limit_premium,
        prev_lianban_premium: input.prev_lianban_premium,
        max_ladder_height: input.max_ladder_height,
        big_loss_count: input.big_loss_count,
        heat_synthetic: input.heat_synthetic,
        turnover_wan_yi: input.turnover_wan_yi,
        index_pct: input.index_pct,
        data_version: format!("{data_version};import={source}"),
        source_run_ids,
        available_at,
        captured_at,
    };
    Ok((fact, same_day_unavailable))
}

fn parse_index_bar(input: IndexBarInput) -> Result<KlineRow, ApiError> {
    let trade_date = valid_date(&input.trade_date)?;
    for (name, value) in [
        ("open", input.open),
        ("high", input.high),
        ("low", input.low),
        ("close", input.close),
    ] {
        if value.is_some_and(|value| !value.is_finite() || value <= 0.0) {
            return Err(bad_request(format!("index_bars.{name} 必须为正的有限数值")));
        }
    }
    for (name, value) in [("volume", input.volume), ("amount", input.amount)] {
        if value.is_some_and(|value| !value.is_finite() || value < 0.0) {
            return Err(bad_request(format!("index_bars.{name} 必须为非负有限数值")));
        }
    }
    let low = input
        .low
        .ok_or_else(|| bad_request("index_bars.low 不能为空"))?;
    let close = input
        .close
        .ok_or_else(|| bad_request("index_bars.close 不能为空"))?;
    if let Some(high) = input.high {
        if high + 1e-9 < low {
            return Err(bad_request("index_bars.high 不能低于 low"));
        }
    }
    Ok(KlineRow {
        code: INDEX_CODE.to_owned(),
        source: INDEX_IMPORT_SOURCE.to_owned(),
        period: "day".to_owned(),
        adjust: "none".to_owned(),
        trade_date,
        open: input.open,
        high: input.high,
        low: Some(low),
        close: Some(close),
        volume: input.volume,
        amount: input.amount,
    })
}

fn validate_import(request: FactImportRequest, now: i64) -> Result<ValidatedImport, ApiError> {
    if request.facts.len() > MAX_FACTS {
        return Err(bad_request(format!("facts 一次最多导入 {MAX_FACTS} 条")));
    }
    if request.index_bars.len() > MAX_INDEX_BARS {
        return Err(bad_request(format!(
            "index_bars 一次最多导入 {MAX_INDEX_BARS} 条"
        )));
    }
    if request.facts.is_empty() && request.index_bars.is_empty() {
        return Err(bad_request("facts 与 index_bars 不能同时为空"));
    }
    let source = bounded_text(
        "source",
        request.source.as_deref(),
        Some(DEFAULT_SOURCE),
        64,
    )?
    .unwrap_or_else(|| DEFAULT_SOURCE.to_owned());

    let mut facts = Vec::with_capacity(request.facts.len());
    let mut seen_facts = HashSet::new();
    let mut same_day_unavailable = Vec::new();
    let mut missing_core_by_date = Vec::new();
    for input in request.facts {
        let (fact, unavailable) = parse_fact(input, now, &source)?;
        if !seen_facts.insert(fact.trade_date.clone()) {
            return Err(bad_request(format!(
                "facts 中存在重复交易日 {}",
                fact.trade_date
            )));
        }
        let missing = fact.missing_core_fields();
        if !missing.is_empty() {
            missing_core_by_date.push(json!({
                "trade_date": fact.trade_date,
                "missing_core_fields": missing,
            }));
        }
        if unavailable {
            same_day_unavailable.push(fact.trade_date.clone());
        }
        facts.push(fact);
    }
    facts.sort_by(|left, right| left.trade_date.cmp(&right.trade_date));

    let mut index_bars = Vec::with_capacity(request.index_bars.len());
    let mut seen_bars = HashSet::new();
    for input in request.index_bars {
        let bar = parse_index_bar(input)?;
        if !seen_bars.insert(bar.trade_date.clone()) {
            return Err(bad_request(format!(
                "index_bars 中存在重复交易日 {}",
                bar.trade_date
            )));
        }
        index_bars.push(bar);
    }
    index_bars.sort_by(|left, right| left.trade_date.cmp(&right.trade_date));
    same_day_unavailable.sort();

    Ok(ValidatedImport {
        source,
        facts,
        index_bars,
        same_day_unavailable,
        missing_core_by_date,
    })
}

fn import_payload(store: &Store, request: FactImportRequest, now: i64) -> Result<Value, ApiError> {
    let validated = validate_import(request, now)?;
    let existing_dates: HashSet<String> = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?
        .into_iter()
        .map(|fact| fact.trade_date)
        .collect();
    let facts = validated.facts;
    let index_bars = validated.index_bars;
    let created = facts
        .iter()
        .filter(|fact| !existing_dates.contains(&fact.trade_date))
        .count();
    let updated = facts.len() - created;
    store
        .write_batch(|batch| {
            for fact in &facts {
                batch.upsert_market_daily_fact(fact)?;
            }
            if !index_bars.is_empty() {
                batch.upsert_klines(&index_bars, None)?;
            }
            Ok(())
        })
        .map_err(store_error)?;

    let mut missing_map: BTreeMap<String, Value> = BTreeMap::new();
    for item in validated.missing_core_by_date {
        if let Some(date) = item.get("trade_date").and_then(Value::as_str) {
            missing_map.insert(date.to_owned(), item);
        }
    }
    let trade_dates: Vec<String> = facts.iter().map(|fact| fact.trade_date.clone()).collect();
    let index_dates: Vec<String> = index_bars
        .iter()
        .map(|bar| bar.trade_date.clone())
        .collect();
    Ok(json!({
        "source": validated.source,
        "facts_imported": facts.len(),
        "facts_created": created,
        "facts_updated": updated,
        "trade_dates": trade_dates,
        "missing_core_by_date": missing_map.into_values().collect::<Vec<_>>(),
        "same_day_unavailable": validated.same_day_unavailable,
        "index_bars_imported": index_bars.len(),
        "index_dates": index_dates,
        "policy": {
            "local_file_import": true,
            "affects_rules": false,
            "external_model": false,
            "orders": false,
            "writes": ["market_daily_fact", "sh000001:kline_bars"],
            "boundary": FACTS_IMPORT_BOUNDARY,
        },
        "disclaimer": FACTS_IMPORT_DISCLAIMER,
    }))
}

async fn import_facts(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<FactImportRequest>,
) -> Response {
    let store = state.store_handle();
    let now = now_epoch();
    match tokio::task::spawn_blocking(move || import_payload(&store, request, now)).await {
        Ok(Ok(payload)) => {
            let actor = require_actor();
            let facts = payload["facts_imported"].as_u64().unwrap_or_default();
            let bars = payload["index_bars_imported"].as_u64().unwrap_or_default();
            let source = payload["source"].as_str().unwrap_or_default().to_owned();
            audit(
                &state,
                &actor,
                "decision.fact.import",
                "market_daily_fact",
                json!({
                    "facts": facts,
                    "index_bars": bars,
                    "source": source,
                    "trade_dates": payload["trade_dates"],
                    "index_dates": payload["index_dates"],
                }),
                None,
            );
            Json(payload).into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx_store::Store;
    use tower::ServiceExt;

    use super::*;

    fn full_fact(date: &str) -> Value {
        json!({
            "trade_date": date,
            "up_count": 3000,
            "down_count": 2000,
            "limit_up_count": 60,
            "limit_down_count": 10,
            "broken_count": 20,
            "broken_rate": 20.0,
            "promotion_1to2": 0.4,
            "promotion_2to3": 0.35,
            "prev_limit_premium": 1.9,
            "prev_lianban_premium": 2.4,
            "max_ladder_height": 6,
            "big_loss_count": 40,
            "heat_synthetic": 65.0,
            "turnover_wan_yi": 1.8,
            "index_pct": 0.6,
            "data_version": "test-import",
            "source_run_ids": "fixture"
        })
    }

    fn full_bar(date: &str) -> Value {
        json!({
            "trade_date": date,
            "open": 3000.0,
            "high": 3050.0,
            "low": 2990.0,
            "close": 3040.0,
            "volume": 100000.0,
            "amount": 300000000000.0
        })
    }

    async fn post_json(state: Arc<ConsoleState>, body: Value) -> (StatusCode, Value) {
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/decision/facts/import")
                    .header("host", "127.0.0.1:8787")
                    .header("origin", "http://127.0.0.1:8787")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn imports_facts_and_index_bars_atomically_with_audit() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let body = json!({
            "source": "fixture-json",
            "facts": [full_fact("2026-04-01"), full_fact("2026-04-02")],
            "index_bars": [full_bar("2026-04-01"), full_bar("2026-04-02")]
        });
        let (status, response) = post_json(Arc::clone(&state), body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["facts_imported"], 2);
        assert_eq!(response["facts_created"], 2);
        assert_eq!(response["facts_updated"], 0);
        assert_eq!(response["index_bars_imported"], 2);
        assert_eq!(response["trade_dates"], json!(["2026-04-01", "2026-04-02"]));
        assert_eq!(response["missing_core_by_date"], json!([]));
        assert_eq!(response["same_day_unavailable"], json!([]));
        assert_eq!(response["policy"]["affects_rules"], false);
        assert_eq!(response["policy"]["external_model"], false);
        assert_eq!(response["policy"]["orders"], false);
        assert_eq!(response["policy"]["local_file_import"], true);

        let facts = store.list_market_daily_facts(None, None).unwrap();
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[1].trade_date, "2026-04-02");
        assert_eq!(facts[1].up_count, Some(3000));
        assert_eq!(facts[1].available_at, "2026-04-02T07:00:00.000Z");
        assert!(facts[1].data_version.contains("test-import"));
        let bars = store.list_index_daily_bars(INDEX_CODE).unwrap();
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[1].close, Some(3040.0));
        assert_eq!(bars[1].low, Some(2990.0));
        assert_eq!(bars[1].source, "index");

        let (status, readiness) = {
            let app = crate::server::router(Arc::clone(&state));
            let response = app
                .oneshot(
                    Request::builder()
                        .uri("/api/decision/readiness")
                        .header("host", "127.0.0.1:8787")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        };
        assert_eq!(status, StatusCode::OK, "{readiness}");
        assert_eq!(readiness["market_fact"]["count"], 2);
        assert_eq!(readiness["index_context"]["bars"], 2);
        assert_eq!(readiness["ready"], true);
        assert_eq!(readiness["full_gate_ready"], true);

        let (status, again) = post_json(Arc::clone(&state), body).await;
        assert_eq!(status, StatusCode::OK, "{again}");
        assert_eq!(again["facts_created"], 0);
        assert_eq!(again["facts_updated"], 2);

        let mut entries = Vec::new();
        for _ in 0..80 {
            let audit = store.recent_audit(20).unwrap();
            entries = audit
                .into_iter()
                .filter(|entry| entry.action == "decision.fact.import")
                .collect();
            if entries.len() >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].target, "market_daily_fact");
        assert_eq!(entries[0].detail["facts"], 2);
        assert_eq!(entries[0].detail["index_bars"], 2);
    }

    #[tokio::test]
    async fn reports_partial_facts_and_same_day_unavailable_without_filling() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let (status, response) = post_json(
            state,
            json!({
                "facts": [{
                    "trade_date": "2026-04-02",
                    "up_count": 1052,
                    "available_at": "2026-04-02T08:00:00.000Z",
                    "captured_at": "2026-04-02T08:05:00.000Z"
                }]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["facts_created"], 1);
        assert_eq!(response["same_day_unavailable"], json!(["2026-04-02"]));
        let missing = response["missing_core_by_date"][0]["missing_core_fields"]
            .as_array()
            .unwrap();
        assert!(missing.iter().any(|field| field == "turnover_wan_yi"));
        assert!(missing.iter().any(|field| field == "down_count"));

        let fact = store.get_market_daily_fact("2026-04-02").unwrap().unwrap();
        assert_eq!(fact.up_count, Some(1052));
        assert_eq!(fact.down_count, None);
        assert_eq!(fact.broken_rate, None);
        assert_eq!(fact.data_version, "manual-import-v1;import=manual-json");
    }

    #[tokio::test]
    async fn rejects_invalid_batches_before_writing_anything() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let invalid_bodies = vec![
            json!({}),
            json!({"facts": [full_fact("2026-02-30")]}),
            json!({"facts": [full_fact("2026-04-02"), full_fact("2026-04-02")]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "up_count": -1
            }]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "broken_rate": 101
            }]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "promotion_2to3": 1.1
            }]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "heat_synthetic": 101
            }]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "turnover_wan_yi": -1
            }]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "available_at": "not-a-time"
            }]}),
            json!({"facts": [{
                "trade_date": "2026-04-02",
                "available_at": "2026-04-02T07:00:00Z",
                "captured_at": "2026-04-02T06:00:00Z"
            }]}),
            json!({"facts": [full_fact("2026-04-02")], "index_bars": [{
                "trade_date": "2026-04-02",
                "close": 3000.0
            }]}),
            json!({"index_bars": [{
                "trade_date": "2026-04-02",
                "low": 3000.0,
                "close": -1.0
            }]}),
            json!({"index_bars": [full_bar("2026-04-02"), full_bar("2026-04-02")]}),
            json!({"facts": [full_fact("2026-04-02")], "unknown": true}),
        ];
        for body in invalid_bodies {
            let (status, response) = post_json(Arc::clone(&state), body.clone()).await;
            assert!(
                status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY,
                "body={body} status={status} response={response}"
            );
            if status == StatusCode::BAD_REQUEST {
                assert_eq!(response["error"]["code"], "invalid_request", "{response}");
            }
        }
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
        assert!(store.list_index_daily_bars(INDEX_CODE).unwrap().is_empty());
    }
}
