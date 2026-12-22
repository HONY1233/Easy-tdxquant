//! P1 Phase A: append-only research/explanation runs.
//!
//! The only provider currently enabled is `local_explainer`, a deterministic
//! offline explainer. It reads the same rule decision as `/api/decision/day`
//! and writes only to `research_*` tables. It never mutates facts, rules,
//! parameters or gates, and there is no execution/order route.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::{ResearchClaim, ResearchRun, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api_decision::{evaluate_day, valid_date};
use crate::clock::{format_iso_utc, now_epoch};
use crate::research::{build_bundle, explain, LOCAL_PROVIDER};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

const DEFAULT_LIST_LIMIT: usize = 20;
const MAX_LIST_LIMIT: usize = 50;
const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/research", get(list).post(create))
        .route("/api/decision/research/{id}", get(detail))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    trade_date: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct CreateRequest {
    #[serde(default)]
    trade_date: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
}

fn run_not_found(id: i64) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "research_run_not_found",
        format!("研判运行 #{id} 不存在"),
    )
    .with_hint("请从研判列表选择已有运行，或重新生成一份本地解释稿")
}

fn claims_for_run(store: &Store, run_id: i64) -> Result<Vec<ResearchClaim>, ApiError> {
    store
        .list_research_claims(run_id)
        .map_err(|error| ApiError::internal(format!("读取研判声明失败：{error}")))
}

fn claim_counts(claims: &[ResearchClaim]) -> Value {
    let supported = claims
        .iter()
        .filter(|claim| claim.verdict == "supported")
        .count();
    let unsupported = claims
        .iter()
        .filter(|claim| claim.verdict == "unsupported")
        .count();
    let unchecked = claims
        .iter()
        .filter(|claim| claim.verdict == "unchecked")
        .count();
    json!({
        "total": claims.len(),
        "supported": supported,
        "unsupported": unsupported,
        "unchecked": unchecked,
    })
}

fn list_item(store: &Store, run: &ResearchRun) -> Result<Value, ApiError> {
    let report = store
        .get_research_report(run.id)
        .map_err(|error| ApiError::internal(format!("读取研判报告失败：{error}")))?;
    let claims = claims_for_run(store, run.id)?;
    Ok(json!({
        "run": run,
        "report": report.map(|report| json!({
            "id": report.id,
            "title": report.title,
            "summary": report.summary,
            "disclaimer": report.disclaimer,
            "created_at": report.created_at,
        })),
        "claim_counts": claim_counts(&claims),
    }))
}

fn list_payload(store: &Store, query: &ListQuery) -> Result<Value, ApiError> {
    let limit = query.limit.unwrap_or(DEFAULT_LIST_LIMIT);
    if !(1..=MAX_LIST_LIMIT).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit 必须在 1..={MAX_LIST_LIMIT} 之间"
        )));
    }
    let trade_date = match query.trade_date.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(valid_date(raw)?),
        _ => None,
    };
    let runs = store
        .list_research_runs(trade_date.as_deref(), limit)
        .map_err(|error| ApiError::internal(format!("读取研判列表失败：{error}")))?;
    let mut items = Vec::with_capacity(runs.len());
    for run in &runs {
        items.push(list_item(store, run)?);
    }
    Ok(json!({
        "items": items,
        "total": items.len(),
        "trade_date": trade_date,
        "limit": limit,
        "provider": LOCAL_PROVIDER,
        "external_model": false,
    }))
}

fn parse_json_column(raw: &str, label: &str) -> Result<Value, ApiError> {
    serde_json::from_str(raw)
        .map_err(|error| ApiError::internal(format!("研判{label} JSON 损坏：{error}")))
}

fn detail_payload(store: &Store, run_id: i64, reused: bool) -> Result<Value, ApiError> {
    let run = store
        .get_research_run(run_id)
        .map_err(|error| ApiError::internal(format!("读取研判运行失败：{error}")))?
        .ok_or_else(|| run_not_found(run_id))?;
    let report = store
        .get_research_report(run_id)
        .map_err(|error| ApiError::internal(format!("读取研判报告失败：{error}")))?;
    let claims = claims_for_run(store, run_id)?;
    let mut claim_items = Vec::with_capacity(claims.len());
    for claim in &claims {
        claim_items.push(json!({
            "id": claim.id,
            "run_id": claim.run_id,
            "report_id": claim.report_id,
            "seq": claim.seq,
            "claim_type": claim.claim_type,
            "text": claim.text,
            "citations": parse_json_column(&claim.citations_json, "引用")?,
            "verdict": claim.verdict,
            "created_at": claim.created_at,
        }));
    }
    let steps = store
        .list_research_steps(run_id)
        .map_err(|error| ApiError::internal(format!("读取研判步骤失败：{error}")))?;
    let tool_calls = store
        .list_research_tool_calls(run_id)
        .map_err(|error| ApiError::internal(format!("读取研判工具轨迹失败：{error}")))?;
    let mut tool_items = Vec::with_capacity(tool_calls.len());
    for call in &tool_calls {
        tool_items.push(json!({
            "id": call.id,
            "run_id": call.run_id,
            "seq": call.seq,
            "tool": call.tool,
            "args": parse_json_column(&call.args_json, "工具参数")?,
            "result_digest": call.result_digest,
            "status": call.status,
            "error": call.error,
            "created_at": call.created_at,
        }));
    }
    let counts = claim_counts(&claims);
    Ok(json!({
        "run": run,
        "report": report,
        "claims": claim_items,
        "claim_counts": counts,
        "steps": steps,
        "tool_calls": tool_items,
        "reused": reused,
        "policy": {
            "provider": LOCAL_PROVIDER,
            "external_model": false,
            "boundary": "append-only 研判层；只读事实/规则结果，不改规则、参数、门控或事实，不下单"
        }
    }))
}

fn create_payload(
    store: &Store,
    request: &CreateRequest,
    now: &str,
) -> Result<(Value, bool), ApiError> {
    let provider = request
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(LOCAL_PROVIDER);
    if provider != LOCAL_PROVIDER {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "research_provider_unavailable",
            format!("研判 provider 未启用：{provider}"),
        )
        .with_hint("当前仅支持 local_explainer（本地离线解释稿）；外部模型接入需先配置 provider 与密钥后再启用"));
    }
    let idempotency_key = request
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(key) = idempotency_key.as_deref() {
        if key.len() > MAX_IDEMPOTENCY_KEY_LEN {
            return Err(ApiError::bad_request(format!(
                "idempotency_key 不能超过 {MAX_IDEMPOTENCY_KEY_LEN} 个字符"
            )));
        }
        if let Some(existing) = store
            .get_research_run_by_idempotency_key(key)
            .map_err(|error| ApiError::internal(format!("查询幂等键失败：{error}")))?
        {
            let payload = detail_payload(store, existing.id, true)?;
            return Ok((payload, true));
        }
    }
    let evaluated = evaluate_day(store, request.trade_date.as_deref())?;
    let draft = explain(
        &evaluated.decision,
        evaluated.index_bars,
        evaluated.evaluated_rows,
        evaluated.excluded_unavailable,
    );
    let retry_key = idempotency_key.clone();
    let bundle = build_bundle(&evaluated.decision, &draft, idempotency_key, now)
        .map_err(ApiError::internal)?;
    let run_id = match store.insert_research_bundle(&bundle) {
        Ok(id) => id,
        Err(error) => {
            if let Some(key) = retry_key.as_deref() {
                if let Some(existing) = store
                    .get_research_run_by_idempotency_key(key)
                    .map_err(|lookup| ApiError::internal(format!("查询幂等键失败：{lookup}")))?
                {
                    let payload = detail_payload(store, existing.id, true)?;
                    return Ok((payload, true));
                }
            }
            return Err(ApiError::internal(format!("保存研判稿失败：{error}")));
        }
    };
    let payload = detail_payload(store, run_id, false)?;
    Ok((payload, false))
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
    match tokio::task::spawn_blocking(move || detail_payload(&store, id, false)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn create(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<CreateRequest>,
) -> Response {
    let store = state.store_handle();
    let now = format_iso_utc(now_epoch());
    let provider = request
        .provider
        .clone()
        .unwrap_or_else(|| LOCAL_PROVIDER.to_owned());
    match tokio::task::spawn_blocking(move || create_payload(&store, &request, &now)).await {
        Ok(Ok((payload, reused))) => {
            if !reused {
                let run_id = payload["run"]["id"].as_i64().unwrap_or_default();
                let target = format!("research_runs/{run_id}");
                audit(
                    &state,
                    &require_actor(),
                    "decision.research.create",
                    &target,
                    json!({
                        "run_id": run_id,
                        "provider": provider,
                        "trade_date": payload["run"]["trade_date"],
                        "decision_digest": payload["run"]["decision_digest"],
                    }),
                    None,
                );
            }
            let status = if reused {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            (status, Json(payload)).into_response()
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

    fn fact(date: &str, zt: i64) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(zt),
            limit_down_count: Some(10),
            broken_count: Some(20),
            broken_rate: Some(20.0),
            promotion_1to2: Some(0.4),
            promotion_2to3: Some(0.35),
            prev_limit_premium: Some(1.9),
            prev_lianban_premium: Some(2.4),
            max_ladder_height: Some(6),
            big_loss_count: Some(40),
            heat_synthetic: Some(65.0),
            turnover_wan_yi: Some(1.8),
            index_pct: Some(0.6),
            data_version: "v-test".to_owned(),
            source_run_ids: Some("1".to_owned()),
            available_at: format!("{date}T07:00:00.000Z"),
            captured_at: format!("{date}T07:01:00.000Z"),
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

    fn seeded_store() -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        store
            .upsert_market_daily_fact(&fact("2026-04-02", 60))
            .unwrap();
        store
    }

    #[tokio::test]
    async fn create_detail_list_and_idempotent_replay() {
        let store = seeded_store();
        let state = crate::server::test_console_state(store);
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "idempotency_key": "smoke-1"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["reused"], false);
        assert_eq!(body["run"]["provider"], LOCAL_PROVIDER);
        assert_eq!(body["run"]["status"], "succeeded");
        assert_eq!(body["run"]["trade_date"], "2026-04-02");
        assert_eq!(body["report"]["trade_date"], "2026-04-02");
        assert_eq!(body["claim_counts"]["unsupported"], 0);
        assert!(body["claim_counts"]["supported"].as_i64().unwrap() >= 5);
        let claims = body["claims"].as_array().unwrap();
        assert!(!claims.is_empty());
        for claim in claims {
            assert_eq!(claim["verdict"], "supported");
            assert!(!claim["citations"].as_array().unwrap().is_empty());
        }
        assert_eq!(body["steps"].as_array().unwrap().len(), 4);
        assert_eq!(body["tool_calls"].as_array().unwrap().len(), 2);
        let run_id = body["run"]["id"].as_i64().unwrap();

        let (status, reused) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "idempotency_key": "smoke-1"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{reused}");
        assert_eq!(reused["reused"], true);
        assert_eq!(reused["run"]["id"], run_id);

        let (status, detail) = request_json(
            state.clone(),
            "GET",
            &format!("/api/decision/research/{run_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["run"]["id"], run_id);
        assert_eq!(detail["policy"]["external_model"], false);

        let (status, listed) = request_json(
            state.clone(),
            "GET",
            "/api/decision/research?trade_date=2026-04-02",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(listed["items"][0]["run"]["id"], run_id);

        let (status, empty) = request_json(
            state,
            "GET",
            "/api/decision/research?trade_date=2026-04-03",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn errors_are_explicit_for_provider_limits_and_missing_data() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store.clone());
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "decision_no_data");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"provider": "remote-llm"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "research_provider_unavailable");

        let (status, body) =
            request_json(state.clone(), "GET", "/api/decision/research/999", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "research_run_not_found");

        let (status, _) =
            request_json(state.clone(), "GET", "/api/decision/research?limit=0", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/research",
            Some(json!({"provider": "remote-llm"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "research_provider_unavailable");
    }
}
