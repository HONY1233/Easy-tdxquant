//! P2 Phase A: deterministic D40 paper-replay registration/query API.
//!
//! Every replay requires an explicit pre-registration note, runs the same
//! deterministic rules on historically available facts, and appends one
//! `decision_replays` record plus an audit entry. It never mutates facts,
//! rules/parameters or orders.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::{DecisionReplay, NewDecisionReplay, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api_decision::{store_error, valid_date};
use crate::clock::{format_iso_utc, now_epoch};
use crate::decision::{IndexBar, INDEX_CODE, PARAM_VERSION, RULE_VERSION};
use crate::replay::{compute_replay, ReplayError, REPLAY_DISCLAIMER, REPLAY_HEADER};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

const DEFAULT_LIST_LIMIT: usize = 20;
const MAX_LIST_LIMIT: usize = 50;
const MAX_PRE_REGISTRATION_CHARS: usize = 2000;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/replay", get(list).post(create))
        .route("/api/decision/replay/{id}", get(detail))
        .route("/api/decision/replay/{id}/export", get(export))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
    format: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CreateRequest {
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    pre_registration: Option<String>,
}

fn run_value(row: &DecisionReplay) -> Value {
    json!({
        "id": row.id,
        "from_date": row.from_date,
        "to_date": row.to_date,
        "pre_registration": row.pre_registration,
        "rule_version": row.rule_version,
        "param_version": row.param_version,
        "created_at": row.created_at,
    })
}

fn parse_result(row: &DecisionReplay) -> Result<Value, ApiError> {
    serde_json::from_str(&row.result_json)
        .map_err(|error| ApiError::internal(format!("回放结果 JSON 损坏：{error}")))
}

fn detail_payload(row: &DecisionReplay) -> Result<Value, ApiError> {
    Ok(json!({
        "run": run_value(row),
        "result": parse_result(row)?,
    }))
}

fn list_payload(store: &Store, query: &ListQuery) -> Result<Value, ApiError> {
    let limit = query.limit.unwrap_or(DEFAULT_LIST_LIMIT);
    if !(1..=MAX_LIST_LIMIT).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit 必须在 1..={MAX_LIST_LIMIT} 之间"
        )));
    }
    let rows = store.list_decision_replays(limit).map_err(store_error)?;
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        let result = parse_result(row)?;
        items.push(json!({
            "run": run_value(row),
            "metrics": {
                "decisions": result["counts"]["decisions"],
                "return_days": result["counts"]["return_days"],
                "cap_tenth_cumulative_return_pct": result["evaluation"]["modes"]["cap_tenth"]["cumulative_return_pct"],
                "overlay_cumulative_return_pct": result["evaluation"]["modes"]["overlay"]["cumulative_return_pct"],
                "index_hold_cumulative_return_pct": result["evaluation"]["baselines"]["index_hold"]["cumulative_return_pct"],
            }
        }));
    }
    let total = items.len();
    Ok(json!({
        "items": items,
        "total": total,
        "limit": limit,
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "header": REPLAY_HEADER,
        "disclaimer": REPLAY_DISCLAIMER,
    }))
}

fn replay_error(error: ReplayError) -> ApiError {
    match error {
        ReplayError::NoData(detail) => ApiError::new(StatusCode::NOT_FOUND, "decision_no_data", detail)
            .with_hint("纸面回放只使用已落库且到可用时间的 T1 事实；无数据时不生成模拟结果"),
        ReplayError::NoReturns {
            decisions,
            unavailable,
            missing_index,
            no_next,
        } => ApiError::new(
            StatusCode::CONFLICT,
            "decision_replay_no_returns",
            format!(
                "回放得到 {decisions} 个决策日，但没有可计算的 T+1 指数收益（不可用事实 {unavailable}、缺失指数收盘 {missing_index}、无下一交易日 {no_next}）"
            ),
        )
        .with_hint("需要至少一个决策日与下一交易日的 sh000001 日线收盘价；补齐指数日线或扩大日期范围后再试"),
        ReplayError::Engine(detail) => ApiError::internal(format!("回放计算失败：{detail}")),
    }
}

fn run_not_found(id: i64) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "decision_replay_not_found",
        format!("回放记录 #{id} 不存在"),
    )
    .with_hint("请从回放历史选择已有记录，或重新登记并运行一次纸面回放")
}

fn create_payload(
    store: &Store,
    from: Option<String>,
    to: Option<String>,
    pre_registration: String,
    now: &str,
) -> Result<Value, ApiError> {
    let facts = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?;
    let bars: Vec<IndexBar> = store
        .list_index_daily_bars(INDEX_CODE)
        .map_err(store_error)?
        .iter()
        .map(IndexBar::from_kline)
        .collect();
    let computation =
        compute_replay(&facts, &bars, from.as_deref(), to.as_deref()).map_err(replay_error)?;
    let result_json = serde_json::to_string(&computation.result)
        .map_err(|error| ApiError::internal(format!("序列化回放结果失败：{error}")))?;
    let id = store
        .insert_decision_replay(&NewDecisionReplay {
            from_date: computation.from_date,
            to_date: computation.to_date,
            pre_registration,
            rule_version: RULE_VERSION.to_owned(),
            param_version: PARAM_VERSION.to_owned(),
            result_json,
            created_at: now.to_owned(),
        })
        .map_err(|error| ApiError::internal(format!("保存回放登记失败：{error}")))?;
    let row = store
        .get_decision_replay(id)
        .map_err(store_error)?
        .ok_or_else(|| ApiError::internal("回放记录写入后未找到"))?;
    detail_payload(&row)
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn csv_metric_row(section: &str, scope: &str, year: &str, metrics: &Value) -> String {
    let number = |key: &str| match &metrics[key] {
        Value::Null | Value::Object(_) | Value::Array(_) => String::new(),
        Value::Number(value) => value.to_string(),
        Value::String(text) => csv_escape(text),
        Value::Bool(flag) => flag.to_string(),
    };
    format!(
        "{},{},{},{},{},{},{},{},{}",
        csv_escape(section),
        csv_escape(scope),
        csv_escape(year),
        number("days"),
        number("cumulative_return_pct"),
        number("max_drawdown_pct"),
        number("sharpe"),
        number("avg_exposure_pct"),
        number("flat_days"),
    )
}

fn replay_csv(result: &Value) -> String {
    let mut rows = vec![
        "section,scope,year,days,cumulative_return_pct,max_drawdown_pct,sharpe,avg_exposure_pct,flat_days"
            .to_owned(),
    ];
    let mut add_report = |section: &str, scope: &str, report: &Value| {
        rows.push(csv_metric_row(section, scope, "ALL", report));
        if let Some(years) = report["years"].as_object() {
            for (year, metrics) in years {
                rows.push(csv_metric_row(section, scope, year, metrics));
            }
        }
    };
    if let Some(baselines) = result["evaluation"]["baselines"].as_object() {
        for (scope, report) in baselines {
            add_report("baseline", scope, report);
        }
    }
    if let Some(modes) = result["evaluation"]["modes"].as_object() {
        for (scope, report) in modes {
            add_report("mode", scope, report);
        }
    }
    format!("\u{feff}{}\r\n", rows.join("\r\n"))
}

fn attachment_response(
    body: String,
    content_type: &'static str,
    filename: &str,
) -> Result<Response, ApiError> {
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(|error| ApiError::internal(format!("构造导出文件名失败：{error}")))?;
    let mut response = body.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, disposition);
    Ok(response)
}

async fn export(
    State(state): State<Arc<ConsoleState>>,
    Path(id): Path<i64>,
    Query(query): Query<ExportQuery>,
) -> Response {
    let format = query
        .format
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("json")
        .to_owned();
    if format != "json" && format != "csv" {
        return ApiError::bad_request("format 只能为 json 或 csv").into_response();
    }
    let store = state.store_handle();
    let outcome = tokio::task::spawn_blocking(move || {
        let row = store
            .get_decision_replay(id)
            .map_err(store_error)?
            .ok_or_else(|| run_not_found(id))?;
        let payload = detail_payload(&row)?;
        let base = format!("d40-replay-{}-{}_{}", row.id, row.from_date, row.to_date);
        if format == "csv" {
            let body = replay_csv(&payload["result"]);
            attachment_response(body, "text/csv; charset=utf-8", &format!("{base}.csv"))
        } else {
            let body = serde_json::to_string_pretty(&payload)
                .map_err(|error| ApiError::internal(format!("序列化回放导出失败：{error}")))?;
            attachment_response(
                body,
                "application/json; charset=utf-8",
                &format!("{base}.json"),
            )
        }
    })
    .await;
    match outcome {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn list(State(state): State<Arc<ConsoleState>>, Query(query): Query<ListQuery>) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || list_payload(&store, &query)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn detail(State(state): State<Arc<ConsoleState>>, Path(id): Path<i64>) -> Response {
    let store = state.store_handle();
    let outcome = tokio::task::spawn_blocking(move || {
        let row = store
            .get_decision_replay(id)
            .map_err(store_error)?
            .ok_or_else(|| run_not_found(id))?;
        detail_payload(&row)
    })
    .await;
    match outcome {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn create(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<CreateRequest>,
) -> Response {
    let pre_registration = request
        .pre_registration
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    if pre_registration.is_empty() {
        return ApiError::bad_request(
            "pre_registration 必填：请先写下本次回放预期看到什么、什么算异常",
        )
        .into_response();
    }
    if pre_registration.chars().count() > MAX_PRE_REGISTRATION_CHARS {
        return ApiError::bad_request(format!(
            "pre_registration 不能超过 {MAX_PRE_REGISTRATION_CHARS} 个字符"
        ))
        .into_response();
    }
    let pre_registration = pre_registration.to_owned();

    let from = match request
        .from
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(valid_date)
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let to = match request
        .to
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(valid_date)
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    if let (Some(from_date), Some(to_date)) = (&from, &to) {
        if from_date > to_date {
            return ApiError::bad_request("from 不能晚于 to").into_response();
        }
    }

    let store = state.store_handle();
    let now = format_iso_utc(now_epoch());
    match tokio::task::spawn_blocking(move || {
        create_payload(&store, from, to, pre_registration, &now)
    })
    .await
    {
        Ok(Ok(payload)) => {
            let run_id = payload["run"]["id"].as_i64().unwrap_or_default();
            let target = format!("decision_replays/{run_id}");
            audit(
                &state,
                &require_actor(),
                "decision.replay.create",
                &target,
                json!({
                    "run_id": run_id,
                    "from_date": payload["run"]["from_date"],
                    "to_date": payload["run"]["to_date"],
                    "rule_version": payload["run"]["rule_version"],
                    "param_version": payload["run"]["param_version"],
                }),
                None,
            );
            (StatusCode::CREATED, Json(payload)).into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use etdx_store::{MarketDailyFact, Store};
    use tower::ServiceExt;

    use super::*;

    fn fact(date: &str) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(25),
            limit_down_count: Some(10),
            broken_count: Some(20),
            broken_rate: Some(20.0),
            promotion_1to2: Some(0.4),
            promotion_2to3: Some(0.35),
            prev_limit_premium: Some(1.9),
            prev_lianban_premium: Some(2.4),
            max_ladder_height: Some(4),
            big_loss_count: Some(40),
            heat_synthetic: Some(65.0),
            turnover_wan_yi: Some(1.8),
            index_pct: Some(0.6),
            data_version: "v-replay-test".to_owned(),
            source_run_ids: Some("1".to_owned()),
            available_at: format!("{date}T07:00:00.000Z"),
            captured_at: format!("{date}T07:01:00.000Z"),
        }
    }

    fn seed(store: &Store) {
        let rows = [
            ("2025-12-31", 100.0),
            ("2026-01-02", 110.0),
            ("2026-01-05", 99.0),
            ("2026-01-06", 99.0),
        ];
        for (date, close) in rows {
            store.upsert_market_daily_fact(&fact(date)).unwrap();
            store
                .upsert_kline(
                    "sh000001",
                    "index",
                    "day",
                    "none",
                    date,
                    None,
                    None,
                    Some(close - 5.0),
                    Some(close),
                    None,
                    None,
                    None,
                )
                .unwrap();
        }
    }

    async fn request_json(
        state: Arc<ConsoleState>,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:8787")
            .header("content-type", "application/json");
        if body.is_some() {
            builder = builder.header("origin", "http://127.0.0.1:8787");
        }
        let request = builder
            .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
            .unwrap();
        let response = crate::server::router(state).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn create_detail_and_list_replay_records() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let state = crate::server::test_console_state(store);
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({
                "from": "2025-12-31",
                "to": "2026-01-06",
                "pre_registration": "预期看到修复阶段与防守为主；异常=出现未来事实或口径混算"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["run"]["from_date"], "2025-12-31");
        assert_eq!(body["run"]["to_date"], "2026-01-06");
        assert_eq!(body["result"]["header"], REPLAY_HEADER);
        assert_eq!(body["result"]["counts"]["decisions"], 4);
        assert_eq!(body["result"]["counts"]["return_days"], 3);
        assert_eq!(body["result"]["counts"]["no_next_return"], 1);
        assert!(
            body["result"]["evaluation"]["modes"]["cap_tenth"]["days"]
                .as_u64()
                .unwrap()
                == 3
        );
        assert!(body["result"]["evaluation"]["modes"]["overlay"]["years"]
            .get("2025")
            .is_some());
        let run_id = body["run"]["id"].as_i64().unwrap();

        let (status, detail) = request_json(
            state.clone(),
            "GET",
            &format!("/api/decision/replay/{run_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["run"]["id"], run_id);
        assert_eq!(
            detail["run"]["pre_registration"],
            "预期看到修复阶段与防守为主；异常=出现未来事实或口径混算"
        );
        assert_eq!(detail["result"]["counts"]["decisions"], 4);

        let (status, listed) =
            request_json(state.clone(), "GET", "/api/decision/replay?limit=10", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(listed["items"][0]["run"]["id"], run_id);
        assert_eq!(listed["items"][0]["metrics"]["decisions"], 4);
        assert_eq!(listed["header"], REPLAY_HEADER);

        let (status, missing) = request_json(state, "GET", "/api/decision/replay/9999", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing["error"]["code"], "decision_replay_not_found");
    }

    #[tokio::test]
    async fn replay_exports_json_and_csv_with_attachment_headers() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed(&store);
        let state = crate::server::test_console_state(store);
        let (status, created) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({
                "from": "2025-12-31",
                "to": "2026-01-06",
                "pre_registration": "导出验收：预期与详情一致"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["run"]["id"].as_i64().unwrap();

        let response = crate::server::router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/decision/replay/{id}/export?format=json"))
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("application/json"));
        assert!(response.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains(&format!("d40-replay-{id}-2025-12-31_2026-01-06.json")));
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let exported: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(exported["run"]["id"], id);
        assert_eq!(exported["result"]["counts"]["decisions"], 4);

        let response = crate::server::router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/decision/replay/{id}/export?format=csv"))
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("text/csv"));
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let csv = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(csv.starts_with("\u{feff}section,scope,year,days,"));
        assert!(csv.contains("baseline,empty,ALL,3,"));
        assert!(csv.contains("baseline,index_hold,ALL,3,"));
        assert!(csv.contains("mode,cap_tenth,ALL,3,"));
        assert!(csv.contains("mode,overlay,2026,"));

        let response = crate::server::router(state.clone())
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/decision/replay/{id}/export?format=xml"))
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response = crate::server::router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/decision/replay/9999/export")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn replay_errors_are_explicit_and_require_registration() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store.clone());
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({"pre_registration": "   "})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({"pre_registration": "预期", "from": "2026-01-03", "to": "2026-01-01"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({"pre_registration": "预期"})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "decision_no_data");

        store.upsert_market_daily_fact(&fact("2026-01-02")).unwrap();
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({"pre_registration": "预期"})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "decision_replay_no_returns");

        let (status, _) =
            request_json(state.clone(), "GET", "/api/decision/replay?limit=0", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = request_json(
            state.clone(),
            "POST",
            "/api/decision/replay",
            Some(json!({"pre_registration": "x".repeat(2001)})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}
