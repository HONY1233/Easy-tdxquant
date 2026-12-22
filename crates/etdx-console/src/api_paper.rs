//! P3 Phase C: local manual paper portfolio CRUD and rule-cap comparison.
//!
//! Positions are local hypothetical records scoped to a decision trade date.
//! Writes only touch `decision_paper_positions` and write audit entries; they
//! never modify market facts, rules, parameters, gates or orders.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use etdx_store::{NewPaperPosition, PaperPosition, PaperPositionUpdate, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api_decision::{evaluate_day, store_error};
use crate::api_stocks::normalize_code;
use crate::clock::{format_iso_utc, now_epoch};
use crate::decision::{RuleDecision, PARAM_VERSION, RULE_VERSION};
use crate::paper::{summarize, PAPER_BOUNDARY, PAPER_DISCLAIMER};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/paper", get(portfolio))
        .route("/api/decision/paper/positions", post(create))
        .route(
            "/api/decision/paper/positions/{id}",
            put(update).delete(remove),
        )
}

#[derive(Debug, Deserialize)]
struct PaperQuery {
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PositionRequest {
    #[serde(default)]
    trade_date: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    weight_pct: Option<f64>,
    #[serde(default)]
    note: Option<String>,
}

struct PositionFields {
    code: String,
    name: String,
    theme: String,
    weight_pct: f64,
    note: String,
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn position_not_found(id: i64) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "paper_position_not_found",
        format!("纸面仓位 #{id} 不存在"),
    )
    .with_hint("请刷新纸面组合列表后重试")
}

fn position_exists() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "paper_position_exists",
        "该交易日已存在相同证券代码的纸面仓位",
    )
    .with_hint("请直接编辑已有仓位，或更换证券代码")
}

fn limited_text(raw: Option<&str>, field: &str, max_chars: usize) -> Result<String, ApiError> {
    let trimmed = raw.map(str::trim).unwrap_or_default();
    if trimmed.chars().count() > max_chars {
        return Err(ApiError::bad_request(format!(
            "{field} 不能超过 {max_chars} 个字符"
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_fields(request: &PositionRequest) -> Result<PositionFields, ApiError> {
    let raw_code = request
        .code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::bad_request("code 不能为空"))?;
    let code = normalize_code(raw_code)
        .ok_or_else(|| ApiError::bad_request(format!("无法识别的证券代码：{raw_code}")))?;
    let name = limited_text(request.name.as_deref(), "name", 64)?;
    let theme = limited_text(request.theme.as_deref(), "theme", 64)?;
    let note = limited_text(request.note.as_deref(), "note", 500)?;
    let raw_weight = request
        .weight_pct
        .ok_or_else(|| ApiError::bad_request("weight_pct 不能为空"))?;
    if !raw_weight.is_finite() {
        return Err(ApiError::bad_request("weight_pct 必须为有限数值"));
    }
    let weight_pct = round2(raw_weight);
    if weight_pct <= 0.0 || weight_pct > 100.0 {
        return Err(ApiError::bad_request(
            "weight_pct 必须在 0–100 之间且大于 0",
        ));
    }
    Ok(PositionFields {
        code,
        name,
        theme,
        weight_pct,
        note,
    })
}

fn check_total_weight(
    positions: &[PaperPosition],
    exclude_id: Option<i64>,
    added_weight: f64,
) -> Result<(), ApiError> {
    let total: f64 = positions
        .iter()
        .filter(|position| Some(position.id) != exclude_id)
        .map(|position| position.weight_pct)
        .sum::<f64>()
        + added_weight;
    if total > 100.0 + 0.0001 {
        return Err(ApiError::bad_request(format!(
            "纸面组合总权重不能超过 100%（当前合计 {}%）",
            round2(total)
        ))
        .with_hint("可超过规则 cap 保存并显示超限提醒，但总权重不能超过 100%"));
    }
    Ok(())
}

fn decision_context(decision: &RuleDecision) -> Value {
    json!({
        "trade_date": decision.trade_date,
        "data_status": decision.data_status,
        "phase": {
            "code": decision.phase.code,
            "label": decision.phase.label,
            "status": decision.phase.status,
            "band": decision.phase.band,
            "band_label": decision.phase.band_label,
            "cap_pct": decision.phase.cap_pct,
        },
        "direction": {
            "code": decision.direction.code,
            "label": decision.direction.label,
        },
        "position": {
            "code": decision.position.code,
            "label": decision.position.label,
        },
        "quadrant": {
            "code": decision.quadrant.code,
            "label": decision.quadrant.label,
        },
        "veto": {
            "tier": decision.veto.tier,
            "label": decision.veto.label,
            "reason": decision.veto.reason,
        },
        "action": {
            "allowed": decision.action.allowed,
            "forbidden": decision.action.forbidden,
            "flow": decision.action.flow,
            "flow_label": decision.action.flow_label,
            "status": decision.action.status,
            "cap_pct": decision.action.cap_pct,
        },
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "decision_digest": decision.decision_digest,
    })
}

fn portfolio_payload(store: &Store, raw_date: Option<&str>) -> Result<Value, ApiError> {
    let day = evaluate_day(store, raw_date)?;
    let decision = day.decision;
    let positions = store
        .list_paper_positions(&decision.trade_date)
        .map_err(store_error)?;
    let summary = summarize(&decision, &positions);
    Ok(json!({
        "trade_date": decision.trade_date,
        "positions": positions,
        "summary": summary,
        "decision_context": decision_context(&decision),
        "policy": {
            "paper_only": true,
            "affects_rules": false,
            "external_model": false,
            "orders": false,
            "boundary": PAPER_BOUNDARY,
        },
        "disclaimer": PAPER_DISCLAIMER,
    }))
}

async fn portfolio(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<PaperQuery>,
) -> Response {
    let store = state.store_handle();
    let raw_date = query.date;
    match tokio::task::spawn_blocking(move || portfolio_payload(&store, raw_date.as_deref())).await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn create(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<PositionRequest>,
) -> Response {
    let fields = match validate_fields(&request) {
        Ok(fields) => fields,
        Err(error) => return error.into_response(),
    };
    let raw_date = match request
        .trade_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => value.to_owned(),
        None => return ApiError::bad_request("trade_date 不能为空").into_response(),
    };
    let now = format_iso_utc(now_epoch());
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || -> Result<PaperPosition, ApiError> {
        let day = evaluate_day(&store, Some(&raw_date))?;
        let trade_date = day.decision.trade_date;
        let existing = store
            .list_paper_positions(&trade_date)
            .map_err(store_error)?;
        check_total_weight(&existing, None, fields.weight_pct)?;
        if existing.iter().any(|position| position.code == fields.code) {
            return Err(position_exists());
        }
        let new_position = NewPaperPosition {
            trade_date: trade_date.clone(),
            code: fields.code,
            name: fields.name,
            theme: fields.theme,
            weight_pct: fields.weight_pct,
            note: fields.note,
            created_at: now.clone(),
            updated_at: now,
        };
        let Some(id) = store
            .insert_paper_position(&new_position)
            .map_err(store_error)?
        else {
            return Err(position_exists());
        };
        store
            .get_paper_position(id)
            .map_err(store_error)?
            .ok_or_else(|| ApiError::internal("纸面仓位写入后未找到"))
    })
    .await;

    match result {
        Ok(Ok(position)) => {
            audit(
                &state,
                &require_actor(),
                "decision.paper.position.create",
                &format!("decision_paper_positions/{}", position.id),
                json!({
                    "position_id": position.id,
                    "trade_date": position.trade_date,
                    "code": position.code,
                    "weight_pct": position.weight_pct,
                }),
                None,
            );
            (StatusCode::CREATED, Json(json!({ "position": position }))).into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn update(
    State(state): State<Arc<ConsoleState>>,
    Path(id): Path<i64>,
    Json(request): Json<PositionRequest>,
) -> Response {
    let fields = match validate_fields(&request) {
        Ok(fields) => fields,
        Err(error) => return error.into_response(),
    };
    let now = format_iso_utc(now_epoch());
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || -> Result<PaperPosition, ApiError> {
        let existing = store
            .get_paper_position(id)
            .map_err(store_error)?
            .ok_or_else(|| position_not_found(id))?;
        let positions = store
            .list_paper_positions(&existing.trade_date)
            .map_err(store_error)?;
        check_total_weight(&positions, Some(id), fields.weight_pct)?;
        if positions
            .iter()
            .any(|position| position.id != id && position.code == fields.code)
        {
            return Err(position_exists());
        }
        let update = PaperPositionUpdate {
            id,
            trade_date: existing.trade_date,
            code: fields.code,
            name: fields.name,
            theme: fields.theme,
            weight_pct: fields.weight_pct,
            note: fields.note,
            updated_at: now,
        };
        if !store.update_paper_position(&update).map_err(store_error)? {
            return Err(position_exists());
        }
        store
            .get_paper_position(id)
            .map_err(store_error)?
            .ok_or_else(|| position_not_found(id))
    })
    .await;

    match result {
        Ok(Ok(position)) => {
            audit(
                &state,
                &require_actor(),
                "decision.paper.position.update",
                &format!("decision_paper_positions/{}", position.id),
                json!({
                    "position_id": position.id,
                    "trade_date": position.trade_date,
                    "code": position.code,
                    "weight_pct": position.weight_pct,
                }),
                None,
            );
            Json(json!({ "position": position })).into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn remove(State(state): State<Arc<ConsoleState>>, Path(id): Path<i64>) -> Response {
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        if !store.delete_paper_position(id).map_err(store_error)? {
            return Err(position_not_found(id));
        }
        Ok(())
    })
    .await;
    match result {
        Ok(Ok(())) => {
            audit(
                &state,
                &require_actor(),
                "decision.paper.position.delete",
                &format!("decision_paper_positions/{id}"),
                json!({ "position_id": id }),
                None,
            );
            Json(json!({ "id": id, "deleted": true })).into_response()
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
    use etdx_store::{MarketDailyFact, Store};
    use serde_json::json;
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
            max_ladder_height: Some(4),
            big_loss_count: Some(40),
            heat_synthetic: Some(65.0),
            turnover_wan_yi: Some(1.8),
            index_pct: Some(0.6),
            data_version: "v-paper-api-test".to_owned(),
            source_run_ids: Some("1".to_owned()),
            available_at: format!("{date}T07:00:00.000Z"),
            captured_at: format!("{date}T07:01:00.000Z"),
        }
    }

    fn state_with_facts() -> Arc<ConsoleState> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        store
            .upsert_market_daily_fact(&fact("2026-04-02", 60))
            .unwrap();
        crate::server::test_console_state(store)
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
        if method != "GET" {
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
    async fn paper_portfolio_crud_validates_and_compares_to_rule_cap() {
        let state = state_with_facts();
        let (status, empty) = request_json(
            state.clone(),
            "GET",
            "/api/decision/paper?date=2026-04-02",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{empty}");
        assert_eq!(empty["positions"], json!([]));
        assert_eq!(empty["summary"]["status"], "empty");
        assert_eq!(empty["summary"]["rule_cap_pct"], 30.0);
        assert_eq!(empty["decision_context"]["phase"]["code"], "REPAIR");
        assert_eq!(empty["decision_context"]["action"]["cap_pct"], 3.0);
        assert_eq!(empty["policy"]["paper_only"], true);
        assert_eq!(empty["policy"]["orders"], false);

        let (status, first) = request_json(
            state.clone(),
            "POST",
            "/api/decision/paper/positions",
            Some(json!({
                "trade_date": "2026-04-02",
                "code": "600519",
                "name": "贵州茅台",
                "theme": "白酒",
                "weight_pct": 20,
                "note": "纸面观察"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{first}");
        let first_id = first["position"]["id"].as_i64().unwrap();
        assert_eq!(first["position"]["code"], "sh600519");
        assert_eq!(first["position"]["weight_pct"], 20.0);

        let (status, second) = request_json(
            state.clone(),
            "POST",
            "/api/decision/paper/positions",
            Some(json!({
                "trade_date": "2026-04-02",
                "code": "000001",
                "weight_pct": 15
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{second}");
        let second_id = second["position"]["id"].as_i64().unwrap();
        assert_eq!(second["position"]["code"], "sz000001");

        let (status, over) = request_json(
            state.clone(),
            "GET",
            "/api/decision/paper?date=2026-04-02",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{over}");
        assert_eq!(over["summary"]["status"], "over_cap");
        assert_eq!(over["summary"]["total_weight_pct"], 35.0);
        assert_eq!(over["summary"]["over_by_pct"], 5.0);
        assert_eq!(over["summary"]["checks"][0]["code"], "over_cap");

        let (status, duplicate) = request_json(
            state.clone(),
            "POST",
            "/api/decision/paper/positions",
            Some(json!({
                "trade_date": "2026-04-02",
                "code": "600519",
                "weight_pct": 1
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{duplicate}");
        assert_eq!(duplicate["error"]["code"], "paper_position_exists");

        for payload in [
            json!({"trade_date": "2026-04-02", "code": "贵州茅台", "weight_pct": 1}),
            json!({"trade_date": "2026-04-02", "code": "600000", "weight_pct": 0}),
            json!({"trade_date": "2026-04-02", "code": "600000", "weight_pct": 101}),
            json!({"trade_date": "2026-04-02", "code": "600000", "weight_pct": 86}),
            json!({"code": "600000", "weight_pct": 1}),
        ] {
            let (status, bad) = request_json(
                state.clone(),
                "POST",
                "/api/decision/paper/positions",
                Some(payload),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
            assert_eq!(bad["error"]["code"], "invalid_request");
        }

        let (status, updated) = request_json(
            state.clone(),
            "PUT",
            &format!("/api/decision/paper/positions/{second_id}"),
            Some(json!({
                "code": "000001",
                "name": "平安银行",
                "weight_pct": 10,
                "note": "下调到 cap 内"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["position"]["weight_pct"], 10.0);
        let (status, within) = request_json(
            state.clone(),
            "GET",
            "/api/decision/paper?date=2026-04-02",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{within}");
        assert_eq!(within["summary"]["status"], "within_cap");

        let (status, conflict) = request_json(
            state.clone(),
            "PUT",
            &format!("/api/decision/paper/positions/{second_id}"),
            Some(json!({"code": "600519", "weight_pct": 10})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
        assert_eq!(conflict["error"]["code"], "paper_position_exists");

        let (status, removed) = request_json(
            state.clone(),
            "DELETE",
            &format!("/api/decision/paper/positions/{second_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{removed}");
        assert_eq!(removed["deleted"], true);
        let (status, missing) = request_json(
            state.clone(),
            "DELETE",
            &format!("/api/decision/paper/positions/{second_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
        assert_eq!(missing["error"]["code"], "paper_position_not_found");

        let mut paper_actions = Vec::new();
        for _ in 0..80 {
            let audit = state.store().recent_audit(20).unwrap();
            paper_actions = audit
                .iter()
                .filter(|entry| entry.action.starts_with("decision.paper.position."))
                .map(|entry| entry.action.clone())
                .collect();
            if paper_actions.len() >= 4 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(paper_actions.len(), 4);
        let _ = first_id;
    }

    #[tokio::test]
    async fn paper_portfolio_requires_market_facts_for_get_and_create() {
        let state = crate::server::test_console_state(Arc::new(Store::open_in_memory().unwrap()));
        let (status, body) = request_json(state.clone(), "GET", "/api/decision/paper", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "decision_no_data");

        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/paper/positions",
            Some(json!({
                "trade_date": "2026-04-02",
                "code": "600519",
                "weight_pct": 10
            })),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "decision_no_data");
    }
}
