//! P1 Phase A: append-only research/explanation runs.
//!
//! The only provider currently enabled is `local_explainer`, a deterministic
//! offline explainer. It reads the same rule decision as `/api/decision/day`
//! and writes only to `research_*` tables. It never mutates facts, rules,
//! parameters or gates, and there is no execution/order route.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use etdx_store::{ResearchClaim, ResearchRun, Store};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agents::{draft_team_with_llm, draft_team_with_llm_stream, TeamEvent, TEAM_ROLES};
use crate::api_decision::{evaluate_day, valid_date};
use crate::api_market::MarketCache;
use crate::clock::{format_iso_utc, now_epoch};
use crate::llm::{LlmConfig, LlmError, LlmService, PROVIDER as EXTERNAL_PROVIDER};
use crate::llm_context::{build_context, ContextRequest};
use crate::research::{
    build_bundle, build_bundle_with_provider, draft_from_response, explain_local_mode,
    explain_with_llm, research_plan, ResearchDraft, LOCAL_PROVIDER,
};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

const DEFAULT_LIST_LIMIT: usize = 20;
const MAX_LIST_LIMIT: usize = 50;
const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/research", get(list).post(create))
        .route("/api/decision/research/stream", post(stream_research))
        .route("/api/decision/research/compare", post(compare))
        .route("/api/decision/research/{id}", get(detail))
        .route("/api/decision/llm", get(llm_status))
        .route("/api/decision/llm/calls", get(llm_calls))
        .route("/api/decision/llm/test", post(test_connection))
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
    #[serde(default)]
    mode: Option<String>,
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

#[derive(Debug, Deserialize)]
struct CompareRequest {
    #[serde(default)]
    trade_date: Option<String>,
    #[serde(default)]
    mode: Option<String>,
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

#[derive(Debug, Deserialize)]
struct StreamResearchRequest {
    #[serde(default)]
    trade_date: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    mode: Option<String>,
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

fn parse_mode(raw: Option<&str>) -> Result<&'static str, ApiError> {
    match raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("explain")
    {
        "explain" => Ok("explain"),
        "digest" => Ok("digest"),
        "team" => Ok("team"),
        other => Err(ApiError::bad_request(format!(
            "mode 必须为 explain、digest 或 team（收到 {other}）"
        ))),
    }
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
    let any_external = runs.iter().any(|run| run.provider != LOCAL_PROVIDER);
    let any_local = runs.iter().any(|run| run.provider == LOCAL_PROVIDER);
    let provider = if any_external && any_local {
        "mixed"
    } else if any_external {
        EXTERNAL_PROVIDER
    } else {
        LOCAL_PROVIDER
    };
    Ok(json!({
        "items": items,
        "total": items.len(),
        "trade_date": trade_date,
        "limit": limit,
        "provider": provider,
        "external_model": any_external,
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
    let external_model = run.provider != LOCAL_PROVIDER;
    let boundary = if external_model {
        "append-only 研判层；外部模型只解释本地规则结果，输出经引用/政策校验，不改规则、参数、门控或事实，不下单"
    } else {
        "append-only 研判层；只读事实/规则结果，不改规则、参数、门控或事实，不下单"
    };
    Ok(json!({
        "run": run,
        "report": report,
        "claims": claim_items,
        "claim_counts": counts,
        "steps": steps,
        "tool_calls": tool_items,
        "reused": reused,
        "policy": {
            "provider": run.provider,
            "external_model": external_model,
            "boundary": boundary
        }
    }))
}

fn parse_provider(raw: Option<&str>) -> Result<&'static str, ApiError> {
    let provider = raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(LOCAL_PROVIDER);
    match provider {
        LOCAL_PROVIDER => Ok(LOCAL_PROVIDER),
        EXTERNAL_PROVIDER | "llm" => Ok(EXTERNAL_PROVIDER),
        other => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "research_provider_unavailable",
            format!("研判 provider 未启用：{other}"),
        )
        .with_hint(
            "支持 local_explainer（本地离线）与 openai_compatible（需在设置中启用并配置模型）",
        )),
    }
}

fn create_payload(
    store: &Store,
    service: &LlmService,
    market_cache: &MarketCache,
    request: &CreateRequest,
    now: &str,
) -> Result<(Value, bool), ApiError> {
    let provider = parse_provider(request.provider.as_deref())?;
    let mode = parse_mode(request.mode.as_deref())?;
    let context_request = ContextRequest {
        include_news: request.include_news,
        include_market: request.include_market,
        include_sectors: request.include_sectors,
        include_stock: request.include_stock,
        stock_codes: request.stock_codes.clone(),
    };
    if provider == LOCAL_PROVIDER && context_request.any() {
        return Err(LlmError::ContextRequiresExternal.into_api_error());
    }
    if provider == LOCAL_PROVIDER && mode == "team" {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "research_provider_unavailable",
            "mode=team 多角色研判需要外部模型 provider",
        )
        .with_hint("请传入 provider=openai_compatible，并在设置中启用并配置外部模型"));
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
    let draft = if provider == EXTERNAL_PROVIDER {
        let config = LlmConfig::from_store(store);
        config.readiness().map_err(|error| error.into_api_error())?;
        let context = build_context(
            store,
            market_cache,
            &evaluated.decision.trade_date,
            &config,
            &context_request,
        )
        .map_err(|error| error.into_api_error())?;
        if mode == "team" {
            draft_team_with_llm(
                &evaluated.decision,
                evaluated.index_bars,
                evaluated.evaluated_rows,
                evaluated.excluded_unavailable,
                &context,
                store,
                &config,
                service,
            )
        } else {
            explain_with_llm(
                &evaluated.decision,
                evaluated.index_bars,
                evaluated.evaluated_rows,
                evaluated.excluded_unavailable,
                mode,
                &context,
                store,
                &config,
                service,
            )
        }
        .map_err(|error| error.into_api_error())?
    } else {
        explain_local_mode(
            &evaluated.decision,
            evaluated.index_bars,
            evaluated.evaluated_rows,
            evaluated.excluded_unavailable,
            mode,
        )
    };
    let retry_key = idempotency_key.clone();
    let bundle = if provider == EXTERNAL_PROVIDER {
        build_bundle_with_provider(&evaluated.decision, &draft, provider, idempotency_key, now)
    } else {
        build_bundle(&evaluated.decision, &draft, idempotency_key, now)
    }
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

fn draft_payload(draft: &ResearchDraft, provider: &str) -> Value {
    let claims: Vec<Value> = draft
        .claims
        .iter()
        .map(|claim| {
            json!({
                "seq": claim.seq,
                "claim_type": claim.claim_type,
                "text": claim.text,
                "citations": claim.citations,
                "verdict": claim.verdict,
            })
        })
        .collect();
    let citations: BTreeSet<String> = draft
        .claims
        .iter()
        .filter(|claim| claim.verdict == "supported")
        .flat_map(|claim| claim.citations.iter().cloned())
        .collect();
    json!({
        "provider": provider,
        "title": draft.title,
        "summary": draft.summary,
        "body": draft.body,
        "claims": claims,
        "citations": citations.into_iter().collect::<Vec<_>>(),
        "claim_counts": {
            "total": draft.claims.len(),
            "supported": draft.supported_claims,
            "rejected": draft.rejected_claims,
        },
    })
}

struct StreamPrep {
    evaluated: crate::api_decision::EvaluatedDay,
    config: LlmConfig,
    context: crate::llm_context::ContextPack,
    plan: Option<crate::research::ResearchPlan>,
    trade_date: String,
    mode: &'static str,
}

/// Streaming external research preview. The SSE `delta` events are raw,
/// explicitly unvalidated model content for progress display only; the final
/// `done` event carries the same citation/policy-validated draft structure as
/// the non-streaming paths, and nothing is persisted.
async fn stream_research(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<StreamResearchRequest>,
) -> Response {
    let provider = match parse_provider(request.provider.as_deref()) {
        Ok(provider) => provider,
        Err(error) => return error.into_response(),
    };
    if provider != EXTERNAL_PROVIDER {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "流式预览仅支持外部模型 provider",
        )
        .with_hint("请传入 provider=openai_compatible，或在设置中启用外部模型后使用")
        .into_response();
    }
    let mode = match parse_mode(request.mode.as_deref()) {
        Ok(mode) => mode,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let prep_store = Arc::clone(&store);
    let service = state.llm().clone();
    let prep_state = Arc::clone(&state);
    let prep = match tokio::task::spawn_blocking(move || -> Result<StreamPrep, ApiError> {
        let config = LlmConfig::from_store(&prep_store);
        config.readiness().map_err(|error| error.into_api_error())?;
        let evaluated = evaluate_day(&prep_store, request.trade_date.as_deref())?;
        let context = build_context(
            &prep_store,
            prep_state.market_cache(),
            &evaluated.decision.trade_date,
            &config,
            &ContextRequest {
                include_news: request.include_news,
                include_market: request.include_market,
                include_sectors: request.include_sectors,
                include_stock: request.include_stock,
                stock_codes: request.stock_codes.clone(),
            },
        )
        .map_err(|error| error.into_api_error())?;
        let plan = if mode == "team" {
            None
        } else {
            Some(research_plan(
                &evaluated.decision,
                evaluated.index_bars,
                evaluated.evaluated_rows,
                evaluated.excluded_unavailable,
                mode,
                &context,
            ))
        };
        let trade_date = evaluated.decision.trade_date.clone();
        Ok(StreamPrep {
            evaluated,
            config,
            context,
            plan,
            trade_date,
            mode,
        })
    })
    .await
    {
        Ok(Ok(prep)) => prep,
        Ok(Err(error)) => return error.into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let mut meta = json!({
        "trade_date": prep.trade_date,
        "mode": prep.mode,
        "provider": EXTERNAL_PROVIDER,
        "model": prep.config.model,
        "prompt_version": crate::llm::PROMPT_VERSION,
        "policy": {
            "read_only": true,
            "external_model": true,
            "persisted": false,
            "unvalidated_preview": true,
            "boundary": "delta 事件为未校验的实时草稿，仅用于进度展示；done 事件为通过引用与政策校验的最终稿，本次不落库，不改事实/规则/参数/门控，不下单。",
        },
    });
    if prep.mode == "team" {
        if let Some(object) = meta.as_object_mut() {
            object.insert("roles".to_owned(), json!(TEAM_ROLES));
        }
    }
    let _ = tx.send(Ok(Event::default().event("meta").data(meta.to_string())));
    let tx_thread = tx.clone();
    drop(tx);
    let task = tokio::task::spawn_blocking(move || {
        let StreamPrep {
            evaluated,
            config,
            context,
            plan,
            trade_date,
            mode,
        } = prep;
        let result = match (mode, plan) {
            ("team", _) => {
                let tx_events = tx_thread.clone();
                let on_event = Box::new(move |event: TeamEvent| -> bool {
                    let frame = match event {
                        TeamEvent::RoleStarted { role, task } => {
                            Event::default().event("role").data(
                                json!({"phase": "started", "role": role, "task": task}).to_string(),
                            )
                        }
                        TeamEvent::RoleFinished {
                            role,
                            task,
                            supported,
                            rejected,
                            result_digest,
                        } => Event::default().event("role").data(
                            json!({
                                "phase": "finished",
                                "role": role,
                                "task": task,
                                "supported": supported,
                                "rejected": rejected,
                                "result_digest": result_digest,
                            })
                            .to_string(),
                        ),
                        TeamEvent::ManagerDelta { text } => Event::default()
                            .event("delta")
                            .data(json!({"text": text}).to_string()),
                    };
                    tx_events.send(Ok(frame)).is_ok()
                });
                draft_team_with_llm_stream(
                    &evaluated.decision,
                    evaluated.index_bars,
                    evaluated.evaluated_rows,
                    evaluated.excluded_unavailable,
                    &context,
                    &store,
                    &config,
                    &service,
                    on_event,
                )
            }
            (_, Some(plan)) => {
                let tx_delta = tx_thread.clone();
                let on_delta = Box::new(move |delta: &str| {
                    tx_delta
                        .send(Ok(Event::default()
                            .event("delta")
                            .data(json!({"text": delta}).to_string())))
                        .is_ok()
                });
                service
                    .chat_json_stream(
                        &store,
                        &config,
                        plan.task,
                        &plan.system,
                        &plan.user,
                        on_delta,
                    )
                    .and_then(|response| {
                        draft_from_response(
                            &evaluated.decision,
                            &context,
                            &config,
                            &plan,
                            &response,
                        )
                    })
            }
            (_, None) => Err(LlmError::Request("缺少研判计划".to_owned())),
        };
        match result {
            Ok(draft) => {
                let payload = json!({
                    "trade_date": trade_date,
                    "mode": mode,
                    "draft": draft_payload(&draft, EXTERNAL_PROVIDER),
                    "context": context.summary(),
                    "policy": {
                        "read_only": true,
                        "external_model": true,
                        "persisted": false,
                        "unvalidated_preview": false,
                        "boundary": "流式预览结果仅在本次响应内返回，不落库；最终稿已通过引用与政策校验，不改事实/规则/参数/门控，不下单。",
                    },
                    "disclaimer": if mode == "team" {
                        "本稿由外部模型多角色研判流程生成并已通过引用/政策校验；仅用于核对，不构成投资建议、不提供交易指令。"
                    } else {
                        "本稿由外部模型基于本地规则输出生成并已通过引用/政策校验；仅用于核对，不构成投资建议、不提供交易指令。"
                    },
                });
                let _ =
                    tx_thread.send(Ok(Event::default().event("done").data(payload.to_string())));
            }
            Err(error) => {
                let _ = tx_thread.send(Ok(Event::default()
                    .event("error")
                    .data(error.into_api_error().payload().to_string())));
            }
        }
    });
    let stream = stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|event| (event, rx))
    });
    let response = Sse::new(stream).keep_alive(KeepAlive::default());
    drop(task);
    response.into_response()
}

fn compare_payload(
    store: &Store,
    service: &LlmService,
    market_cache: &MarketCache,
    request: &CompareRequest,
) -> Result<Value, ApiError> {
    let mode = parse_mode(request.mode.as_deref())?;
    let config = LlmConfig::from_store(store);
    config.readiness().map_err(|error| error.into_api_error())?;
    let evaluated = evaluate_day(store, request.trade_date.as_deref())?;
    let local_mode = if mode == "team" { "explain" } else { mode };
    let local_draft = explain_local_mode(
        &evaluated.decision,
        evaluated.index_bars,
        evaluated.evaluated_rows,
        evaluated.excluded_unavailable,
        local_mode,
    );
    let context_request = ContextRequest {
        include_news: request.include_news,
        include_market: request.include_market,
        include_sectors: request.include_sectors,
        include_stock: request.include_stock,
        stock_codes: request.stock_codes.clone(),
    };
    let context = build_context(
        store,
        market_cache,
        &evaluated.decision.trade_date,
        &config,
        &context_request,
    )
    .map_err(|error| error.into_api_error())?;
    let external_draft = if mode == "team" {
        draft_team_with_llm(
            &evaluated.decision,
            evaluated.index_bars,
            evaluated.evaluated_rows,
            evaluated.excluded_unavailable,
            &context,
            store,
            &config,
            service,
        )
    } else {
        explain_with_llm(
            &evaluated.decision,
            evaluated.index_bars,
            evaluated.evaluated_rows,
            evaluated.excluded_unavailable,
            mode,
            &context,
            store,
            &config,
            service,
        )
    }
    .map_err(|error| error.into_api_error())?;
    let local_payload = draft_payload(&local_draft, LOCAL_PROVIDER);
    let external_payload = draft_payload(&external_draft, EXTERNAL_PROVIDER);
    let local_citations: BTreeSet<String> = local_payload["citations"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let external_citations: BTreeSet<String> = external_payload["citations"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let shared: Vec<String> = local_citations
        .intersection(&external_citations)
        .cloned()
        .collect();
    let local_only: Vec<String> = local_citations
        .difference(&external_citations)
        .cloned()
        .collect();
    let external_only: Vec<String> = external_citations
        .difference(&local_citations)
        .cloned()
        .collect();
    Ok(json!({
        "trade_date": evaluated.decision.trade_date,
        "mode": mode,
        "local": local_payload,
        "external": external_payload,
        "context": context.summary(),
        "diff": {
            "shared_citations": shared,
            "local_only_citations": local_only,
            "external_only_citations": external_only,
            "local_supported": local_draft.supported_claims,
            "external_supported": external_draft.supported_claims,
            "external_rejected": external_draft.rejected_claims,
        },
        "policy": {
            "read_only": true,
            "external_model": true,
            "persisted": false,
            "boundary": "对比结果仅在本次请求内返回，不落库；外部模型输出已通过引用与政策校验，不改事实/规则/参数/门控，不下单。",
        },
        "disclaimer": "本地与外部模型对比仅用于核对解释差异；不构成投资建议、不提供交易指令。",
    }))
}

async fn compare(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<CompareRequest>,
) -> Response {
    let store = state.store_handle();
    let service = state.llm().clone();
    let call_state = Arc::clone(&state);
    match tokio::task::spawn_blocking(move || {
        compare_payload(&store, &service, call_state.market_cache(), &request)
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct LlmCallsQuery {
    limit: Option<usize>,
}

async fn llm_calls(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<LlmCallsQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return ApiError::bad_request("limit 必须在 1..=100 之间").into_response();
    }
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.list_llm_call_logs(limit)).await {
        Ok(Ok(items)) => Json(json!({
            "items": items,
            "limit": limit,
            "boundary": "仅返回调用元数据（任务/模型/状态/token/耗时），不包含提示词、密钥或响应正文。",
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn llm_status(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let service = state.llm().clone();
    match tokio::task::spawn_blocking(move || service.status(&store)).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn test_connection(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let service = state.llm().clone();
    match tokio::task::spawn_blocking(move || {
        let config = LlmConfig::from_store(&store);
        let system = "你是连接测试助手。只返回一个 JSON 对象，不要 Markdown：{\"ok\":true}。";
        let user = "请确认连接可用并返回 {\"ok\":true}。";
        let started = std::time::Instant::now();
        let value = service
            .chat_json(&store, &config, "connection.test", system, user)
            .map_err(|error| error.into_api_error())?;
        Ok::<_, ApiError>(json!({
            "ok": true,
            "model": config.model,
            "latency_ms": started.elapsed().as_millis() as u64,
            "echo": value.get("ok").cloned().unwrap_or(Value::Null),
            "boundary": "仅发送一条最小测试请求，不携带本地数据；不会修改事实、规则、参数或门控。",
        }))
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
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
    let service = state.llm().clone();
    let call_state = Arc::clone(&state);
    let now = format_iso_utc(now_epoch());
    let provider = match parse_provider(request.provider.as_deref()) {
        Ok(provider) => provider,
        Err(error) => return error.into_response(),
    };
    match tokio::task::spawn_blocking(move || {
        create_payload(&store, &service, call_state.market_cache(), &request, &now)
    })
    .await
    {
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

    static LLM_API_KEY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    async fn external_research_passes_include_sectors_and_cites_local_sector_facts() {
        use crate::llm::test_support::{chat_body, MockOpenAi};
        let _api_key_guard = LLM_API_KEY_LOCK.lock().await;

        let store = seeded_store();
        store
            .upsert_sector_catalog(&etdx_store::SectorCatalogRow {
                sector_id: "tdx:880472".to_owned(),
                source: "tdx".to_owned(),
                sector_code: "880472".to_owned(),
                sector_name: "证券".to_owned(),
                category: "行业".to_owned(),
                level: None,
                parent_id: None,
                member_count: Some(47),
                raw_json: None,
                fetched_at: "2026-04-02T07:30:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_sector_snapshot(&etdx_store::SectorSnapshotRow {
                sector_id: "tdx:880472".to_owned(),
                trade_date: "2026-04-02".to_owned(),
                source: "f10".to_owned(),
                index_value: Some(1373.92),
                change_pct: Some(1.23),
                change_pct_unit: "unknown".to_owned(),
                turnover_amount: Some(12219684864.0),
                amount_unit: "unknown".to_owned(),
                turnover_rate: None,
                amplitude: None,
                up_count: Some(5),
                down_count: Some(42),
                member_count: Some(47),
                lead_stock_code: None,
                lead_stock_name: None,
                lead_stock_change_pct: None,
                raw_json: None,
                fetched_at: "2026-04-02T07:30:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        let content = json!({
            "title": "外部板块上下文研判稿",
            "summary": "结合本地板块事实生成规则解释。",
            "claims": [{
                "claim_type": "observation",
                "text": "本地板块事实显示证券板块按原始值只读引用。",
                "citations": ["sector:tdx:880472"]
            }]
        })
        .to_string();
        let server = MockOpenAi::start(vec![(200, chat_body(&content))]);
        store.set_setting("decision.llm.enabled", "true").unwrap();
        store
            .set_setting("decision.llm.base_url", &server.base_url)
            .unwrap();
        store
            .set_setting("decision.llm.model", "mock-model")
            .unwrap();
        std::env::set_var(crate::llm::API_KEY_ENV, "test-key");
        let state = crate::server::test_console_state(store);
        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/research",
            Some(json!({
                "trade_date": "2026-04-02",
                "provider": "openai_compatible",
                "include_sectors": true
            })),
        )
        .await;
        std::env::remove_var(crate::llm::API_KEY_ENV);
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let context_call = body["tool_calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|call| call["tool"] == "context.read")
            .unwrap();
        assert_eq!(context_call["args"]["sector_items"], 1);
        assert!(body["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step["summary"]
                .as_str()
                .unwrap_or_default()
                .contains("板块 1 项")));
        assert_eq!(body["report"]["title"], "外部板块上下文研判稿");
        let claims = body["claims"].as_array().unwrap();
        assert!(claims.iter().any(|claim| {
            claim["citations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|citation| citation == "sector:tdx:880472")
        }));
        let requests = server.requests.lock().unwrap();
        let sent = requests.first().unwrap();
        assert!(sent.contains("[sector:tdx:880472]"));
        assert!(sent.contains("单位:unknown"));
        assert!(sent.contains("不得换算"));
    }

    #[tokio::test]
    async fn llm_status_is_safe_and_external_provider_is_gated() {
        let state = crate::server::test_console_state(seeded_store());
        let (status, body) = request_json(state.clone(), "GET", "/api/decision/llm", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["provider"], EXTERNAL_PROVIDER);
        assert_eq!(body["enabled"], false);
        assert_eq!(body["ready"], false);
        assert_eq!(body["api_key_env"], crate::llm::API_KEY_ENV);
        assert!(!body.to_string().contains("test-key"));

        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "provider": "openai_compatible"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_disabled");
    }

    #[tokio::test]
    async fn research_mode_context_and_connection_test_are_explicit() {
        let state = crate::server::test_console_state(seeded_store());
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "include_news": true})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_context_requires_external");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "include_sectors": true})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_context_requires_external");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({
                "trade_date": "2026-04-02",
                "include_stock": true,
                "stock_codes": ["000034"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_context_requires_external");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "mode": "summary"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "mode": "digest"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert!(body["report"]["title"]
            .as_str()
            .unwrap()
            .contains("规则摘要稿"));

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({"trade_date": "2026-04-02", "mode": "team"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "research_provider_unavailable");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research",
            Some(json!({
                "trade_date": "2026-04-02",
                "mode": "team",
                "provider": "openai_compatible"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_disabled");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research/stream",
            Some(json!({
                "trade_date": "2026-04-02",
                "mode": "team",
                "provider": "openai_compatible"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_disabled");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/llm/test",
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_disabled");

        let (_, status_body) = request_json(state.clone(), "GET", "/api/decision/llm", None).await;
        assert_eq!(status_body["prompt_version"], crate::llm::PROMPT_VERSION);
        assert_eq!(status_body["usage_today"]["calls"], 0);
        assert_eq!(status_body["daily_call_limit"], 100);
        assert_eq!(status_body["context_max_chars"], 6000);

        state
            .store()
            .insert_llm_call_log(&etdx_store::NewLlmCallLog {
                task: "qa.ask".to_owned(),
                provider: EXTERNAL_PROVIDER.to_owned(),
                model: "mock-model".to_owned(),
                prompt_version: crate::llm::PROMPT_VERSION.to_owned(),
                status: "ok".to_owned(),
                error_code: None,
                prompt_tokens: 12,
                completion_tokens: 3,
                total_tokens: 15,
                duration_ms: 20,
                created_at: "2026-04-02T07:00:00.000Z".to_owned(),
            })
            .unwrap();
        let (status, calls_body) = request_json(
            state.clone(),
            "GET",
            "/api/decision/llm/calls?limit=5",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{calls_body}");
        assert_eq!(calls_body["items"][0]["task"], "qa.ask");
        assert_eq!(calls_body["items"][0]["status"], "ok");
        assert_eq!(calls_body["items"][0]["total_tokens"], 15);
        assert!(!calls_body.to_string().contains("prompt\""));
        let (status, bad_limit) = request_json(
            state.clone(),
            "GET",
            "/api/decision/llm/calls?limit=0",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_limit}");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research/compare",
            Some(json!({"trade_date": "2026-04-02"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_disabled");

        let (status, body) = request_json(
            state,
            "POST",
            "/api/decision/research/compare",
            Some(json!({"trade_date": "2026-04-02", "mode": "bad"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");
    }

    #[tokio::test]
    async fn research_stream_is_external_only_validates_and_keeps_preview_unpersisted() {
        use crate::llm::test_support::MockOpenAi;
        let _api_key_guard = LLM_API_KEY_LOCK.lock().await;

        let state = crate::server::test_console_state(seeded_store());
        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research/stream",
            Some(json!({"trade_date": "2026-04-02"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "invalid_request");

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/decision/research/stream",
            Some(json!({"trade_date": "2026-04-02", "provider": "openai_compatible"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "llm_disabled");

        let content = json!({
            "title": "流式外部稿",
            "summary": "结合本地规则输出生成流式摘要。",
            "claims": [{
                "claim_type": "observation",
                "text": "规则判定使用已落库市场事实并保留证据缺口。",
                "citations": ["field:limit_up_count"]
            }]
        })
        .to_string();
        let chars: Vec<char> = content.chars().collect();
        let split = chars.len() / 2;
        let first: String = chars[..split].iter().collect();
        let second: String = chars[split..].iter().collect();
        let sse = format!(
            "data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices": [{"delta": {"content": first}}]}),
            json!({"choices": [{"delta": {"content": second}}], "usage": {"prompt_tokens": 20, "completion_tokens": 8, "total_tokens": 28}}),
            json!({"choices": [{"delta": {}}]}),
        );
        let server = MockOpenAi::start(vec![(200, sse)]);
        let store = state.store();
        store.set_setting("decision.llm.enabled", "true").unwrap();
        store
            .set_setting("decision.llm.base_url", &server.base_url)
            .unwrap();
        store
            .set_setting("decision.llm.model", "mock-model")
            .unwrap();
        std::env::set_var(crate::llm::API_KEY_ENV, "test-key");
        let request = Request::builder()
            .method("POST")
            .uri("/api/decision/research/stream")
            .header("host", "127.0.0.1:8787")
            .header("content-type", "application/json")
            .header("origin", "http://127.0.0.1:8787")
            .body(Body::from(
                json!({"trade_date": "2026-04-02", "provider": "openai_compatible"}).to_string(),
            ))
            .unwrap();
        let response = crate::server::router(Arc::clone(&state))
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        std::env::remove_var(crate::llm::API_KEY_ENV);
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert_eq!(status, StatusCode::OK, "{text}");
        assert!(
            content_type.starts_with("text/event-stream"),
            "{content_type}"
        );
        assert!(text.contains("event: meta"), "{text}");
        assert!(text.contains("event: delta"), "{text}");
        assert!(text.contains("event: done"), "{text}");
        assert!(!text.contains("event: error"), "{text}");
        assert!(text.contains("流式外部稿"), "{text}");
        assert!(text.contains("\"persisted\":false"), "{text}");
        assert!(store.list_research_runs(None, 10).unwrap().is_empty());
        let logs = store.list_llm_call_logs(10).unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].task, "research.explain");
        assert_eq!(logs[0].status, "ok");
        assert_eq!(logs[0].total_tokens, 28);
    }

    #[tokio::test]
    async fn research_team_stream_emits_role_progress_and_validated_done() {
        use crate::llm::test_support::{chat_body, MockOpenAi};
        let _api_key_guard = LLM_API_KEY_LOCK.lock().await;

        let state = crate::server::test_console_state(seeded_store());
        let reply = |claim: &str| -> String {
            chat_body(
                &json!({
                    "claims": [{
                        "claim_type": "observation",
                        "text": claim,
                        "citations": ["field:limit_up_count"]
                    }]
                })
                .to_string(),
            )
        };
        let manager_content = json!({
            "title": "流式多角色研判稿",
            "summary": "流式多角色摘要",
            "claims": [{
                "claim_type": "observation",
                "text": "多角色经理稿使用已校验规则事实并保留证据缺口。",
                "citations": ["field:limit_up_count"]
            }]
        })
        .to_string();
        let chars: Vec<char> = manager_content.chars().collect();
        let split = chars.len() / 2;
        let first: String = chars[..split].iter().collect();
        let second: String = chars[split..].iter().collect();
        let manager_sse = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices": [{"delta": {"content": first}}]}),
            json!({"choices": [{"delta": {"content": second}}], "usage": {"prompt_tokens": 30, "completion_tokens": 10, "total_tokens": 40}}),
        );
        let server = MockOpenAi::start(vec![
            (200, reply("市场基本面分析员确认规则判定。")),
            (200, reply("新闻/舆情分析员确认上下文证据范围。")),
            (200, reply("多方指出规则输出中已有支持的观察。")),
            (200, reply("反方指出仍需核对证据缺口。")),
            (200, reply("保守风险评审员强调硬门限制。")),
            (200, reply("进取风险评审员在规则边界内回应。")),
            (200, manager_sse),
        ]);
        let store = state.store();
        store.set_setting("decision.llm.enabled", "true").unwrap();
        store
            .set_setting("decision.llm.base_url", &server.base_url)
            .unwrap();
        store
            .set_setting("decision.llm.model", "mock-model")
            .unwrap();
        std::env::set_var(crate::llm::API_KEY_ENV, "test-key");
        let request = Request::builder()
            .method("POST")
            .uri("/api/decision/research/stream")
            .header("host", "127.0.0.1:8787")
            .header("content-type", "application/json")
            .header("origin", "http://127.0.0.1:8787")
            .body(Body::from(
                json!({
                    "trade_date": "2026-04-02",
                    "provider": "openai_compatible",
                    "mode": "team"
                })
                .to_string(),
            ))
            .unwrap();
        let response = crate::server::router(Arc::clone(&state))
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        std::env::remove_var(crate::llm::API_KEY_ENV);
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert_eq!(status, StatusCode::OK, "{text}");
        assert!(text.contains("event: meta"), "{text}");
        assert!(
            text.contains("\"roles\":[\"fundamentals\",\"sentiment\",\"bull\",\"bear\",\"risk_safe\",\"risk_risky\",\"manager\"]"),
            "{text}"
        );
        assert!(text.contains("event: role"), "{text}");
        assert!(text.contains("\"role\":\"fundamentals\""), "{text}");
        assert!(text.contains("\"role\":\"manager\""), "{text}");
        assert!(text.contains("event: delta"), "{text}");
        assert!(text.contains("event: done"), "{text}");
        assert!(!text.contains("event: error"), "{text}");
        assert!(text.contains("流式多角色研判稿"), "{text}");
        assert!(store.list_research_runs(None, 10).unwrap().is_empty());
        let logs = store.list_llm_call_logs(10).unwrap();
        assert_eq!(logs.len(), 7);
        let tasks: BTreeSet<&str> = logs.iter().map(|log| log.task.as_str()).collect();
        assert!(tasks.contains("research.team.fundamentals"));
        assert!(tasks.contains("research.team.sentiment"));
        assert!(tasks.contains("research.team.bull"));
        assert!(tasks.contains("research.team.bear"));
        assert!(tasks.contains("research.team.risk_safe"));
        assert!(tasks.contains("research.team.risk_risky"));
        assert!(tasks.contains("research.team.manager"));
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
