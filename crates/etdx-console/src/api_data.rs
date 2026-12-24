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
use etdx_store::StoreError;
use rusqlite::{Connection, OpenFlags};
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
        .route("/api/data/f10/detail", get(f10_detail_body))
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
    match serde_json::to_value(etdx_tools::catalog::catalog()) {
        Ok(value) => Json(value).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PageQuery {
    pub(crate) limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct NewsQuery {
    pub(crate) dataset: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) scope_key: Option<String>,
    /// Classification category prefix, e.g. `news` or `news.macro.data`.
    pub(crate) category: Option<String>,
    /// Cailianshe telegraph category (`red`, `announcement`, ...).
    pub(crate) cls_category: Option<String>,
    pub(crate) keyword: Option<String>,
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
    pub(crate) limit: Option<i64>,
    pub(crate) offset: Option<i64>,
    pub(crate) format: Option<String>,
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

#[derive(Debug, Deserialize)]
struct F10DetailQuery {
    detail_type: Option<String>,
    record_id: Option<String>,
}

/// One locally stored `CWServ.tdxf10_gg_idreq` body by detail type and record id.
async fn f10_detail_body(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<F10DetailQuery>,
) -> Response {
    let detail_type = query
        .detail_type
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let record_id = query
        .record_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let (Some(detail_type), Some(record_id)) = (detail_type, record_id) else {
        return ApiError::bad_request("detail_type and record_id are required").into_response();
    };
    let lookup_type = detail_type.clone();
    let lookup_id = record_id.clone();
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.get_stock_detail_body(&lookup_type, &lookup_id))
        .await
    {
        Ok(Ok(Some(row))) => Json(json!({
            "detail_type": row.detail_type,
            "record_id": row.record_id,
            "title": row.title,
            "content": row.content,
            "content_hash": row.content_hash,
            "query_key": row.query_key,
            "source": row.source,
            "fetched_at": row.fetched_at,
            "run_id": row.run_id,
            "raw": serde_json::from_str::<Value>(&row.raw_json).unwrap_or(Value::Null),
        }))
        .into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "detail_not_found",
            "no stored detail body matches that detail_type and record_id",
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

fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn readonly_db(path: &std::path::Path) -> Result<Connection, String> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| error.to_string())
}

#[derive(Debug, Clone, serde::Serialize)]
struct NewsRow {
    id: i64,
    dataset: String,
    source: String,
    scope_type: String,
    scope_key: String,
    code: Option<String>,
    channel_id: Option<i64>,
    kind: String,
    rec_id: String,
    article_key: String,
    title: String,
    published_at: Option<String>,
    summary: Option<String>,
    info_src: Option<String>,
    url: Option<String>,
    attach_file: Option<String>,
    is_research: bool,
    content_hash: Option<String>,
    first_seen_at: String,
    last_seen_at: String,
    run_id: Option<i64>,
    category: Option<String>,
    importance: i64,
    sentiment: Option<i64>,
    classified_at: Option<String>,
    classify_source: Option<String>,
    classify_conf: Option<f64>,
    has_body: bool,
}

pub(crate) async fn news(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<NewsQuery>,
) -> Response {
    let limit = limit_of(query.limit, 50, 1000);
    let offset = query.offset.unwrap_or(0).max(0);
    let range = match crate::api_export::date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let cls_category = query
        .cls_category
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !etdx::news::CLS_TELEGRAPH_CATEGORIES
        .iter()
        .any(|(value, _)| *value == cls_category)
    {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_category",
            format!("unknown Cailianshe telegraph category: {cls_category}"),
        )
        .into_response();
    }
    let dataset = query
        .dataset
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let source = query
        .source
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let scope_key = if cls_category.is_empty() {
        query
            .scope_key
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    } else {
        Some(format!("news:cls:{cls_category}"))
    };
    let category_pattern = query
        .category
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(|value| format!("{}%", escape_like(&value)));
    let keyword = crate::news_search::NewsKeywordFilter::from_keyword(query.keyword.as_deref());
    let keyword_value = keyword.as_ref().map(|filter| filter.value().to_owned());
    let keyword_clause = keyword
        .as_ref()
        .map(|filter| filter.clause("a", "?5"))
        .unwrap_or_else(|| "0".to_owned());
    let store = state.store_handle();
    let path = store.path().to_path_buf();
    // In-memory stores cannot be opened by a second read-only connection; the
    // test harness uses one, while every served console uses a real file.
    if path == std::path::Path::new(":memory:") {
        let from = range.from.clone();
        let to = range.to.clone();
        let dataset_filter = dataset.clone();
        let source_filter = source.clone();
        let scope_filter = scope_key.clone();
        let rows = tokio::task::spawn_blocking(move || {
            let rows = store.list_news_page_range(
                dataset_filter.as_deref(),
                scope_filter.as_deref(),
                from.as_deref(),
                to.as_deref(),
                limit,
                offset,
            )?;
            Ok::<_, StoreError>(
                rows.into_iter()
                    .filter(|row| {
                        source_filter
                            .as_deref()
                            .is_none_or(|source| row.source == source)
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .await;
        return match rows {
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
                Json(json!({
                    "items": rows,
                    "total": rows.len(),
                    "limit": limit,
                    "offset": offset,
                }))
                .into_response()
            }
            Ok(Err(error)) => store_error(error),
            Err(error) => ApiError::internal(error.to_string()).into_response(),
        };
    }
    let outcome = tokio::task::spawn_blocking(move || -> Result<(Vec<NewsRow>, i64), String> {
        let conn = readonly_db(&path)?;
        let day = "CASE WHEN date(substr(a.published_at, 1, 10)) IS NOT NULL \
                   THEN substr(a.published_at, 1, 10) ELSE substr(a.first_seen_at, 1, 10) END";
        let where_sql = format!(
            "WHERE (?1 IS NULL OR a.dataset = ?1) \
             AND (?2 IS NULL OR a.source = ?2) \
             AND (?3 IS NULL OR a.scope_key = ?3) \
             AND (?4 IS NULL OR a.category LIKE ?4 ESCAPE '\\') \
             AND (?5 IS NULL OR {keyword_clause}) \
             AND (?6 IS NULL OR {day} >= ?6) \
             AND (?7 IS NULL OR {day} <= ?7)"
        );
        let total: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM news_articles a {where_sql}"),
                rusqlite::params![
                    &dataset,
                    &source,
                    &scope_key,
                    &category_pattern,
                    &keyword_value,
                    &range.from,
                    &range.to,
                ],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let sql = format!(
            "SELECT a.id, a.dataset, a.source, a.scope_type, a.scope_key, a.code, \
                    a.channel_id, a.kind, a.rec_id, a.article_key, a.title, a.published_at, \
                    a.summary, a.info_src, a.url, a.attach_file, a.is_research, a.content_hash, \
                    a.first_seen_at, a.last_seen_at, a.run_id, a.category, a.importance, \
                    a.sentiment, a.classified_at, a.classify_source, a.classify_conf, \
                    (EXISTS (SELECT 1 FROM news_bodies b WHERE b.article_id = a.id)) AS has_body \
             FROM news_articles a {where_sql} \
             ORDER BY COALESCE(a.published_at, a.first_seen_at) DESC, a.id DESC \
             LIMIT ?8 OFFSET ?9"
        );
        let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(
                rusqlite::params![
                    &dataset,
                    &source,
                    &scope_key,
                    &category_pattern,
                    &keyword_value,
                    &range.from,
                    &range.to,
                    limit,
                    offset,
                ],
                |row| {
                    Ok(NewsRow {
                        id: row.get(0)?,
                        dataset: row.get(1)?,
                        source: row.get(2)?,
                        scope_type: row.get(3)?,
                        scope_key: row.get(4)?,
                        code: row.get(5)?,
                        channel_id: row.get(6)?,
                        kind: row.get(7)?,
                        rec_id: row.get(8)?,
                        article_key: row.get(9)?,
                        title: row.get(10)?,
                        published_at: row.get(11)?,
                        summary: row.get(12)?,
                        info_src: row.get(13)?,
                        url: row.get(14)?,
                        attach_file: row.get(15)?,
                        is_research: row.get::<_, i64>(16)? != 0,
                        content_hash: row.get(17)?,
                        first_seen_at: row.get(18)?,
                        last_seen_at: row.get(19)?,
                        run_id: row.get(20)?,
                        category: row.get(21)?,
                        importance: row.get(22)?,
                        sentiment: row.get(23)?,
                        classified_at: row.get(24)?,
                        classify_source: row.get(25)?,
                        classify_conf: row.get(26)?,
                        has_body: row.get::<_, i64>(27)? != 0,
                    })
                },
            )
            .map_err(|error| error.to_string())?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|error| error.to_string())?);
        }
        Ok((items, total))
    })
    .await;
    match outcome {
        Ok(Ok((rows, total))) => {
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
                        "category",
                        "importance",
                        "dataset",
                        "summary",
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
                                cell(row.category.clone()),
                                row.importance.to_string(),
                                row.dataset.clone(),
                                cell(row.summary.clone()),
                            ]
                        })
                        .collect::<Vec<_>>(),
                );
                return csv_response("news.csv", body);
            }
            Json(json!({
                "items": rows,
                "total": total,
                "limit": limit,
                "offset": offset,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error).into_response(),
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
    let schemas = etdx_tools::mcp_registry::schemas();
    let names = etdx_tools::mcp_registry::names();
    let tools = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let stored = states.iter().find(|state| state.tool_name == *name);
            json!({
                "name": format!("etdx_{name}"),
                "short_name": name,
                "enabled": stored.map(|state| state.enabled).unwrap_or(true),
                "updated_at": stored.map(|state| state.updated_at.clone()),
                "schema": schemas.get(index).cloned().unwrap_or(Value::Null),
            })
        })
        .collect::<Vec<_>>();
    let gateway_methods = etdx_tools::registry::gateway_methods();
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
    if !etdx_tools::mcp_registry::names().contains(&name.as_str()) {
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::time::{SystemTime, UNIX_EPOCH};

    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use etdx_store::{Classification, NewsArticleInput, StockDetailBodyRow, Store};
    use tower::ServiceExt;

    use super::*;

    fn temp_db_path() -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "etdx-console-news-{}-{nanos}.db",
            std::process::id()
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn article(
        dataset: &str,
        source: &str,
        scope_type: &str,
        scope_key: &str,
        kind: &str,
        key: &str,
        title: &str,
        published_at: &str,
    ) -> NewsArticleInput {
        let mut item = NewsArticleInput::new(
            dataset, source, scope_type, scope_key, kind, key, key, title,
        );
        item.published_at = Some(published_at.to_owned());
        item.summary = Some(format!("{title}摘要"));
        item.url = Some(format!("https://example.test/{key}"));
        item
    }

    async fn get_raw(state: Arc<ConsoleState>, uri: &str) -> (StatusCode, HeaderMap, String) {
        let request = Request::builder()
            .method("GET")
            .uri(uri)
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state).oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    #[tokio::test]
    async fn news_filters_and_csv_export_share_the_same_query() {
        let path = temp_db_path();
        let store = Arc::new(Store::open(&path).unwrap());
        let red = store
            .upsert_news_article(&article(
                "news.market",
                "cls",
                "telegraph",
                "news:cls:red",
                "telegraph",
                "2568465",
                "半导体加红电报",
                "2026-12-22 10:00:00",
            ))
            .unwrap();
        let _watch = store
            .upsert_news_article(&article(
                "news.market",
                "cls",
                "telegraph",
                "news:cls:watch",
                "telegraph",
                "2568464",
                "看盘电报",
                "2026-12-21 10:00:00",
            ))
            .unwrap();
        let _tdx = store
            .upsert_news_article(&article(
                "news.home",
                "tdx",
                "home",
                "news:home:1",
                "news",
                "home-1",
                "普通快讯",
                "2026-12-22 09:00:00",
            ))
            .unwrap();
        store
            .upsert_news_body(red, "cls_content", "完整正文包含芯片产业链", None, None)
            .unwrap();
        store
            .apply_classification(
                &Classification {
                    article_id: red,
                    category: "news.macro.data".to_owned(),
                    importance: 2,
                    sentiment: None,
                    confidence: 0.9,
                    tags: vec![],
                },
                "rule:v1",
            )
            .unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));

        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/data/news?source=cls&cls_category=red&keyword=%E8%8A%AF%E7%89%87",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["items"].as_array().unwrap().len(), 1);
        assert_eq!(payload["items"][0]["id"], red);
        assert_eq!(payload["items"][0]["category"], "news.macro.data");
        assert_eq!(payload["items"][0]["has_body"], true);

        // 3+ characters use the FTS5 trigram index, including body-only hits.
        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/data/news?source=cls&keyword=%E4%BA%A7%E4%B8%9A%E9%93%BE",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["items"][0]["id"], red);

        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/news/telegraph/history?keyword=%E5%8D%8A%E5%AF%BC%E4%BD%93%E5%8A%A0%E7%BA%A2",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);

        store
            .upsert_news_body(red, "cls_content", "完整正文更新为新能源电池", None, None)
            .unwrap();
        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/data/news?source=cls&keyword=%E4%BA%A7%E4%B8%9A%E9%93%BE",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 0);

        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/news/telegraph/history?keyword=%E6%96%B0%E8%83%BD%E6%BA%90",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);

        let (status, _headers, body) =
            get_raw(state.clone(), "/api/data/news?category=news.macro").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["items"][0]["id"], red);

        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/news/telegraph/history?news_category=news.macro",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["items"][0]["id"], red);
        assert_eq!(payload["items"][0]["news_category"], "news.macro.data");

        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/data/news?from=2026-12-22&to=2026-12-22&source=tdx",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["items"][0]["title"], "普通快讯");

        let (status, _headers, body) =
            get_raw(state.clone(), "/api/data/news?cls_category=bogus").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains("invalid_category"));

        let (status, headers, body) =
            get_raw(state.clone(), "/api/data/news?source=cls&format=csv").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/csv"));
        assert!(body.contains(
            "id,published_at,source,scope_key,kind,title,url,category,importance,dataset,summary"
        ));
        assert!(body.contains("半导体加红电报"));
        assert!(body.contains("news.macro.data"));

        let (status, headers, body) =
            get_raw(state.clone(), "/api/export/news?cls_category=red").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(headers
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains(".csv"));
        assert!(body.contains("半导体加红电报"));
        assert!(!body.contains("看盘电报"));

        drop(state);
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn f10_detail_body_returns_title_and_content_by_detail_type_and_record_id() {
        let path = temp_db_path();
        let store = Arc::new(Store::open(&path).unwrap());
        store
            .upsert_stock_detail_body(&StockDetailBodyRow {
                detail_type: "cwfx".to_owned(),
                record_id: "9001".to_owned(),
                title: Some("标题".to_owned()),
                content: Some("详情正文".to_owned()),
                content_hash: Some("hash".to_owned()),
                query_key: "q1:d".to_owned(),
                source: "f10.detail:cwfx".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: Some(7),
                raw_json: r#"{"Title":"标题","Txt":"详情正文"}"#.to_owned(),
            })
            .unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));

        let (status, _headers, body) = get_raw(
            state.clone(),
            "/api/data/f10/detail?detail_type=cwfx&record_id=9001",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["detail_type"], "cwfx");
        assert_eq!(payload["record_id"], "9001");
        assert_eq!(payload["title"], "标题");
        assert_eq!(payload["content"], "详情正文");
        assert_eq!(payload["source"], "f10.detail:cwfx");
        assert_eq!(payload["raw"]["Txt"], "详情正文");

        let (status, _headers, _body) = get_raw(
            state.clone(),
            "/api/data/f10/detail?detail_type=cwfx&record_id=missing",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _headers, _body) =
            get_raw(state.clone(), "/api/data/f10/detail?detail_type=cwfx").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        drop(state);
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
