//! P2 Phase B: local deterministic post-close / pre-open briefs.
//!
//! Briefs only restate rule output and evidence gaps. They are append-only,
//! deduplicated by kind/date/versions, and can be created manually or by the
//! local scheduler (settings `decision.brief.*`). No model or order path exists.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::{DecisionBrief, NewDecisionBrief, Store};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api_decision::{evaluate_day, store_error, valid_date};
use crate::api_market::MarketCache;
use crate::briefs::{
    draft, draft_with_llm, BriefDraft, BriefKind, BRIEF_DISCLAIMER, BRIEF_EXTERNAL_DISCLAIMER,
    BRIEF_SOURCE,
};
use crate::clock::{format_iso_utc, now_epoch, shanghai_date};
use crate::decision::{PARAM_VERSION, RULE_VERSION};
use crate::llm::{LlmConfig, LlmService, PROVIDER as EXTERNAL_PROVIDER};
use crate::llm_context::{build_context, ContextPack, ContextRequest};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

const DEFAULT_LIST_LIMIT: usize = 20;
const MAX_LIST_LIMIT: usize = 50;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/briefs", get(list).post(create))
        .route("/api/decision/briefs/{id}", get(detail))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    kind: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct CreateRequest {
    #[serde(default)]
    kind: Option<String>,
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

pub(crate) struct BriefCreation {
    pub brief: DecisionBrief,
    pub created: bool,
    pub fallback: bool,
}

fn brief_not_found(id: i64) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "decision_brief_not_found",
        format!("简报 #{id} 不存在"),
    )
    .with_hint("请从简报列表选择已有记录，或重新生成盘后/盘前简报")
}

fn configured_provider(store: &Store) -> &'static str {
    match store
        .get_setting("decision.brief.provider")
        .ok()
        .flatten()
        .as_deref()
        .map(str::trim)
    {
        Some(EXTERNAL_PROVIDER) | Some("llm") => EXTERNAL_PROVIDER,
        _ => BRIEF_SOURCE,
    }
}

fn parse_provider(raw: Option<&str>, store: &Store) -> Result<&'static str, ApiError> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(configured_provider(store)),
        Some(BRIEF_SOURCE) => Ok(BRIEF_SOURCE),
        Some(EXTERNAL_PROVIDER) | Some("llm") => Ok(EXTERNAL_PROVIDER),
        Some(other) => Err(ApiError::bad_request(format!(
            "简报 provider 必须为 local_deterministic 或 openai_compatible（收到 {other}）"
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
fn persist_brief(
    store: &Store,
    kind: BriefKind,
    brief_date: &str,
    decision: &crate::decision::RuleDecision,
    now: &str,
    provider: &str,
    draft: &BriefDraft,
    citations: &[String],
    fallback: bool,
) -> Result<BriefCreation, ApiError> {
    let external = provider == EXTERNAL_PROVIDER;
    let inserted = NewDecisionBrief {
        kind: kind.as_str().to_owned(),
        brief_date: brief_date.to_owned(),
        decision_trade_date: decision.trade_date.clone(),
        rule_version: RULE_VERSION.to_owned(),
        param_version: PARAM_VERSION.to_owned(),
        title: draft.title.clone(),
        body: draft.body.clone(),
        disclaimer: if external {
            BRIEF_EXTERNAL_DISCLAIMER.to_owned()
        } else {
            BRIEF_DISCLAIMER.to_owned()
        },
        source: provider.to_owned(),
        provider: provider.to_owned(),
        citations_json: serde_json::to_string(citations)
            .map_err(|error| ApiError::internal(format!("简报引用序列化失败：{error}")))?,
        created_at: now.to_owned(),
    };
    let (id, created) = store
        .insert_decision_brief(&inserted)
        .map_err(store_error)?;
    let brief = store
        .get_decision_brief(id)
        .map_err(store_error)?
        .ok_or_else(|| ApiError::internal("简报写入后未找到"))?;
    Ok(BriefCreation {
        brief,
        created,
        fallback,
    })
}

#[allow(clippy::too_many_arguments)]
fn generate_on_demand(
    store: &Store,
    service: &LlmService,
    market_cache: &MarketCache,
    kind: BriefKind,
    target_date: Option<&str>,
    today: &str,
    now: &str,
    provider: &str,
    include_news: bool,
    include_market: bool,
    include_sectors: bool,
    include_stock: bool,
    stock_codes: &[String],
) -> Result<BriefCreation, ApiError> {
    if provider != EXTERNAL_PROVIDER
        && (include_news || include_market || include_sectors || include_stock)
    {
        return Err(crate::llm::LlmError::ContextRequiresExternal.into_api_error());
    }
    let evaluated = evaluate_day(store, target_date)?;
    let decision = evaluated.decision;
    let brief_date = match kind {
        BriefKind::PostClose => decision.trade_date.clone(),
        BriefKind::PreOpen => today.to_owned(),
    };
    let (draft, citations) = if provider == EXTERNAL_PROVIDER {
        let config = LlmConfig::from_store(store);
        config.readiness().map_err(|error| error.into_api_error())?;
        let context = build_context(
            store,
            market_cache,
            &decision.trade_date,
            &config,
            &ContextRequest {
                include_news,
                include_market,
                include_sectors,
                include_stock,
                stock_codes: stock_codes.to_vec(),
            },
        )
        .map_err(|error| error.into_api_error())?;
        draft_with_llm(
            kind,
            &brief_date,
            &decision,
            store,
            &config,
            service,
            &context,
        )
        .map_err(|error| error.into_api_error())?
    } else {
        (draft(kind, &brief_date, &decision), Vec::new())
    };
    persist_brief(
        store,
        kind,
        &brief_date,
        &decision,
        now,
        provider,
        &draft,
        &citations,
        false,
    )
}

/// Scheduler entry: post-close only when today's fact is present; pre-open
/// uses the latest available fact as the base trade date. External provider
/// failures always fall back to the local deterministic draft.
pub(crate) fn generate_scheduled_brief(
    store: &Store,
    service: &LlmService,
    kind: BriefKind,
    today: &str,
    now: &str,
) -> Result<Option<BriefCreation>, ApiError> {
    let evaluated = evaluate_day(store, None)?;
    let decision = evaluated.decision;
    if kind == BriefKind::PostClose && decision.trade_date != today {
        return Ok(None);
    }
    let brief_date = today;
    let provider = configured_provider(store);
    if provider == EXTERNAL_PROVIDER {
        let config = LlmConfig::from_store(store);
        if config.readiness().is_ok() {
            if let Ok((draft, citations)) = draft_with_llm(
                kind,
                brief_date,
                &decision,
                store,
                &config,
                service,
                &ContextPack::default(),
            ) {
                return Ok(Some(persist_brief(
                    store,
                    kind,
                    brief_date,
                    &decision,
                    now,
                    EXTERNAL_PROVIDER,
                    &draft,
                    &citations,
                    false,
                )?));
            }
        }
        let draft = draft(kind, brief_date, &decision);
        return Ok(Some(persist_brief(
            store,
            kind,
            brief_date,
            &decision,
            now,
            BRIEF_SOURCE,
            &draft,
            &[],
            true,
        )?));
    }
    let draft = draft(kind, brief_date, &decision);
    Ok(Some(persist_brief(
        store,
        kind,
        brief_date,
        &decision,
        now,
        BRIEF_SOURCE,
        &draft,
        &[],
        false,
    )?))
}

fn list_payload(store: &Store, query: &ListQuery) -> Result<Value, ApiError> {
    let limit = query.limit.unwrap_or(DEFAULT_LIST_LIMIT);
    if !(1..=MAX_LIST_LIMIT).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit 必须在 1..={MAX_LIST_LIMIT} 之间"
        )));
    }
    let kind = match query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => {
            let parsed = BriefKind::parse(raw)
                .ok_or_else(|| ApiError::bad_request("kind 必须为 post_close 或 pre_open"))?;
            Some(parsed.as_str().to_owned())
        }
        None => None,
    };
    let rows = store
        .list_decision_briefs(kind.as_deref(), limit)
        .map_err(store_error)?;
    let total = rows.len();
    let any_external = rows.iter().any(|brief| brief.provider != BRIEF_SOURCE);
    let any_local = rows.iter().any(|brief| brief.provider == BRIEF_SOURCE);
    let provider = if any_external && any_local {
        "mixed"
    } else if any_external {
        EXTERNAL_PROVIDER
    } else {
        BRIEF_SOURCE
    };
    Ok(json!({
        "items": rows,
        "total": total,
        "limit": limit,
        "kind": kind,
        "source": provider,
        "provider": provider,
        "external_model": any_external,
    }))
}

fn detail_payload(store: &Store, id: i64) -> Result<Value, ApiError> {
    let brief = store
        .get_decision_brief(id)
        .map_err(store_error)?
        .ok_or_else(|| brief_not_found(id))?;
    Ok(json!({ "brief": brief }))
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
    match tokio::task::spawn_blocking(move || detail_payload(&store, id)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn create(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<CreateRequest>,
) -> Response {
    let kind_raw = request.kind.as_deref().unwrap_or_default().trim();
    let Some(kind) = BriefKind::parse(kind_raw) else {
        return ApiError::bad_request("kind 必须为 post_close 或 pre_open").into_response();
    };
    let date = match request
        .date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(valid_date)
        .transpose()
    {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let now = now_epoch();
    let today = shanghai_date(now);
    let now_iso = format_iso_utc(now);
    let store = state.store_handle();
    let service = state.llm().clone();
    let call_state = Arc::clone(&state);
    let provider = match parse_provider(request.provider.as_deref(), &store) {
        Ok(provider) => provider,
        Err(error) => return error.into_response(),
    };
    let include_news = request.include_news;
    let include_market = request.include_market;
    let include_sectors = request.include_sectors;
    let include_stock = request.include_stock;
    let stock_codes = request.stock_codes;
    match tokio::task::spawn_blocking(move || {
        generate_on_demand(
            &store,
            &service,
            call_state.market_cache(),
            kind,
            date.as_deref(),
            &today,
            &now_iso,
            provider,
            include_news,
            include_market,
            include_sectors,
            include_stock,
            &stock_codes,
        )
    })
    .await
    {
        Ok(Ok(creation)) => {
            if creation.created {
                let brief_id = creation.brief.id;
                let target = format!("decision_briefs/{brief_id}");
                audit(
                    &state,
                    &require_actor(),
                    "decision.brief.create",
                    &target,
                    json!({
                        "brief_id": brief_id,
                        "kind": creation.brief.kind,
                        "brief_date": creation.brief.brief_date,
                        "decision_trade_date": creation.brief.decision_trade_date,
                        "provider": creation.brief.provider,
                        "fallback": creation.fallback,
                        "trigger": "manual",
                    }),
                    None,
                );
            }
            let payload = json!({
                "brief": creation.brief,
                "reused": !creation.created,
                "fallback": creation.fallback,
            });
            let status = if creation.created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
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
            data_version: "v-brief-test".to_owned(),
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

    #[tokio::test]
    async fn manual_briefs_are_deterministic_and_deduplicated() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.upsert_market_daily_fact(&fact("2026-04-02")).unwrap();
        let state = crate::server::test_console_state(store);
        let (status, created) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "post_close", "date": "2026-04-02"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["reused"], false);
        assert_eq!(created["brief"]["kind"], "post_close");
        assert_eq!(created["brief"]["brief_date"], "2026-04-02");
        assert_eq!(created["brief"]["source"], "local_deterministic");
        assert!(created["brief"]["body"]
            .as_str()
            .unwrap()
            .contains("【规则结论】"));
        let id = created["brief"]["id"].as_i64().unwrap();

        let (status, reused) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "post_close", "date": "2026-04-02"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{reused}");
        assert_eq!(reused["reused"], true);
        assert_eq!(reused["brief"]["id"], id);

        let (status, pre) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "pre_open", "date": "2026-04-02"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{pre}");
        assert_eq!(pre["brief"]["kind"], "pre_open");
        assert_eq!(pre["brief"]["decision_trade_date"], "2026-04-02");
        assert!(pre["brief"]["body"]
            .as_str()
            .unwrap()
            .contains("不预测集合竞价与开盘方向"));

        let (status, detail) = request_json(
            state.clone(),
            "GET",
            &format!("/api/decision/briefs/{id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(detail["brief"]["id"], id);

        let (status, listed) = request_json(
            state.clone(),
            "GET",
            "/api/decision/briefs?kind=post_close",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(listed["external_model"], false);

        let (status, missing) = request_json(state, "GET", "/api/decision/briefs/9999", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing["error"]["code"], "decision_brief_not_found");
    }

    #[tokio::test]
    async fn scheduled_external_brief_falls_back_to_local_when_not_configured() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.upsert_market_daily_fact(&fact("2026-04-02")).unwrap();
        store
            .set_setting("decision.brief.provider", "openai_compatible")
            .unwrap();
        let service = crate::llm::LlmService::new();
        let creation = generate_scheduled_brief(
            &store,
            &service,
            BriefKind::PostClose,
            "2026-04-02",
            "2026-04-02T08:00:00.000Z",
        )
        .unwrap()
        .unwrap();
        assert!(creation.created);
        assert!(creation.fallback);
        assert_eq!(creation.brief.provider, BRIEF_SOURCE);
        assert_eq!(creation.brief.source, BRIEF_SOURCE);
        assert!(creation.brief.citations.is_empty());
    }

    #[tokio::test]
    async fn brief_errors_and_validation_are_explicit() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store.clone());
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "unknown"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "post_close", "date": "2026-04-02"})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "decision_no_data");
        let (status, _) =
            request_json(state.clone(), "GET", "/api/decision/briefs?limit=0", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) =
            request_json(state.clone(), "GET", "/api/decision/briefs?kind=bad", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        store.upsert_market_daily_fact(&fact("2026-04-02")).unwrap();
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "post_close", "date": "2026-04-02", "include_news": true})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_context_requires_external");
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({
                "kind": "post_close",
                "date": "2026-04-02",
                "include_sectors": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_context_requires_external");
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/briefs",
            Some(json!({
                "kind": "post_close",
                "date": "2026-04-02",
                "include_stock": true,
                "stock_codes": ["000034"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_context_requires_external");
        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/briefs",
            Some(json!({"kind": "post_close", "date": "bad-date"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_request");
    }
}
