//! P3 Phase B: read-only local decision alert endpoint.
//!
//! `GET /api/decision/alerts` derives rule events from one deterministic
//! decision. It does not store alerts, write audit records, call a model, or
//! create orders.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::alerts::{derive_alerts, severity_counts, ALERTS_BOUNDARY, ALERTS_DISCLAIMER};
use crate::api_decision::evaluate_day;
use crate::decision::{PARAM_VERSION, RULE_VERSION};
use crate::server::{ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/decision/alerts", get(alerts))
}

#[derive(Debug, Deserialize)]
struct AlertsQuery {
    date: Option<String>,
}

fn alerts_payload(store: &etdx_store::Store, raw_date: Option<&str>) -> Result<Value, ApiError> {
    let day = evaluate_day(store, raw_date)?;
    let decision = day.decision;
    let alerts = derive_alerts(&decision);
    let (critical, warning, info) = severity_counts(&alerts);
    Ok(json!({
        "trade_date": decision.trade_date,
        "alerts": alerts,
        "counts": {
            "critical": critical,
            "warning": warning,
            "info": info,
            "total": critical + warning + info,
        },
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "decision_digest": decision.decision_digest,
        "policy": {
            "read_only": true,
            "external_model": false,
            "orders": false,
            "delivery": "local_page_and_browser_notification",
            "boundary": ALERTS_BOUNDARY,
        },
        "disclaimer": ALERTS_DISCLAIMER,
    }))
}

async fn alerts(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<AlertsQuery>,
) -> Response {
    let store = state.store_handle();
    let raw_date = query.date;
    match tokio::task::spawn_blocking(move || alerts_payload(&store, raw_date.as_deref())).await {
        Ok(Ok(value)) => Json(value).into_response(),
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
    use tower::ServiceExt;

    use super::*;

    fn fact(date: &str) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(60),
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
            data_version: "v-alert-api-test".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00.000Z"),
            captured_at: format!("{date}T07:01:00.000Z"),
        }
    }

    async fn request_json(state: Arc<ConsoleState>, uri: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method("GET")
            .uri(uri)
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn alerts_are_derived_from_the_decision_without_writes() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.upsert_market_daily_fact(&fact("2026-04-02")).unwrap();
        let state = crate::server::test_console_state(store);

        let (status, body) =
            request_json(state.clone(), "/api/decision/alerts?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["trade_date"], "2026-04-02");
        assert!(body["decision_digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:"));
        assert_eq!(body["policy"]["read_only"], true);
        assert_eq!(body["policy"]["external_model"], false);
        assert_eq!(body["policy"]["orders"], false);
        assert!(body["disclaimer"]
            .as_str()
            .unwrap()
            .contains("不调用外部模型"));
        let alerts = body["alerts"].as_array().unwrap();
        assert!(!alerts.is_empty());
        let total = body["counts"]["total"].as_u64().unwrap();
        assert_eq!(total as usize, alerts.len());
        let critical = body["counts"]["critical"].as_u64().unwrap();
        let warning = body["counts"]["warning"].as_u64().unwrap();
        let info = body["counts"]["info"].as_u64().unwrap();
        assert_eq!(critical + warning + info, total);
        assert!(alerts.iter().any(|alert| alert["code"] == "gate_skipped"));
        assert!(alerts.iter().all(|alert| alert["severity"] == "critical"
            || alert["severity"] == "warning"
            || alert["severity"] == "info"));

        let (status, latest) = request_json(state.clone(), "/api/decision/alerts").await;
        assert_eq!(status, StatusCode::OK, "{latest}");
        assert_eq!(latest["trade_date"], "2026-04-02");

        let (status, invalid) = request_json(state.clone(), "/api/decision/alerts?date=bad").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
        assert_eq!(invalid["error"]["code"], "invalid_request");

        assert!(state.store().recent_audit(10).unwrap().is_empty());
    }

    #[tokio::test]
    async fn alerts_require_market_facts() {
        let state = crate::server::test_console_state(Arc::new(Store::open_in_memory().unwrap()));
        let (status, body) = request_json(state, "/api/decision/alerts").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "decision_no_data");
    }
}
