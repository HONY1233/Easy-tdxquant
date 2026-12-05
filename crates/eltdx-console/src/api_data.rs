//! Data browsing, exports, audit log, the MCP catalog and the专业财报 sync.
//!
//! Every route is session-gated. CSV exports reuse the same query parameters as
//! their JSON counterparts so the console UI can offer one "导出" button.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use eltdx_store::StoreError;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::export::{cell, to_csv};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

/// Read-only data plane: local history, change feed, audit and catalog.
///
/// Split from the MCP routes so each surface can be gated independently — a
/// user who turns off data-out keeps the AI tools working, and vice versa.
pub fn data_routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/audit", get(audit_log))
        .route("/api/data/payloads", get(payloads))
        .route("/api/data/payloads/{id}", get(payload_one))
        .route("/api/data/klines", get(klines))
        .route("/api/data/quotes", get(quotes))
        .route("/api/data/minutes", get(minutes))
        .route("/api/data/ticks", get(ticks))
        .route("/api/data/f10", get(f10_list))
        .route("/api/data/f10/document", get(f10_document))
        .route("/api/data/financials", get(financials))
        .route("/api/data/capital-changes", get(capital_changes))
        .route("/api/data/financial-reports", get(financial_reports))
        .route(
            "/api/data/financial-reports/fields",
            get(financial_report_fields),
        )
        .route("/api/financial/archives", get(financial_archives))
        .route("/api/financial/sync", post(financial_sync))
        .route("/api/data/news", get(news))
        .route("/api/data/changes", get(changes))
        .route("/api/catalog", get(catalog))
        // 统一导出入口：CSV / ZIP，中文文件名。复用上面各数据集的 CSV 列。
        .route("/api/export/{dataset}", get(crate::api_export::export))
}

/// MCP inspection and per-tool toggles.
pub fn mcp_routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/mcp/tools", get(mcp_tools))
        .route("/api/mcp/tools/{name}/toggle", post(toggle_mcp_tool))
        .route("/api/mcp/calls", get(mcp_calls))
}

#[derive(Debug, Deserialize)]
struct ChangesQuery {
    dataset: Option<String>,
    since_seq: Option<i64>,
    limit: Option<i64>,
}

/// Read-side of `change_log`: the REST fallback for clients that cannot hold a
/// WebSocket. `next_seq` is the cursor to pass into the next request.
async fn changes(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<ChangesQuery>,
) -> Response {
    let since_seq = query.since_seq.unwrap_or(0).max(0);
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let dataset = query.dataset.filter(|value| !value.trim().is_empty());
    let store = state.store_handle();
    let loaded = tokio::task::spawn_blocking(move || {
        store.changes_since(since_seq, dataset.as_deref(), limit)
    })
    .await;
    match loaded {
        Ok(Ok(changes)) => {
            let next_seq = changes.last().map(|change| change.seq).unwrap_or(since_seq);
            Json(json!({
                "changes": changes,
                "next_seq": next_seq,
                "since_seq": since_seq,
                "limit": limit,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Port catalog: every registered RPC method and MCP tool plus the console's
/// own REST/WS surface and the known gaps. Generated from the registry, so the
/// counts cannot drift from `/api/methods` and `/api/mcp/tools`.
async fn catalog() -> Response {
    match serde_json::to_value(eltdx_tools::catalog::catalog()) {
        Ok(value) => Json(value).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PageQuery {
    pub(crate) limit: Option<i64>,
    pub(crate) offset: Option<i64>,
    pub(crate) format: Option<String>,
    #[serde(skip)]
    pub(crate) range: DateRange,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PayloadQuery {
    pub(crate) dataset: Option<String>,
    pub(crate) code: Option<String>,
    pub(crate) limit: Option<i64>,
    pub(crate) offset: Option<i64>,
    pub(crate) format: Option<String>,
    #[serde(skip)]
    pub(crate) range: DateRange,
}

/// 仅统一导出内部使用的日期范围；普通数据端点不接受这组参数。
#[derive(Debug, Clone, Default)]
pub(crate) struct DateRange {
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RangeQuery {
    pub(crate) code: Option<String>,
    pub(crate) period: Option<String>,
    pub(crate) limit: Option<i64>,
    pub(crate) offset: Option<i64>,
    pub(crate) format: Option<String>,
    #[serde(skip)]
    pub(crate) range: DateRange,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TypedQuery {
    pub(crate) code: Option<String>,
    pub(crate) trade_date: Option<String>,
    /// Explicit alias so report lookups can read naturally as `report_date`.
    pub(crate) report_date: Option<String>,
    pub(crate) entry: Option<String>,
    pub(crate) section: Option<String>,
    pub(crate) limit: Option<i64>,
    pub(crate) offset: Option<i64>,
    pub(crate) format: Option<String>,
    #[serde(skip)]
    pub(crate) range: DateRange,
}

fn limit_of(value: Option<i64>, default: i64, max: i64) -> i64 {
    value.unwrap_or(default).clamp(1, max)
}

fn wants_csv(format: &Option<String>) -> bool {
    matches!(format.as_deref(), Some("csv"))
}

fn csv_response(filename: &str, body: String) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

fn store_error(error: StoreError) -> Response {
    ApiError::internal(error.to_string()).into_response()
}

async fn audit_log(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let limit = limit_of(query.limit, 100, 1000);
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.recent_audit(limit)).await {
        Ok(Ok(entries)) => Json(json!({
            "items": entries.into_iter().map(|entry| json!({
                "id": entry.id,
                "ts": entry.ts,
                "actor": entry.actor,
                "action": entry.action,
                "target": entry.target,
                "detail": entry.detail,
                "ip": entry.ip,
            })).collect::<Vec<_>>()
        }))
        .into_response(),
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn payloads(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<PayloadQuery>,
) -> Response {
    let limit = limit_of(query.limit, 50, 1000);
    let offset = query.offset.unwrap_or(0).max(0);
    let dataset = query.dataset.clone();
    let code = query.code.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_payloads_range(
            dataset.as_deref(),
            code.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "id",
                        "dataset",
                        "code",
                        "trade_date",
                        "fetched_at",
                        "bytes",
                        "run_id",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.id.to_string(),
                                row.dataset.clone(),
                                row.code.clone(),
                                row.trade_date.clone(),
                                row.fetched_at.clone(),
                                row.bytes.to_string(),
                                cell(row.run_id),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("payloads.csv", body);
            }
            Json(json!({
                "items": rows,
                "limit": limit,
                "offset": offset,
            }))
            .into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn payload_one(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.get_payload(id)).await {
        Ok(Ok(Some(payload))) => Json(json!({ "id": id, "payload": payload })).into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "payload_not_found",
            format!("payload {id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn klines(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<RangeQuery>,
) -> Response {
    let limit = limit_of(query.limit, 200, 5000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let period = query.period.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_klines_range(
            code.as_deref(),
            period.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "source",
                        "period",
                        "adjust",
                        "trade_date",
                        "open",
                        "high",
                        "low",
                        "close",
                        "volume",
                        "amount",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.source.clone(),
                                row.period.clone(),
                                row.adjust.clone(),
                                row.trade_date.clone(),
                                cell(row.open),
                                cell(row.high),
                                cell(row.low),
                                cell(row.close),
                                cell(row.volume),
                                cell(row.amount),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("klines.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn quotes(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<RangeQuery>,
) -> Response {
    let limit = limit_of(query.limit, 200, 5000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_quote_snapshots_range(
            code.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "ts",
                        "price",
                        "pre_close",
                        "open",
                        "high",
                        "low",
                        "volume",
                        "amount",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.ts.clone(),
                                cell(row.price),
                                cell(row.pre_close),
                                cell(row.open),
                                cell(row.high),
                                cell(row.low),
                                cell(row.volume),
                                cell(row.amount),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("quotes.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn minutes(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let limit = limit_of(query.limit, 500, 5000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let trade_date = query.trade_date.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_minutes_range(
            code.as_deref(),
            trade_date.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "trade_date",
                        "minute",
                        "price",
                        "volume",
                        "amount",
                        "avg_price",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.trade_date.clone(),
                                row.minute.clone(),
                                cell(row.price),
                                cell(row.volume),
                                cell(row.amount),
                                cell(row.avg_price),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("minutes.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn ticks(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let limit = limit_of(query.limit, 500, 5000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let trade_date = query.trade_date.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_ticks_range(
            code.as_deref(),
            trade_date.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "trade_date",
                        "seq",
                        "time",
                        "price",
                        "volume",
                        "side",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.trade_date.clone(),
                                row.seq.to_string(),
                                cell(row.time.clone()),
                                cell(row.price),
                                cell(row.volume),
                                cell(row.side.clone()),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("ticks.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn f10_list(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let limit = limit_of(query.limit, 100, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let entry = query.entry.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_f10_range(
            code.as_deref(),
            entry.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &["code", "entry", "section", "fetched_at"],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.entry.clone(),
                                row.section.clone(),
                                row.fetched_at.clone(),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("f10.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// One stored F10 document; `code`, `entry` and `section` all identify it.
async fn f10_document(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let (Some(code), Some(entry)) = (query.code.clone(), query.entry.clone()) else {
        return ApiError::bad_request("code and entry are required").into_response();
    };
    let section = query
        .section
        .clone()
        .unwrap_or_else(|| "default".to_owned());
    let lookup_section = section.clone();
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || {
        store.get_f10_document(&code, &entry, &lookup_section)
    })
    .await
    {
        Ok(Ok(Some(document))) => Json(json!({
            "code": query.code,
            "entry": query.entry,
            "section": section,
            "document": document,
        }))
        .into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "document_not_found",
            "no stored document matches that code, entry and section",
        )
        .into_response(),
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn financials(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let limit = limit_of(query.limit, 100, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_financial_snapshots_range(
            code.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "updated_date",
                        "ipo_date",
                        "eps",
                        "bvps",
                        "total_assets",
                        "net_assets",
                        "revenue",
                        "net_profit",
                        "operating_profit",
                        "total_shares",
                        "float_shares",
                        "shareholders",
                        "industry_code",
                        "province_code",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.updated_date.clone(),
                                cell(row.ipo_date.clone()),
                                cell(row.eps),
                                cell(row.bvps),
                                cell(row.total_assets),
                                cell(row.net_assets),
                                cell(row.revenue),
                                cell(row.net_profit),
                                cell(row.operating_profit),
                                cell(row.total_shares),
                                cell(row.float_shares),
                                cell(row.shareholders),
                                cell(row.industry_code),
                                cell(row.province_code),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("financials.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn capital_changes(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let limit = limit_of(query.limit, 200, 5000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_capital_changes_range(
            code.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "change_date",
                        "category",
                        "category_name",
                        "c1",
                        "c2",
                        "c3",
                        "c4",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.change_date.clone(),
                                row.category.to_string(),
                                cell(row.category_name.clone()),
                                cell(row.c1),
                                cell(row.c2),
                                cell(row.c3),
                                cell(row.c4),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("capital-changes.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn financial_reports(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let limit = limit_of(query.limit, 200, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let code = query.code.clone();
    let report_date = query
        .report_date
        .clone()
        .or_else(|| query.trade_date.clone());
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_financial_reports_range(
            code.as_deref(),
            report_date.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "code",
                        "market_id",
                        "report_date",
                        "field_count",
                        "source_file",
                        "fetched_at",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.code.clone(),
                                row.market_id.to_string(),
                                row.report_date.clone(),
                                row.field_count.to_string(),
                                row.source_file.clone(),
                                row.fetched_at.clone(),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("financial-reports.csv", body);
            }
            Json(json!({
                "items": rows,
                "limit": limit,
                "offset": offset,
                "note": "fields are positional; the SDK exposes no field names",
            }))
            .into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Positional field array of one report row (`code` + `report_date` + `source_file`).
async fn financial_report_fields(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TypedQuery>,
) -> Response {
    let (Some(code), Some(source_file)) = (query.code.clone(), query.entry.clone()) else {
        return ApiError::bad_request("code, report_date and entry (source file) are required")
            .into_response();
    };
    let Some(report_date) = query
        .report_date
        .clone()
        .or_else(|| query.trade_date.clone())
    else {
        return ApiError::bad_request("code, report_date and entry (source file) are required")
            .into_response();
    };
    let store = state.store_handle();
    let lookup = (code.clone(), report_date.clone(), source_file.clone());
    match tokio::task::spawn_blocking(move || {
        store.get_financial_report_fields(&lookup.0, &lookup.1, &lookup.2)
    })
    .await
    {
        Ok(Ok(Some(fields))) => Json(json!({
            "code": code,
            "report_date": report_date,
            "source_file": source_file,
            "field_count": fields.len(),
            "fields": fields,
        }))
        .into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "report_not_found",
            "no stored report matches that code, date and archive",
        )
        .into_response(),
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn financial_archives(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let limit = limit_of(query.limit, 50, 200);
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.list_financial_archives(limit)).await {
        Ok(Ok(items)) => Json(json!({ "items": items })).into_response(),
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize, Default)]
struct SyncRequest {
    /// Archive leaf such as `gpcw20260331.zip`; newest when omitted.
    file: Option<String>,
}

/// Downloads one professional financial archive and stores every record.
///
/// Blocking on purpose: the caller sees the real count or the real error instead
/// of a fire-and-forget job whose failure lands nowhere.
async fn financial_sync(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    body: Option<Json<SyncRequest>>,
) -> Response {
    let actor = require_actor();
    let file = body.and_then(|Json(body)| body.file);
    let store = state.store_handle();
    let requested = file.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        crate::financial_sync::sync_archive(&store, None, requested.as_deref())
    })
    .await;
    match outcome {
        Ok(Ok(report)) => {
            audit(
                &state,
                &actor,
                "financial.sync",
                &format!("financial_archives/{}", report.file),
                json!({
                    "records": report.records,
                    "reports": report.reports,
                    "field_count": report.field_count,
                    "duration_ms": report.duration_ms,
                }),
                None,
            );
            Json(json!(report)).into_response()
        }
        Ok(Err(error)) => {
            audit(
                &state,
                &actor,
                "financial.sync_failed",
                "financial_archives",
                json!({ "error": error.to_string() }),
                None,
            );
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "financial_sync_failed",
                error.to_string(),
            )
            .into_response()
        }
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) async fn news(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let limit = limit_of(query.limit, 50, 1000);
    let offset = query.offset.unwrap_or(0).max(0);
    let from = query.range.from.clone();
    let to = query.range.to.clone();
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || {
        store.list_news_page_range(None, None, from.as_deref(), to.as_deref(), limit, offset)
    })
    .await;
    match rows {
        Ok(Ok(rows)) => {
            if wants_csv(&query.format) {
                let body = to_csv(
                    &[
                        "id",
                        "published_at",
                        "source",
                        "scope_key",
                        "kind",
                        "title",
                        "url",
                    ],
                    &rows
                        .iter()
                        .map(|row| {
                            vec![
                                row.id.to_string(),
                                cell(row.published_at.clone()),
                                row.source.clone(),
                                row.scope_key.clone(),
                                row.kind.clone(),
                                row.title.clone(),
                                cell(row.url.clone()),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("news.csv", body);
            }
            Json(json!({ "items": rows, "limit": limit, "offset": offset })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn mcp_tools(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    let store = state.store_handle();
    let states = tokio::task::spawn_blocking(move || store.list_mcp_tool_states()).await;
    let states = match states {
        Ok(Ok(states)) => states,
        Ok(Err(error)) => return store_error(error),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let schemas = eltdx_tools::mcp_registry::schemas();
    let names = eltdx_tools::mcp_registry::names();
    let tools = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let stored = states.iter().find(|state| state.tool_name == *name);
            json!({
                "name": format!("eltdx_{name}"),
                "short_name": name,
                "enabled": stored.map(|state| state.enabled).unwrap_or(true),
                "updated_at": stored.map(|state| state.updated_at.clone()),
                "schema": schemas.get(index).cloned().unwrap_or(Value::Null),
            })
        })
        .collect::<Vec<_>>();
    let gateway_methods = eltdx_tools::registry::gateway_methods();
    Json(json!({
        "tools": tools,
        "gateway_methods": gateway_methods,
        "counts": {
            "tools": tools.len(),
            "gateway_methods": gateway_methods.len(),
        }
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct ToggleRequest {
    enabled: bool,
}

async fn toggle_mcp_tool(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<ToggleRequest>,
) -> Response {
    let actor = require_actor();
    if !eltdx_tools::mcp_registry::names().contains(&name.as_str()) {
        return ApiError::new(
            StatusCode::NOT_FOUND,
            "tool_not_found",
            format!("mcp tool {name} does not exist"),
        )
        .into_response();
    }
    let store = state.store_handle();
    let toggled = tokio::task::spawn_blocking({
        let name = name.clone();
        move || store.set_mcp_tool_enabled(&name, body.enabled)
    })
    .await;
    match toggled {
        Ok(Ok(())) => {
            audit(
                &state,
                &actor,
                if body.enabled {
                    "mcp.enable"
                } else {
                    "mcp.disable"
                },
                &format!("mcp_tools/{name}"),
                json!({ "enabled": body.enabled }),
                None,
            );
            Json(json!({ "name": name, "enabled": body.enabled })).into_response()
        }
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn mcp_calls(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let limit = limit_of(query.limit, 100, 1000);
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.recent_mcp_calls(limit)).await {
        Ok(Ok(calls)) => Json(json!({ "items": calls })).into_response(),
        Ok(Err(error)) => store_error(error),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}
