//! P3 Phase A: read-only local Q&A endpoint.
//!
//! The endpoint is POST only because the question travels in a JSON body; it
//! performs no writes, has no model path and never creates orders.

use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

use crate::llm::{LlmConfig, LlmError, PROVIDER as EXTERNAL_PROVIDER};
use crate::qa;
use crate::server::{ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/decision/ask", post(ask))
}

#[derive(Debug, Deserialize)]
struct AskRequest {
    #[serde(default)]
    question: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    include_news: bool,
    #[serde(default)]
    include_market: bool,
    #[serde(default)]
    include_sectors: bool,
    #[serde(default)]
    include_stock: bool,
    #[serde(default)]
    stock_codes: Vec<String>,
}

async fn ask(State(state): State<Arc<ConsoleState>>, Json(request): Json<AskRequest>) -> Response {
    let store = state.store_handle();
    let question = request.question.unwrap_or_default();
    let default_date = request.date;
    let include_news = request.include_news;
    let include_market = request.include_market;
    let include_sectors = request.include_sectors;
    let include_stock = request.include_stock;
    let stock_codes = request.stock_codes;
    let provider = request
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("local");
    match provider {
        "local" | "local_explainer" | "local_deterministic" => {
            if include_news || include_market || include_sectors || include_stock {
                return LlmError::ContextRequiresExternal
                    .into_api_error()
                    .into_response();
            }
            match tokio::task::spawn_blocking(move || {
                qa::ask_with_stock(&store, &question, default_date.as_deref(), &stock_codes)
            })
            .await
            {
                Ok(Ok(value)) => Json(value).into_response(),
                Ok(Err(error)) => error.into_response(),
                Err(error) => ApiError::internal(error.to_string()).into_response(),
            }
        }
        EXTERNAL_PROVIDER | "llm" => {
            let service = state.llm().clone();
            let call_state = Arc::clone(&state);
            match tokio::task::spawn_blocking(move || {
                let config = LlmConfig::from_store(&store);
                qa::ask_with_llm(
                    &store,
                    &question,
                    default_date.as_deref(),
                    include_news,
                    include_market,
                    include_sectors,
                    include_stock,
                    &stock_codes,
                    call_state.market_cache(),
                    &config,
                    &service,
                )
            })
            .await
            {
                Ok(Ok(value)) => Json(value).into_response(),
                Ok(Err(error)) => error.into_response(),
                Err(error) => ApiError::internal(error.to_string()).into_response(),
            }
        }
        other => ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "qa_provider_unavailable",
            format!("问答 provider 未启用：{other}"),
        )
        .with_hint("支持 local（本地固定意图）与 openai_compatible（需在设置中启用并配置模型）")
        .into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx_store::{MarketDailyFact, Store};
    use serde_json::{json, Value};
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
            data_version: "v-qa-test".to_owned(),
            source_run_ids: None,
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

    fn state_with_fact() -> Arc<ConsoleState> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.upsert_market_daily_fact(&fact("2026-04-02")).unwrap();
        crate::server::test_console_state(store)
    }

    #[tokio::test]
    async fn answer_intents_read_decision_and_rule_catalog_without_writes() {
        let state = state_with_fact();
        let questions = [
            (
                "2026-04-02 的决策结论是什么？",
                "decision",
                "允许动作",
                "gate:H-HEAT-01",
            ),
            ("为什么被否决？", "veto", "方向 Veto", "rule:R-E-04"),
            ("有哪些证据缺口？", "gaps", "证据缺口", "skipped:R-M-04"),
            ("硬门状态如何？", "gates", "硬门", "gate:R-M-04"),
            ("R-M-04 是什么？", "rule", "指数走弱锁", "gate:R-M-04"),
        ];
        for (question, intent, fragment, citation) in questions {
            let (status, body) = request_json(
                state.clone(),
                "POST",
                "/api/decision/ask",
                Some(json!({"question": question, "date": "2026-04-02"})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{question}: {body}");
            assert_eq!(body["intent"], intent, "{question}");
            assert!(
                body["answer"].as_str().unwrap().contains(fragment),
                "{body}"
            );
            assert_eq!(body["trade_date"], "2026-04-02", "{question}");
            assert!(body["citations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item == citation));
            assert_eq!(body["policy"]["read_only"], true);
            assert_eq!(body["policy"]["external_model"], false);
            assert_eq!(body["policy"]["orders"], false);
            assert!(body["decision_digest"]
                .as_str()
                .unwrap()
                .starts_with("sha256:"));
            assert!(body["disclaimer"]
                .as_str()
                .unwrap()
                .contains("不调用外部模型"));
        }
        assert!(state.store().recent_audit(10).unwrap().is_empty());

        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/ask",
            Some(json!({"question": "帮我写一首诗"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["intent"], "unsupported");
        assert_eq!(body["citations"], json!([]));
        assert_eq!(body["trade_date"], Value::Null);
        assert!(body["answer"].as_str().unwrap().contains("不会猜测答案"));
    }

    #[tokio::test]
    async fn rule_question_falls_back_to_catalog_when_no_decision_data_exists() {
        let state = crate::server::test_console_state(Arc::new(Store::open_in_memory().unwrap()));
        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/ask",
            Some(json!({"question": "R-E-04 是什么？"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["intent"], "rule");
        assert_eq!(body["trade_date"], Value::Null);
        assert!(body["answer"].as_str().unwrap().contains("D38"));
        assert!(body["answer"]
            .as_str()
            .unwrap()
            .contains("未读取到决策状态"));
    }

    #[tokio::test]
    async fn question_and_date_inputs_are_validated() {
        let state = state_with_fact();
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/ask",
            Some(json!({"question": "   "})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/ask",
            Some(json!({"question": "2026-13-40 的决策"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/ask",
            Some(json!({"question": "今天决策是什么", "date": "bad-date"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        let long = "决".repeat(qa::QUESTION_MAX_CHARS + 1);
        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/ask",
            Some(json!({"question": long})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    #[tokio::test]
    async fn context_flags_require_external_provider() {
        let state = state_with_fact();
        for body in [
            json!({"question": "2026-04-02 的决策结论是什么？", "include_news": true}),
            json!({"question": "2026-04-02 的决策结论是什么？", "include_market": true}),
            json!({"question": "2026-04-02 的板块情况如何？", "include_sectors": true}),
            json!({"question": "000034 的财务如何？", "include_stock": true}),
        ] {
            let (status, response) =
                request_json(state.clone(), "POST", "/api/decision/ask", Some(body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
            assert_eq!(response["error"]["code"], "llm_context_requires_external");
        }
    }

    #[tokio::test]
    async fn local_stock_question_reads_only_local_facts_with_provenance() {
        let state = state_with_fact();
        state
            .store()
            .upsert_stock_profile(&etdx_store::StockProfileRow {
                code: "sz000034".to_owned(),
                name: Some("神州数码".to_owned()),
                market: Some("sz".to_owned()),
                industry_code: Some(1),
                industry_name: Some("软件服务".to_owned()),
                province_code: Some(18),
                ipo_date: Some("1994-05-09".to_owned()),
                total_shares: Some(660_000_000.0),
                float_shares: Some(660_000_000.0),
                shareholders: Some(42_000),
                stock_type: Some("A股".to_owned()),
                themes_json: Some("[]".to_owned()),
                source: "f10.company_profile:8".to_owned(),
                fetched_at: "2026-04-02T02:00:00.000Z".to_owned(),
                run_id: Some(5),
            })
            .unwrap();
        // Plain fixed-intent questions with a stock code stay local even without include_stock.
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/ask",
            Some(json!({
                "question": "000034 的公司财务情况如何？",
                "date": "2026-04-02"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["intent"], "stock");
        assert_eq!(body["provider"], "local_deterministic");
        assert_eq!(body["policy"]["external_model"], false);
        assert_eq!(body["policy"]["read_only"], true);
        assert_eq!(body["citations"], json!(["stock:sz000034:profile:latest"]));
        assert!(body["answer"]
            .as_str()
            .unwrap()
            .contains("f10.company_profile:8"));
        assert!(body["answer"].as_str().unwrap().contains("缺失"));
        assert!(state.store().recent_audit(10).unwrap().is_empty());

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/ask",
            Some(json!({
                "question": "000034 的北向持股如何？",
                "date": "2026-04-01"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["intent"], "stock");
        assert_eq!(body["citations"], json!([]));
        assert!(body["answer"].as_str().unwrap().contains("不补值"));
        assert!(state.store().recent_audit(10).unwrap().is_empty());
    }
}
