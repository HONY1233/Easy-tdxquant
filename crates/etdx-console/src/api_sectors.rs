//! Sector Center read/write API.
//!
//! Every GET route is local-only: it reads `sector_*` tables and never sends an
//! upstream request. Only explicit actions (`POST /api/sectors/refresh`,
//! `POST /api/sectors/{sector_id}/refresh`, `GET .../members?refresh=true`,
//! `GET /api/sectors/stock/{code}?refresh=true`) reach a public source, and
//! they go through the single process-wide `SectorRateGate` pacer.

use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use etdx::sector::{self, SectorKind, SectorValidationError};
use etdx_store::{
    CollectionMode, NewTask, SectorAliasRow, SectorCatalogFilter, SectorCatalogRow, SectorCounts,
    SectorFlowPoint, SectorFlowRow, SectorFlowScope, SectorMemberRow, SectorNewsTerm,
    SectorOverviewQuery, SectorOverviewRow, SectorSeriesPoint, SectorSnapshotRow, Store,
    StoreError,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::clock::{days_from_civil, now_epoch, parse_iso_utc, shanghai_date};
use crate::collect::{execute_sector_refresh, SectorRefreshError, SectorRefreshRequest};
use crate::schedule::Schedule;
use crate::server::{audit, require_actor, ApiError, ConsoleState};

const STALE_AFTER_SECONDS: i64 = 72 * 3600;
const STALE_TRADE_LAG_DAYS: i64 = 7;

type SnapshotRowsResult = Result<(Vec<Value>, Option<String>, Option<String>), ApiError>;
type FlowRowsResult = Result<
    (
        Vec<Value>,
        Option<String>,
        Option<String>,
        Option<String>,
        bool,
    ),
    ApiError,
>;
type StockSectorsResult = Result<(Vec<Value>, i64, Vec<String>, Vec<String>), ApiError>;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/sectors", get(catalog))
        .route("/api/sectors/catalog", get(catalog))
        .route("/api/sectors/overview", get(overview))
        .route("/api/sectors/flow-ranking", get(flow_ranking))
        .route("/api/sectors/status", get(status))
        .route(
            "/api/sectors/watchlist",
            get(list_watchlist).post(add_watch),
        )
        .route(
            "/api/sectors/watchlist/{sector_id}",
            axum::routing::delete(remove_watch),
        )
        .route("/api/sectors/tasks", post(create_sector_task))
        .route("/api/sectors/refresh", post(refresh_body))
        .route("/api/sectors/sync", post(refresh_body))
        .route("/api/sectors/{sector_id}/refresh", post(refresh_path))
        .route("/api/sectors/{sector_id}/sync", post(refresh_path))
        .route("/api/sectors/stock/{code}", get(stock_sectors))
        .route("/api/sectors/{sector_id}", get(detail))
        .route("/api/sectors/{sector_id}/members", get(members))
        .route("/api/sectors/{sector_id}/snapshots", get(snapshots))
        .route("/api/sectors/{sector_id}/flows", get(flows))
        .route("/api/sectors/{sector_id}/news", get(news))
        .route(
            "/api/sectors/{sector_id}/aliases",
            get(list_aliases).post(add_alias).delete(remove_alias),
        )
}

// ---------------------------------------------------------------------------
// Generic validation helpers
// ---------------------------------------------------------------------------

/// `^[a-z0-9_]{2,16}:[A-Za-z0-9_.-]{1,64}$` without pulling in a regex crate.
pub(crate) fn valid_sector_id(raw: &str) -> bool {
    let raw = raw.trim();
    let Some((namespace, code)) = raw.split_once(':') else {
        return false;
    };
    (2..=16).contains(&namespace.len())
        && namespace
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && (1..=64).contains(&code.len())
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn parse_sector_id(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if !valid_sector_id(trimmed) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_sector_id",
            format!("invalid sector_id: {trimmed}"),
        ));
    }
    Ok(trimmed.to_owned())
}

fn strict_date(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| index != 4 && index != 7 && !byte.is_ascii_digit())
    {
        return None;
    }
    sector::parse_calendar_date(text).map(|date| date.format("%Y-%m-%d").to_string())
}

fn parse_date_option(value: Option<&str>, name: &str) -> Result<Option<String>, ApiError> {
    match value.map(str::trim).filter(|text| !text.is_empty()) {
        None => Ok(None),
        Some(text) => strict_date(text).map(Some).ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_date",
                format!("{name} must be a valid YYYY-MM-DD date (got {text})"),
            )
        }),
    }
}

fn parse_date_range(
    from: Option<&str>,
    to: Option<&str>,
) -> Result<(Option<String>, Option<String>), ApiError> {
    let from = parse_date_option(from, "from")?;
    let to = parse_date_option(to, "to")?;
    if let (Some(from), Some(to)) = (&from, &to) {
        if from > to {
            return Err(ApiError::bad_request("from must not be after to"));
        }
    }
    Ok((from, to))
}

fn parse_as_of(value: Option<&str>) -> Result<String, ApiError> {
    match parse_date_option(value, "as_of")? {
        Some(date) => Ok(date),
        None => Ok(shanghai_date(now_epoch())),
    }
}

fn parse_days(value: Option<i64>) -> Result<i64, ApiError> {
    let days = value.unwrap_or(7);
    if !(1..=14).contains(&days) {
        return Err(ApiError::bad_request("days must be between 1 and 14"));
    }
    Ok(days)
}

fn parse_limit(value: Option<i64>, default: i64, max: i64, name: &str) -> Result<i64, ApiError> {
    let limit = value.unwrap_or(default);
    if limit < 1 || limit > max {
        return Err(ApiError::bad_request(format!(
            "{name} must be between 1 and {max}"
        )));
    }
    Ok(limit)
}

fn parse_offset(value: Option<i64>) -> Result<i64, ApiError> {
    let offset = value.unwrap_or(0);
    if offset < 0 {
        return Err(ApiError::bad_request("offset must not be negative"));
    }
    Ok(offset)
}

fn parse_flag(value: Option<&str>, name: &str) -> Result<bool, ApiError> {
    match value.map(str::trim).filter(|text| !text.is_empty()) {
        None => Ok(false),
        Some(text) => match text.to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(ApiError::bad_request(format!(
                "{name} must be true/false or 1/0 (got {text})"
            ))),
        },
    }
}

fn store_error(error: StoreError) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "sector_store_error",
        error.to_string(),
    )
}

fn spawn_error(error: tokio::task::JoinError) -> ApiError {
    ApiError::internal(error.to_string())
}

fn days_since_epoch(date: &str) -> Option<i64> {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = date[0..4].parse::<i64>().ok()?;
    let month = date[5..7].parse::<u32>().ok()?;
    let day = date[8..10].parse::<u32>().ok()?;
    Some(days_from_civil(year, month, day))
}

fn compute_stale(
    fetched_at: Option<&str>,
    latest_trade_date: Option<&str>,
    as_of: &str,
    now: i64,
) -> bool {
    if let Some(timestamp) = fetched_at.and_then(parse_iso_utc) {
        if now.saturating_sub(timestamp) > STALE_AFTER_SECONDS {
            return true;
        }
    }
    if let (Some(latest), Some(as_of_days)) = (latest_trade_date, days_since_epoch(as_of)) {
        if let Some(latest_days) = days_since_epoch(latest) {
            if as_of_days.saturating_sub(latest_days) > STALE_TRADE_LAG_DAYS {
                return true;
            }
        }
    }
    false
}

fn max_fetched_at(values: impl Iterator<Item = String>) -> Option<String> {
    values.max()
}

// ---------------------------------------------------------------------------
// JSON projections
// ---------------------------------------------------------------------------

fn catalog_item(store: &Store, row: &SectorCatalogRow, as_of: &str) -> Result<Value, StoreError> {
    let aliases: Vec<String> = store
        .list_sector_aliases(&row.sector_id)?
        .into_iter()
        .map(|alias| alias.alias)
        .collect();
    let watch = store.get_sector_watch(&row.sector_id)?;
    let latest_trade_date = latest_trade_date(store, &row.sector_id, as_of)?;
    Ok(json!({
        "sector_id": row.sector_id,
        "namespace": row.source,
        "sector_code": row.sector_code,
        "sector_name": row.sector_name,
        "category": row.category,
        "level": row.level,
        "parent_id": row.parent_id,
        "member_count": row.member_count,
        "aliases": aliases,
        "watched": watch.is_some(),
        "note": watch.and_then(|entry| entry.note),
        "latest_trade_date": latest_trade_date,
        "fetched_at": row.fetched_at,
    }))
}

fn latest_trade_date(
    store: &Store,
    sector_id: &str,
    as_of: &str,
) -> Result<Option<String>, StoreError> {
    let series = store.list_sector_series(sector_id, as_of, 1, None)?;
    if let Some(point) = series
        .series
        .iter()
        .find(|point| point.index_value.is_some() || point.change_pct.is_some())
        .or_else(|| series.series.first())
    {
        return Ok(Some(point.trade_date.clone()));
    }
    let flow = store.list_sector_flow_series(sector_id, SectorFlowScope::Sector, as_of, 1, None)?;
    Ok(flow.series.first().map(|point| point.trade_date.clone()))
}

fn series_point_json(point: &SectorSeriesPoint) -> Value {
    json!({
        "trade_date": point.trade_date,
        "source": point.source,
        "index_value": point.index_value,
        "change_pct": point.change_pct,
        "change_pct_unit": point.change_pct_unit,
        "turnover_amount": point.turnover_amount,
        "amount_unit": point.amount_unit,
        "up_count": point.up_count,
        "down_count": point.down_count,
        "member_count": point.member_count,
    })
}

fn latest_series_json(point: &SectorSeriesPoint) -> Value {
    json!({
        "trade_date": point.trade_date,
        "source": point.source,
        "index_value": point.index_value,
        "change_pct": point.change_pct,
        "change_pct_unit": point.change_pct_unit,
        "turnover_amount": point.turnover_amount,
        "amount_unit": point.amount_unit,
        "up_count": point.up_count,
        "down_count": point.down_count,
        "member_count": point.member_count,
    })
}

fn flow_point_json(point: &SectorFlowPoint) -> Value {
    json!({
        "trade_date": point.trade_date,
        "source": point.source,
        "stock_code": point.stock_code,
        "main_net": point.main_net,
        "main_net_ratio": point.main_net_ratio,
        "amount_unit": point.amount_unit,
        "ratio_unit": point.ratio_unit,
    })
}

fn snapshot_json(row: &SectorSnapshotRow, include_raw: bool) -> Value {
    let mut value = json!({
        "trade_date": row.trade_date,
        "source": row.source,
        "index_value": row.index_value,
        "change_pct": row.change_pct,
        "change_pct_unit": row.change_pct_unit,
        "turnover_amount": row.turnover_amount,
        "amount_unit": row.amount_unit,
        "turnover_rate": row.turnover_rate,
        "amplitude": row.amplitude,
        "up_count": row.up_count,
        "down_count": row.down_count,
        "member_count": row.member_count,
        "lead_stock_code": row.lead_stock_code,
        "lead_stock_name": row.lead_stock_name,
        "lead_stock_change_pct": row.lead_stock_change_pct,
        "fetched_at": row.fetched_at,
    });
    if include_raw {
        if let Some(map) = value.as_object_mut() {
            map.insert("raw_json".to_owned(), json!(row.raw_json));
        }
    }
    value
}

fn flow_extra(row: &SectorFlowRow) -> Value {
    row.extra_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .unwrap_or(Value::Null)
}

fn flow_json(row: &SectorFlowRow, include_raw: bool) -> Value {
    let mut value = json!({
        "trade_date": row.trade_date,
        "source": row.source,
        "stock_code": row.stock_code,
        "main_net": row.main_net,
        "main_net_ratio": row.main_net_ratio,
        "super_large_net": row.super_large_net,
        "large_net": row.large_net,
        "medium_net": row.medium_net,
        "small_net": row.small_net,
        "main_buy_net": row.main_buy_net,
        "amount_unit": row.amount_unit,
        "ratio_unit": row.ratio_unit,
        "extra": flow_extra(row),
        "fetched_at": row.fetched_at,
    });
    if include_raw {
        if let Some(map) = value.as_object_mut() {
            map.insert("raw_json".to_owned(), json!(row.raw_json));
            map.insert("extra_json".to_owned(), json!(row.extra_json));
        }
    }
    value
}

fn member_json(row: &SectorMemberRow) -> Value {
    json!({
        "stock_code": row.stock_code,
        "stock_name": row.stock_name,
        "exchange": row.exchange,
        "weight": row.weight,
        "in_date": row.in_date,
        "source": row.source,
        "fetched_at": row.fetched_at,
    })
}

fn alias_json(row: &SectorAliasRow) -> Value {
    json!({
        "alias": row.alias,
        "alias_key": row.alias_key,
        "note": row.note,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    })
}

fn units_unknown(latest: Option<&SectorSeriesPoint>, flow: Option<&SectorFlowPoint>) -> bool {
    let latest_unknown = latest
        .is_some_and(|point| point.change_pct_unit == "unknown" || point.amount_unit == "unknown");
    let flow_unknown =
        flow.is_some_and(|point| point.amount_unit == "unknown" || point.ratio_unit == "unknown");
    latest_unknown || flow_unknown
}

fn ensure_catalog(store: &Store, sector_id: &str) -> Result<SectorCatalogRow, ApiError> {
    match store.get_sector_catalog(sector_id) {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_not_found",
            format!("sector {sector_id} does not exist"),
        )),
        Err(error) => Err(store_error(error)),
    }
}

// ---------------------------------------------------------------------------
// GET /api/sectors/overview and /api/sectors/flow-ranking
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct OverviewQuery {
    days: Option<i64>,
    as_of: Option<String>,
    category: Option<String>,
    namespace: Option<String>,
    source: Option<String>,
    q: Option<String>,
    watched: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    sort: Option<String>,
}

async fn overview(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<OverviewQuery>,
) -> Response {
    overview_inner(state, query, None).await
}

async fn flow_ranking(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<OverviewQuery>,
) -> Response {
    overview_inner(state, query, Some("main_net")).await
}

async fn overview_inner(
    state: Arc<ConsoleState>,
    query: OverviewQuery,
    forced_sort: Option<&str>,
) -> Response {
    let days = match parse_days(query.days) {
        Ok(days) => days,
        Err(error) => return error.into_response(),
    };
    let as_of = match parse_as_of(query.as_of.as_deref()) {
        Ok(as_of) => as_of,
        Err(error) => return error.into_response(),
    };
    let limit = match parse_limit(query.limit, 50, 200, "limit") {
        Ok(limit) => limit,
        Err(error) => return error.into_response(),
    };
    let offset = match parse_offset(query.offset) {
        Ok(offset) => offset,
        Err(error) => return error.into_response(),
    };
    let watched = match parse_flag(query.watched.as_deref(), "watched") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let namespace = query
        .namespace
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(namespace) = namespace.as_deref() {
        if !matches!(namespace, "tdx" | "em" | "kph") {
            return ApiError::bad_request(format!(
                "namespace must be tdx, em or kph (got {namespace})"
            ))
            .into_response();
        }
    }
    let sort = forced_sort
        .map(str::to_owned)
        .or_else(|| {
            query
                .sort
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "watched".to_owned());
    if !matches!(
        sort.as_str(),
        "watched" | "name" | "date" | "change_pct" | "main_net"
    ) {
        return ApiError::bad_request(
            "sort must be one of watched, name, date, change_pct, main_net",
        )
        .into_response();
    }
    let query = SectorOverviewQuery {
        days,
        as_of: as_of.clone(),
        category: query
            .category
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        namespace,
        source: query
            .source
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        q: query
            .q
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        watched: watched.then_some(true),
        limit,
        offset,
        sort,
    };
    let store = state.store_handle();
    let now = now_epoch();
    let as_of_for_rows = as_of.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<(Vec<Value>, i64), StoreError> {
        let (rows, total) = store.list_sector_overview(&query)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let catalog = store.get_sector_catalog(&row.sector_id)?;
            items.push(overview_item(
                row,
                catalog.as_ref().map(|entry| entry.fetched_at.as_str()),
                &as_of_for_rows,
                now,
            )?);
        }
        Ok((items, total))
    })
    .await;
    match outcome {
        Ok(Ok((items, total))) => {
            let mut warnings = Vec::new();
            if total == 0 && items.is_empty() {
                warnings.push("本地尚无板块数据，请先运行采集任务或手动刷新".to_owned());
            }
            Json(json!({
                "as_of": as_of,
                "days": days,
                "items": items,
                "total": total,
                "limit": limit,
                "offset": offset,
                "degraded": false,
                "warnings": warnings,
            }))
            .into_response()
        }
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

fn overview_item(
    row: SectorOverviewRow,
    catalog_fetched_at: Option<&str>,
    as_of: &str,
    now: i64,
) -> Result<Value, StoreError> {
    let mut warnings = row.warnings.clone();
    let mixed_source = row.sources.len() > 1;
    if mixed_source {
        warnings.push(format!(
            "mixed_source: 检测到 {} 个来源，图表仅使用单一来源 {}",
            row.sources.len(),
            row.series_source.as_deref().unwrap_or("unknown")
        ));
    }
    if units_unknown(row.latest.as_ref(), row.flow_latest.as_ref()) {
        warnings.push("资金/涨跌幅单位未确认，按原始值展示".to_owned());
    }
    let stale = compute_stale(
        catalog_fetched_at,
        row.latest.as_ref().map(|point| point.trade_date.as_str()),
        as_of,
        now,
    );
    let status = if row.latest.is_none() && row.flow_latest.is_none() {
        "empty"
    } else if stale {
        "stale"
    } else {
        "ok"
    };
    let seven_day: Vec<Value> = row.seven_day.iter().map(series_point_json).collect();
    Ok(json!({
        "sector_id": row.sector_id,
        "namespace": row.namespace,
        "sector_code": row.sector_code,
        "sector_name": row.sector_name,
        "category": row.category,
        "level": row.level,
        "member_count": row.member_count,
        "watched": row.watched,
        "aliases": row.aliases,
        "series_source": row.series_source,
        "chart_metric": row.chart_metric,
        "latest": row.latest.as_ref().map(latest_series_json),
        "seven_day": seven_day,
        "flow_source": row.flow_source,
        "flow_latest": row.flow_latest.as_ref().map(flow_point_json),
        "stale": stale,
        "status": status,
        "fetched_at": catalog_fetched_at,
        "mixed_source": mixed_source,
        "sources": row.sources,
        "warnings": warnings,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/sectors/catalog
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct CatalogQuery {
    category: Option<String>,
    namespace: Option<String>,
    source: Option<String>,
    q: Option<String>,
    watched: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn catalog(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<CatalogQuery>,
) -> Response {
    let limit = match parse_limit(query.limit, 50, 200, "limit") {
        Ok(limit) => limit,
        Err(error) => return error.into_response(),
    };
    let offset = match parse_offset(query.offset) {
        Ok(offset) => offset,
        Err(error) => return error.into_response(),
    };
    let watched = match parse_flag(query.watched.as_deref(), "watched") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let namespace = query
        .namespace
        .or(query.source)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(namespace) = namespace.as_deref() {
        if !matches!(namespace, "tdx" | "em" | "kph") {
            return ApiError::bad_request(format!(
                "namespace must be tdx, em or kph (got {namespace})"
            ))
            .into_response();
        }
    }
    let filter = SectorCatalogFilter {
        category: query
            .category
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        source: namespace,
        q: query
            .q
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        watched_only: watched,
        limit,
        offset,
    };
    let store = state.store_handle();
    let as_of = shanghai_date(now_epoch());
    let outcome = tokio::task::spawn_blocking(move || -> Result<(Vec<Value>, i64), StoreError> {
        let (rows, total) = store.list_sector_catalog(&filter)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(catalog_item(&store, &row, &as_of)?);
        }
        Ok((items, total))
    })
    .await;
    match outcome {
        Ok(Ok((items, total))) => Json(json!({
            "items": items,
            "total": total,
            "limit": limit,
            "offset": offset,
            "degraded": false,
            "warnings": [],
        }))
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// GET /api/sectors/{sector_id}
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct DetailQuery {
    days: Option<i64>,
    as_of: Option<String>,
    source: Option<String>,
    include_raw: Option<String>,
}

async fn detail(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Query(query): Query<DetailQuery>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let days = match parse_days(query.days) {
        Ok(days) => days,
        Err(error) => return error.into_response(),
    };
    let as_of = match parse_as_of(query.as_of.as_deref()) {
        Ok(as_of) => as_of,
        Err(error) => return error.into_response(),
    };
    let include_raw = match parse_flag(query.include_raw.as_deref(), "include_raw") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let source = query
        .source
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let store = state.store_handle();
    let now = now_epoch();
    let outcome = tokio::task::spawn_blocking(move || -> Result<Option<Value>, StoreError> {
        let Some(detail) = store.get_sector_detail(&sector_id)? else {
            return Ok(None);
        };
        let sector = catalog_item(&store, &detail.catalog, &as_of)?;
        let series = store.list_sector_series(&sector_id, &as_of, days, source.as_deref())?;
        let flow = store.list_sector_flow_series(
            &sector_id,
            SectorFlowScope::Sector,
            &as_of,
            days,
            source.as_deref(),
        )?;
        let mut warnings = Vec::new();
        let nonempty_points = series
            .series
            .iter()
            .filter(|point| point.index_value.is_some() || point.change_pct.is_some())
            .count();
        if nonempty_points > 0 && i64::try_from(nonempty_points).unwrap_or(0) < days {
            warnings.push("partial_series".to_owned());
        }
        let sources: Vec<String> = {
            let mut set = std::collections::BTreeSet::new();
            set.extend(series.available_sources.iter().cloned());
            set.extend(flow.available_sources.iter().cloned());
            set.into_iter().collect()
        };
        let mixed_source = sources.len() > 1;
        if mixed_source {
            warnings.push(format!("mixed_source: 检测到 {} 个来源，图表仅使用单一来源 {}", sources.len(), series.series_source.as_deref().unwrap_or("unknown")));
        }
        if units_unknown(series.series.first(), flow.series.first()) {
            warnings.push("资金/涨跌幅单位未确认，按原始值展示".to_owned());
        }
        let latest = series
            .series
            .iter()
            .find(|point| point.index_value.is_some() || point.change_pct.is_some())
            .or_else(|| series.series.first());
        let stale = compute_stale(
            Some(detail.catalog.fetched_at.as_str()),
            latest.map(|point| point.trade_date.as_str()),
            &as_of,
            now,
        );
        let flow_latest = flow.series.first();
        let aliases: Vec<Value> = detail.aliases.iter().map(alias_json).collect();
        let seven_day: Vec<Value> = series.series.iter().map(series_point_json).collect();
        let mut payload = json!({
            "sector": sector,
            "watch": detail.watch.as_ref().map(|watch| json!({"watched": true, "note": watch.note})),
            "aliases": aliases,
            "series_source": series.series_source,
            "latest": latest.map(latest_series_json),
            "chart_metric": series.chart_metric,
            "seven_day": seven_day,
            "flow_source": flow.flow_source,
            "flow_latest": flow_latest.map(flow_point_json),
            "meta": {
                "amount_unit": latest.map(|point| point.amount_unit.clone()).unwrap_or_else(|| "unknown".to_owned()),
                "change_pct_unit": latest.map(|point| point.change_pct_unit.clone()).unwrap_or_else(|| "unknown".to_owned()),
                "ratio_unit": flow_latest.map(|point| point.ratio_unit.clone()).unwrap_or_else(|| "unknown".to_owned()),
                "stale": stale,
                "sources": sources,
                "mixed_source": mixed_source,
                "warnings": warnings,
            },
        });
        if include_raw {
            let snapshot_rows = store.list_sector_snapshots(&sector_id, None, Some(&as_of), 2000)?;
            let selected_dates: HashSet<String> = series
                .series
                .iter()
                .map(|point| point.trade_date.clone())
                .collect();
            let snapshots: Vec<Value> = snapshot_rows
                .iter()
                .filter(|row| selected_dates.contains(&row.trade_date))
                .filter(|row| {
                    series
                        .series_source
                        .as_deref()
                        .is_none_or(|wanted| row.source == wanted)
                })
                .take(days as usize * 4)
                .map(|row| snapshot_json(row, true))
                .collect();
            let flow_dates: HashSet<String> = flow
                .series
                .iter()
                .map(|point| point.trade_date.clone())
                .collect();
            let flow_rows = store.list_sector_flows(
                &sector_id,
                SectorFlowScope::Sector,
                None,
                Some(&as_of),
                2000,
            )?;
            let flows: Vec<Value> = flow_rows
                .iter()
                .filter(|row| flow_dates.contains(&row.trade_date))
                .filter(|row| {
                    flow.flow_source
                        .as_deref()
                        .is_none_or(|wanted| row.source == wanted)
                })
                .take(days as usize * 4)
                .map(|row| flow_json(row, true))
                .collect();
            if let Some(map) = payload.as_object_mut() {
                map.insert(
                    "raw".to_owned(),
                    json!({
                        "catalog_raw_json": detail.catalog.raw_json,
                        "snapshots": snapshots,
                        "flows": flows,
                    }),
                );
            }
        }
        Ok(Some(payload))
    })
    .await;
    match outcome {
        Ok(Ok(Some(payload))) => Json(payload).into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_not_found",
            format!("sector {raw_id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Members / snapshots / flows / news
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct MembersQuery {
    q: Option<String>,
    source: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    refresh: Option<String>,
}

async fn members(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Query(query): Query<MembersQuery>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let limit = match parse_limit(query.limit, 100, 500, "limit") {
        Ok(limit) => limit,
        Err(error) => return error.into_response(),
    };
    let offset = match parse_offset(query.offset) {
        Ok(offset) => offset,
        Err(error) => return error.into_response(),
    };
    let refresh = match parse_flag(query.refresh.as_deref(), "refresh") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let catalog = {
        let store = Arc::clone(&store);
        let lookup = sector_id.clone();
        match tokio::task::spawn_blocking(move || store.get_sector_catalog(&lookup)).await {
            Ok(Ok(Some(row))) => row,
            Ok(Ok(None)) => {
                return ApiError::new(
                    StatusCode::NOT_FOUND,
                    "sector_not_found",
                    format!("sector {sector_id} does not exist"),
                )
                .into_response();
            }
            Ok(Err(error)) => return store_error(error).into_response(),
            Err(error) => return spawn_error(error).into_response(),
        }
    };
    let q = query
        .q
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let filter_source = query
        .source
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let mut degraded = false;
    let mut warnings: Vec<String> = Vec::new();
    if refresh {
        if let Err(response) = ensure_refresh_allowed(&state) {
            return *response;
        }
        let namespace = sector::sector_namespace(&sector_id).unwrap_or_default();
        let resolved = match resolve_members_source(namespace, filter_source.as_deref()) {
            Ok(source) => source,
            Err(error) => return error.into_response(),
        };
        let request = SectorRefreshRequest {
            kind: SectorKind::Members,
            sector_id: Some(sector_id.clone()),
            code: None,
            source: Some(resolved),
            date: None,
            from: None,
            to: None,
            sector_type: None,
            arg: None,
            zs_type: None,
            fallback_name: Some(catalog.sector_name.clone()),
        };
        let context = state.sector_context();
        match execute_sector_refresh(Arc::clone(&store), &context, request).await {
            Ok(outcome) => {
                warnings.extend(outcome.warnings.clone());
                degraded = outcome.degraded;
            }
            Err(error) => {
                if error.code == "sector_cooldown" {
                    return cooldown_response(error.retry_after_ms, error.message);
                }
                if error.code == "sector_budget_exceeded" {
                    return sector_refresh_error_response(error);
                }
                if error.code != "sector_upstream_error" {
                    return sector_refresh_error_response(error);
                }
                // Keep old local data on an upstream failure.
                let probe_store = Arc::clone(&store);
                let probe_id = sector_id.clone();
                let probe_q = q.clone();
                let local_count = match tokio::task::spawn_blocking(move || {
                    probe_store.list_sector_members(&probe_id, probe_q.as_deref(), 1, 0)
                })
                .await
                {
                    Ok(Ok((rows, total))) => {
                        if rows.is_empty() && total == 0 {
                            0
                        } else {
                            total
                        }
                    }
                    _ => 0,
                };
                if local_count == 0 {
                    return sector_refresh_error_response(error);
                }
                degraded = true;
                warnings.push(format!("refresh_failed: {}", error.message));
            }
        }
    }
    let outcome = {
        let store = Arc::clone(&store);
        let sector_id = sector_id.clone();
        let q = q.clone();
        let filter_source = filter_source.clone();
        tokio::task::spawn_blocking(move || -> Result<(Vec<SectorMemberRow>, i64), StoreError> {
            store.list_sector_members_paged(
                &sector_id,
                q.as_deref(),
                filter_source.as_deref(),
                limit,
                offset,
            )
        })
        .await
    };
    let (rows, total) = match outcome {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return store_error(error).into_response(),
        Err(error) => return spawn_error(error).into_response(),
    };
    let stale = compute_stale(
        max_fetched_at(rows.iter().map(|row| row.fetched_at.clone())).as_deref(),
        None,
        &shanghai_date(now_epoch()),
        now_epoch(),
    );
    if rows.is_empty() {
        warnings.push("本地尚无板块成员数据，请先采集成员或显式刷新".to_owned());
    }
    let items: Vec<Value> = rows.iter().map(member_json).collect();
    Json(json!({
        "sector_id": sector_id,
        "sector_name": catalog.sector_name,
        "items": items,
        "total": total,
        "limit": limit,
        "offset": offset,
        "stale": stale,
        "degraded": degraded,
        "warnings": warnings,
    }))
    .into_response()
}

fn resolve_members_source(namespace: &str, requested: Option<&str>) -> Result<String, ApiError> {
    let allowed: &[&str] = match namespace {
        "em" => &["em"],
        "kph" => &["kph"],
        "tdx" => &["tdx"],
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "sector_source_unavailable",
                format!("members refresh is unavailable for namespace {namespace}"),
            )
            .with_hint("仅 em/kph 成员源可用；tdx helper 与 cninfo 尚未启用"));
        }
    };
    if namespace == "tdx" {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "sector_source_unavailable",
            "tdx members helper is disabled",
        )
        .with_hint("成员刷新请使用 em 或 kph 来源"));
    }
    match requested {
        None => Ok(allowed[0].to_owned()),
        Some("cninfo") => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "sector_source_unavailable",
            "cninfo sector_plate source is unverified",
        )),
        Some(source) if allowed.contains(&source) => Ok(source.to_owned()),
        Some(source) if !matches!(source, "f10" | "em" | "kph" | "tdx" | "money_flow.daily") => {
            Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "sector_source_unavailable",
                format!("sector source {source} is unavailable for members"),
            ))
        }
        Some(source) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "sector_source_mismatch",
            format!(
                "members source {source} is not valid for namespace {namespace}; allowed: {}",
                allowed.join(",")
            ),
        )),
    }
}

#[derive(Debug, Deserialize)]
struct MomentsQuery {
    days: Option<i64>,
    as_of: Option<String>,
    from: Option<String>,
    to: Option<String>,
    source: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    include_raw: Option<String>,
}

async fn snapshots(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Query(query): Query<MomentsQuery>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let days = match parse_days(query.days) {
        Ok(days) => days,
        Err(error) => return error.into_response(),
    };
    let as_of = match parse_as_of(query.as_of.as_deref()) {
        Ok(as_of) => as_of,
        Err(error) => return error.into_response(),
    };
    let (from, to) = match parse_date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let limit = match parse_limit(query.limit, 100, 500, "limit") {
        Ok(limit) => limit,
        Err(error) => return error.into_response(),
    };
    let offset = match parse_offset(query.offset) {
        Ok(offset) => offset,
        Err(error) => return error.into_response(),
    };
    let include_raw = match parse_flag(query.include_raw.as_deref(), "include_raw") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let source = query
        .source
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let store = state.store_handle();
    let id = sector_id.clone();
    let as_of_for_query = as_of.clone();
    let outcome = tokio::task::spawn_blocking(move || -> SnapshotRowsResult {
        ensure_catalog(&store, &id)?;
        let explicit_range = from.is_some() || to.is_some();
        let query_to = if explicit_range {
            to.as_deref()
        } else {
            Some(as_of_for_query.as_str())
        };
        let rows = store
            .list_sector_snapshots_windowed(
                &id,
                source.as_deref(),
                from.as_deref(),
                query_to,
                if explicit_range { None } else { Some(days) },
                limit,
                offset,
            )
            .map_err(store_error)?;
        let response_from = from
            .clone()
            .or_else(|| rows.iter().map(|row| row.trade_date.clone()).min());
        let response_to = if explicit_range {
            to.clone()
                .or_else(|| rows.iter().map(|row| row.trade_date.clone()).max())
        } else {
            Some(as_of_for_query.clone())
        };
        let items: Vec<Value> = rows
            .iter()
            .map(|row| snapshot_json(row, include_raw))
            .collect();
        Ok((items, response_from, response_to))
    })
    .await;
    match outcome {
        Ok(Ok((items, from, to))) => {
            let warnings = if items.is_empty() {
                json!(["本地尚无板块快照数据，请先采集快照"])
            } else {
                json!([])
            };
            Json(json!({
                "sector_id": sector_id,
                "from": from,
                "to": to,
                "as_of": as_of,
                "items": items,
                "degraded": false,
                "warnings": warnings,
            }))
            .into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct FlowsQuery {
    scope: Option<String>,
    days: Option<i64>,
    as_of: Option<String>,
    from: Option<String>,
    to: Option<String>,
    source: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    include_raw: Option<String>,
}

async fn flows(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Query(query): Query<FlowsQuery>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let scope_text = query.scope.as_deref().unwrap_or("sector").trim();
    let scope = match scope_text {
        "sector" => SectorFlowScope::Sector,
        "member" => SectorFlowScope::Member,
        other => {
            return ApiError::bad_request(format!("scope must be sector or member (got {other})"))
                .into_response();
        }
    };
    let days = match parse_days(query.days) {
        Ok(days) => days,
        Err(error) => return error.into_response(),
    };
    let as_of = match parse_as_of(query.as_of.as_deref()) {
        Ok(as_of) => as_of,
        Err(error) => return error.into_response(),
    };
    let (from, to) = match parse_date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let limit = match parse_limit(query.limit, 100, 500, "limit") {
        Ok(limit) => limit,
        Err(error) => return error.into_response(),
    };
    let offset = match parse_offset(query.offset) {
        Ok(offset) => offset,
        Err(error) => return error.into_response(),
    };
    let include_raw = match parse_flag(query.include_raw.as_deref(), "include_raw") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let source = query
        .source
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let store = state.store_handle();
    let id = sector_id.clone();
    let as_of_for_query = as_of.clone();
    let outcome = tokio::task::spawn_blocking(move || -> FlowRowsResult {
        ensure_catalog(&store, &id)?;
        let explicit_range = from.is_some() || to.is_some();
        let mut selected_source: Option<String> = None;
        let mut source_missing = false;
        let rows: Vec<SectorFlowRow> = if explicit_range {
            store
                .list_sector_flows_filtered(
                    &id,
                    scope,
                    source.as_deref(),
                    from.as_deref(),
                    to.as_deref(),
                    limit,
                    offset,
                )
                .map_err(store_error)?
        } else {
            let series = store
                .list_sector_flow_series(&id, scope, &as_of_for_query, days, source.as_deref())
                .map_err(store_error)?;
            selected_source = series.flow_source.clone();
            if selected_source.is_none() {
                source_missing = true;
                Vec::new()
            } else {
                let wanted = selected_source.clone().unwrap_or_default();
                let dates: Vec<&str> = series
                    .series
                    .iter()
                    .map(|point| point.trade_date.as_str())
                    .collect();
                let window_from = dates.iter().min().copied();
                let window_to = dates.iter().max().copied();
                if window_from.is_none() {
                    Vec::new()
                } else {
                    store
                        .list_sector_flows_filtered(
                            &id,
                            scope,
                            Some(&wanted),
                            window_from,
                            window_to,
                            limit,
                            offset,
                        )
                        .map_err(store_error)?
                }
            }
        };
        let response_from = from
            .clone()
            .or_else(|| rows.iter().map(|row| row.trade_date.clone()).min());
        let response_to = if explicit_range {
            to.clone()
                .or_else(|| rows.iter().map(|row| row.trade_date.clone()).max())
        } else {
            Some(as_of_for_query.clone())
        };
        let items: Vec<Value> = rows.iter().map(|row| flow_json(row, include_raw)).collect();
        Ok((
            items,
            response_from,
            response_to,
            selected_source,
            source_missing,
        ))
    })
    .await;
    match outcome {
        Ok(Ok((items, from, to, selected_source, source_missing))) => {
            let mut warnings = Vec::new();
            if source_missing {
                warnings.push("本地暂无该来源的资金流数据".to_owned());
            } else if items.is_empty() {
                warnings.push("本地尚无板块资金流数据，请先采集资金流".to_owned());
            }
            Json(json!({
                "sector_id": sector_id,
                "scope": scope.as_str(),
                "from": from,
                "to": to,
                "flow_source": selected_source,
                "items": items,
                "unit_note": "金额单位未确认，按原始值展示，不换算为元",
                "degraded": false,
                "warnings": warnings,
            }))
            .into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct NewsQuery {
    from: Option<String>,
    to: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    keyword: Option<String>,
}

async fn news(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Query(query): Query<NewsQuery>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let (from, to) = match parse_date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let limit = match parse_limit(query.limit, 20, 100, "limit") {
        Ok(limit) => limit,
        Err(error) => return error.into_response(),
    };
    let offset = match parse_offset(query.offset) {
        Ok(offset) => offset,
        Err(error) => return error.into_response(),
    };
    let keyword = query
        .keyword
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let store = state.store_handle();
    let id = sector_id.clone();
    let outcome = tokio::task::spawn_blocking(move || -> StockSectorsResult {
        let detail = store
            .get_sector_detail(&id)
            .map_err(store_error)?
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "sector_not_found",
                    format!("sector {id} does not exist"),
                )
            })?;
        let mut warnings = Vec::new();
        let mut keywords: Vec<String> = Vec::new();
        let mut terms: Vec<SectorNewsTerm> = Vec::new();
        let sector_name = detail.catalog.sector_name.trim().to_owned();
        if sector_name.chars().count() >= 2 {
            keywords.push(sector_name.clone());
            terms.push(SectorNewsTerm::name(sector_name));
        }
        for alias in &detail.aliases {
            let text = alias.alias.trim();
            if text.chars().count() >= 2 && !keywords.iter().any(|entry| entry == text) {
                keywords.push(text.to_owned());
                terms.push(SectorNewsTerm::alias(text));
            }
        }
        if let Some(keyword) = keyword {
            if !keywords.iter().any(|entry| entry == &keyword) {
                keywords.push(keyword.clone());
            }
            terms.push(SectorNewsTerm::alias(keyword));
        }
        let (members, member_total) = store
            .list_sector_members(&id, None, 200, 0)
            .map_err(store_error)?;
        if member_total > 200 {
            warnings.push("members_truncated_to_200".to_owned());
        }
        for member in members {
            terms.push(SectorNewsTerm::stock(member.stock_code));
        }
        if terms.is_empty() {
            warnings.push("本地未检索到相关新闻/电报；可先采集新闻任务或检查别名".to_owned());
            return Ok((Vec::new(), 0, keywords, warnings));
        }
        let (matches, total) = store
            .list_sector_news_matches(&terms, from.as_deref(), to.as_deref(), limit, offset)
            .map_err(store_error)?;
        let items: Vec<Value> = matches
            .iter()
            .map(|item| {
                let stocks: Vec<Value> = item
                    .stocks
                    .iter()
                    .map(|stock| {
                        json!({
                            "code": stock.code,
                            "name": stock.name,
                            "change_percent": stock.change_percent,
                        })
                    })
                    .collect();
                json!({
                    "id": item.id,
                    "source": item.source,
                    "kind": item.kind,
                    "title": item.title,
                    "summary": item.summary,
                    "published_at": item.published_at,
                    "url": item.url,
                    "news_category": item.news_category,
                    "stocks": stocks,
                    "matched_by": item.matched_by,
                })
            })
            .collect();
        if items.is_empty() {
            warnings.push("本地未检索到相关新闻/电报；可先采集新闻任务或检查别名".to_owned());
        }
        Ok((items, total, keywords, warnings))
    })
    .await;
    match outcome {
        Ok(Ok((items, total, keywords, warnings))) => Json(json!({
            "sector_id": sector_id,
            "keywords": keywords,
            "items": items,
            "total": total,
            "limit": limit,
            "offset": offset,
            "degraded": false,
            "warnings": warnings,
        }))
        .into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Watchlist and aliases
// ---------------------------------------------------------------------------

async fn list_watchlist(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let as_of = shanghai_date(now_epoch());
    let outcome = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, StoreError> {
        let mut items = Vec::new();
        for watch in store.list_sector_watch()? {
            let catalog = store.get_sector_catalog(&watch.sector_id)?;
            let latest_trade_date = latest_trade_date(&store, &watch.sector_id, &as_of)?;
            items.push(json!({
                "sector_id": watch.sector_id,
                "sector_code": catalog.as_ref().map(|row| row.sector_code.clone()),
                "sector_name": catalog.as_ref().map(|row| row.sector_name.clone()),
                "category": catalog.as_ref().map(|row| row.category.clone()),
                "note": watch.note,
                "created_at": watch.created_at,
                "updated_at": watch.updated_at,
                "latest_trade_date": latest_trade_date,
            }));
        }
        Ok(items)
    })
    .await;
    match outcome {
        Ok(Ok(items)) => Json(json!({ "items": items })).into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct WatchRequest {
    sector_id: String,
    #[serde(default)]
    note: Option<String>,
}

async fn add_watch(
    State(state): State<Arc<ConsoleState>>,
    Json(body): Json<WatchRequest>,
) -> Response {
    let sector_id = match parse_sector_id(&body.sector_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let note = match normalize_note(body.note.as_deref(), 200) {
        Ok(note) => note,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let outcome = tokio::task::spawn_blocking(
        move || -> Result<Option<(etdx_store::SectorWatchRow, bool)>, StoreError> {
            if store.get_sector_catalog(&sector_id)?.is_none() {
                return Ok(None);
            }
            Ok(Some(store.add_sector_watch(&sector_id, note.as_deref())?))
        },
    )
    .await;
    match outcome {
        Ok(Ok(Some((row, created)))) => {
            audit(
                &state,
                &require_actor(),
                "sector.watchlist.add",
                &format!("sectors/{}", row.sector_id),
                json!({ "sector_id": row.sector_id, "created": created }),
                None,
            );
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (
                status,
                Json(json!({
                    "sector_id": row.sector_id,
                    "note": row.note,
                    "created_at": row.created_at,
                    "updated_at": row.updated_at,
                    "created": created,
                })),
            )
                .into_response()
        }
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_not_found",
            format!("sector {} does not exist", body.sector_id),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

async fn remove_watch(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let target = sector_id.clone();
    match tokio::task::spawn_blocking(move || store.remove_sector_watch(&target)).await {
        Ok(Ok(true)) => {
            audit(
                &state,
                &require_actor(),
                "sector.watchlist.remove",
                &format!("sectors/{sector_id}"),
                json!({ "sector_id": sector_id }),
                None,
            );
            Json(json!({ "sector_id": sector_id, "removed": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_watch_not_found",
            format!("sector {sector_id} is not watched"),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

async fn list_aliases(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let id = sector_id.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<Option<Vec<Value>>, StoreError> {
        if store.get_sector_catalog(&id)?.is_none() {
            return Ok(None);
        }
        Ok(Some(
            store
                .list_sector_aliases(&id)?
                .iter()
                .map(alias_json)
                .collect(),
        ))
    })
    .await;
    match outcome {
        Ok(Ok(Some(items))) => {
            Json(json!({ "sector_id": sector_id, "items": items })).into_response()
        }
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_not_found",
            format!("sector {sector_id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct AliasRequest {
    alias: String,
    #[serde(default)]
    note: Option<String>,
}

fn normalize_alias(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_alias",
            "alias must be 1-64 characters",
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_alias",
            "alias must not contain control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

fn normalize_note(raw: Option<&str>, max_chars: usize) -> Result<Option<String>, ApiError> {
    let Some(text) = raw.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > max_chars {
        return Err(ApiError::bad_request(format!(
            "note must be at most {max_chars} characters"
        )));
    }
    Ok(Some(text.to_owned()))
}

async fn add_alias(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Json(body): Json<AliasRequest>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let alias = match normalize_alias(&body.alias) {
        Ok(alias) => alias,
        Err(error) => return error.into_response(),
    };
    let note = match normalize_note(body.note.as_deref(), 200) {
        Ok(note) => note,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let id = sector_id.clone();
    let alias_for_store = alias.clone();
    let outcome = tokio::task::spawn_blocking(
        move || -> Result<Option<(SectorAliasRow, bool)>, StoreError> {
            if store.get_sector_catalog(&id)?.is_none() {
                return Ok(None);
            }
            Ok(Some(store.add_sector_alias(
                &id,
                &alias_for_store,
                note.as_deref(),
            )?))
        },
    )
    .await;
    match outcome {
        Ok(Ok(Some((row, created)))) => {
            audit(
                &state,
                &require_actor(),
                "sector.alias.add",
                &format!("sectors/{}", row.sector_id),
                json!({
                    "sector_id": row.sector_id,
                    "alias": row.alias,
                    "alias_key": row.alias_key,
                    "created": created,
                }),
                None,
            );
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (
                status,
                Json(json!({
                    "sector_id": row.sector_id,
                    "alias": row.alias,
                    "alias_key": row.alias_key,
                    "note": row.note,
                    "created_at": row.created_at,
                    "updated_at": row.updated_at,
                    "created": created,
                })),
            )
                .into_response()
        }
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_not_found",
            format!("sector {sector_id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct DeleteAliasRequest {
    alias: String,
}

async fn remove_alias(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    Json(body): Json<DeleteAliasRequest>,
) -> Response {
    let sector_id = match parse_sector_id(&raw_id) {
        Ok(sector_id) => sector_id,
        Err(error) => return error.into_response(),
    };
    let alias = match normalize_alias(&body.alias) {
        Ok(alias) => alias,
        Err(error) => return error.into_response(),
    };
    let alias_key = alias.to_lowercase();
    let store = state.store_handle();
    let id = sector_id.clone();
    let key = alias_key.clone();
    match tokio::task::spawn_blocking(move || store.remove_sector_alias(&id, &key)).await {
        Ok(Ok(true)) => {
            audit(
                &state,
                &require_actor(),
                "sector.alias.remove",
                &format!("sectors/{sector_id}"),
                json!({ "sector_id": sector_id, "alias": alias, "alias_key": alias_key }),
                None,
            );
            Json(json!({
                "sector_id": sector_id,
                "alias": alias,
                "alias_key": alias_key,
                "removed": true,
            }))
            .into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "sector_alias_not_found",
            format!("alias {alias} is not registered for {sector_id}"),
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Stock membership and live belongs lookup
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct StockSectorsQuery {
    refresh: Option<String>,
}

async fn stock_sectors(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_code): Path<String>,
    Query(query): Query<StockSectorsQuery>,
) -> Response {
    let Some(code) = sector::normalize_stock_digits(&raw_code) else {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_code",
            format!("invalid stock code: {raw_code}"),
        )
        .into_response();
    };
    let refresh = match parse_flag(query.refresh.as_deref(), "refresh") {
        Ok(flag) => flag,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let lookup = code.clone();
    let local_rows =
        match tokio::task::spawn_blocking(move || store.list_sectors_for_stock(&lookup)).await {
            Ok(Ok(rows)) => rows,
            Ok(Err(error)) => return store_error(error).into_response(),
            Err(error) => return spawn_error(error).into_response(),
        };
    let local_empty = local_rows.is_empty();
    let mut items: Vec<Value> = local_rows
        .iter()
        .map(|row| {
            json!({
                "sector_id": row.sector_id,
                "sector_code": row.sector_code,
                "sector_name": row.sector_name,
                "category": row.category,
                "namespace": row.source,
                "as_of": row.as_of,
            })
        })
        .collect();
    let mut warnings = Vec::new();
    let mut degraded = false;
    let mut source = if local_empty { "empty" } else { "local" }.to_owned();
    if refresh {
        if let Err(response) = ensure_refresh_allowed(&state) {
            return *response;
        }
        match fetch_live_belongs(&state, &code).await {
            Ok(candidates) => {
                let (matched, unmatched) = match_live_sectors(&state, &candidates).await;
                let existing_ids: HashSet<String> = items
                    .iter()
                    .filter_map(|item| item["sector_id"].as_str().map(str::to_owned))
                    .collect();
                for item in matched {
                    let duplicate = item["sector_id"]
                        .as_str()
                        .is_some_and(|id| existing_ids.contains(id));
                    if !duplicate {
                        items.push(item);
                    }
                }
                source = if local_empty { "live" } else { "merged" }.to_owned();
                if unmatched {
                    warnings.push(
                        "东财仅返回单个板块名，未能匹配本地目录；已保留候选名称，未写入成员关系"
                            .to_owned(),
                    );
                }
                if items.is_empty() {
                    warnings.push("东财未返回所属板块".to_owned());
                }
            }
            Err(error) => {
                if is_cooldown_error(&error) {
                    return cooldown_response(None, error.message());
                }
                if local_empty {
                    return error.into_response();
                }
                degraded = true;
                warnings.push(format!("refresh_failed: {}", error.message()));
            }
        }
    }
    if items.is_empty() && !refresh {
        warnings.push(
            "本地尚无所属板块数据；可先采集板块成员，或点击查询东财板块（单次限流）".to_owned(),
        );
    }
    Json(json!({
        "code": code,
        "items": items,
        "source": source,
        "degraded": degraded,
        "warnings": warnings,
    }))
    .into_response()
}

fn ensure_refresh_allowed(state: &ConsoleState) -> Result<(), Box<Response>> {
    let remaining = state.sector_gate().cooldown_remaining_ms();
    if remaining > 0 {
        return Err(Box::new(cooldown_response(
            Some(remaining),
            format!("upstream cooldown active; retry in {remaining}ms"),
        )));
    }
    if !state.sector_refresh_covered() {
        return Err(Box::new(
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "gate_uncovered",
                "sector upstream client is not configured with the shared pacer",
            )
            .with_hint("请检查控制台启动配置与设置页板块限流设置后重启")
            .into_response(),
        ));
    }
    Ok(())
}

async fn fetch_live_belongs(state: &ConsoleState, code: &str) -> Result<Vec<String>, ApiError> {
    let key = format!("em_stock_belongs:{code}");
    let cache = state.sector_cache();
    let gate = state.sector_gate();
    let rpc = state.sector_context().rpc;
    let code_owned = code.to_owned();
    let loaded = cache
        .get_or_load(
            &key,
            etdx::sector::SECTOR_STOCK_BELONGS_TTL,
            || async move {
                let remaining = gate.cooldown_remaining_ms();
                if remaining > 0 {
                    return Err(ApiError::new(
                        StatusCode::TOO_MANY_REQUESTS,
                        "sector_cooldown",
                        format!("upstream cooldown active; retry in {remaining}ms"),
                    ));
                }
                let payload = rpc
                    .call(
                        "market.em_stock_belongs",
                        json!({ "stock_codes": code_owned }),
                    )
                    .await
                    .map_err(belongs_error)?;
                let names: Vec<String> = payload
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| {
                                let stock_code = item.get("stock_code").and_then(Value::as_str);
                                if stock_code.is_some_and(|value| value != code_owned) {
                                    return None;
                                }
                                item.get("sector_name")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|name| !name.is_empty() && *name != "-")
                                    .map(str::to_owned)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(json!({ "names": names }))
            },
        )
        .await;
    match loaded {
        Ok(value) => Ok(value
            .get("names")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()),
        Err(error) => Err(error),
    }
}

fn is_cooldown_error(error: &ApiError) -> bool {
    let message = error.message().to_ascii_lowercase();
    message.contains("cooldown") || message.contains("冷却")
}

fn belongs_error(error: etdx_tools::rpc::RpcError) -> ApiError {
    if matches!(error.status.as_u16(), 403 | 429) {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "sector_cooldown",
            format!("上游限流或冷却 (cooldown)：{}", error.message()),
        )
        .with_hint("稍后再试；不要连续点击刷新")
    } else {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "sector_upstream_error",
            format!("东财个股所属板块查询失败：{}", error.message()),
        )
        .with_hint("本地旧数据保持不变；稍后可重试")
    }
}

async fn match_live_sectors(state: &ConsoleState, candidates: &[String]) -> (Vec<Value>, bool) {
    if candidates.is_empty() {
        return (Vec::new(), false);
    }
    let store = state.store_handle();
    let names = candidates.to_vec();
    let outcome = tokio::task::spawn_blocking(
        move || -> Result<Vec<(String, Option<SectorCatalogRow>)>, StoreError> {
            let (catalog, _) = store.list_sector_catalog(&SectorCatalogFilter {
                limit: 2000,
                offset: 0,
                ..SectorCatalogFilter::default()
            })?;
            let aliases = store.list_all_sector_aliases()?;
            let mut by_name: std::collections::HashMap<String, SectorCatalogRow> =
                std::collections::HashMap::new();
            for row in &catalog {
                by_name.insert(row.sector_name.trim().to_lowercase(), row.clone());
            }
            let mut by_alias: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for alias in aliases {
                by_alias.insert(alias.alias_key.trim().to_lowercase(), alias.sector_id);
            }
            let mut out = Vec::new();
            for name in names {
                let key = name.trim().to_lowercase();
                let matched = by_name.get(&key).cloned().or_else(|| {
                    by_alias.get(&key).and_then(|sector_id| {
                        catalog
                            .iter()
                            .find(|row| &row.sector_id == sector_id)
                            .cloned()
                    })
                });
                out.push((name, matched));
            }
            Ok(out)
        },
    )
    .await;
    let matched = match outcome {
        Ok(Ok(rows)) => rows,
        _ => candidates.iter().map(|name| (name.clone(), None)).collect(),
    };
    let mut unmatched = false;
    let mut items = Vec::new();
    for (name, catalog) in matched {
        match catalog {
            Some(row) => items.push(json!({
                "sector_id": row.sector_id,
                "sector_code": row.sector_code,
                "sector_name": row.sector_name,
                "category": row.category,
                "namespace": row.source,
                "as_of": null,
                "matched": true,
            })),
            None => {
                unmatched = true;
                items.push(json!({
                    "sector_id": null,
                    "sector_code": null,
                    "sector_name": name,
                    "category": null,
                    "namespace": "em",
                    "as_of": null,
                    "matched": false,
                }));
            }
        }
    }
    (items, unmatched)
}

// ---------------------------------------------------------------------------
// POST /api/sectors/refresh, /api/sectors/{sector_id}/refresh
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct SectorRefreshBody {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    sector_id: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    sector_type: Option<String>,
    #[serde(default)]
    arg: Option<String>,
    #[serde(default)]
    zs_type: Option<String>,
}

async fn refresh_body(
    State(state): State<Arc<ConsoleState>>,
    body: Option<Json<SectorRefreshBody>>,
) -> Response {
    let body = body.map(|Json(body)| body).unwrap_or_default();
    do_refresh(&state, None, body).await
}

async fn refresh_path(
    State(state): State<Arc<ConsoleState>>,
    Path(raw_id): Path<String>,
    body: Option<Json<SectorRefreshBody>>,
) -> Response {
    let body = body.map(|Json(body)| body).unwrap_or_default();
    do_refresh(&state, Some(raw_id), body).await
}

fn cooldown_response(retry_after_ms: Option<u64>, message: impl Into<String>) -> Response {
    let message = message.into();
    let mut error = json!({
        "code": "sector_cooldown",
        "message": message,
        "hint": "上游处于冷却期，请等待冷却结束后再试；不要连续重试。",
    });
    if let (Some(ms), Some(map)) = (retry_after_ms, error.as_object_mut()) {
        map.insert("retry_after_ms".to_owned(), json!(ms));
    }
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": error })),
    )
        .into_response();
    if let Some(ms) = retry_after_ms {
        let seconds = ms.div_ceil(1000).max(1);
        if let Ok(value) = axum::http::HeaderValue::from_str(&seconds.to_string()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
    }
    response
}

fn sector_refresh_error_response(error: SectorRefreshError) -> Response {
    let code = error.code;
    match code {
        "sector_cooldown" => cooldown_response(error.retry_after_ms, error.message),
        "sector_budget_exceeded" => ApiError::new(StatusCode::GATEWAY_TIMEOUT, code, error.message)
            .with_hint("已达单次操作预算；已保留已写入部分，稍后再试。")
            .into_response(),
        "sector_upstream_error" => ApiError::new(StatusCode::BAD_GATEWAY, code, error.message)
            .with_hint("上游请求失败；本地旧数据保持不变，稍后可重试。")
            .into_response(),
        "sector_store_error" => {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, code, error.message).into_response()
        }
        "sector_not_in_ranking" => {
            ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, error.message).into_response()
        }
        "sector_not_found" => {
            ApiError::new(StatusCode::NOT_FOUND, code, error.message).into_response()
        }
        _ => ApiError::new(StatusCode::BAD_REQUEST, code, error.message)
            .with_hint("请检查 kind/source/sector_id/date 与来源映射")
            .into_response(),
    }
}

async fn do_refresh(
    state: &Arc<ConsoleState>,
    path_sector_id: Option<String>,
    body: SectorRefreshBody,
) -> Response {
    let kind_text = body.kind.as_deref().unwrap_or_default().trim().to_owned();
    if kind_text.is_empty() {
        return ApiError::bad_request("kind is required").into_response();
    }
    if kind_text == "stock_belongs" {
        if path_sector_id.is_some() {
            return ApiError::bad_request("stock_belongs uses code, not a path sector_id")
                .into_response();
        }
        let raw_code = body.code.as_deref().unwrap_or_default();
        let Some(code) = sector::normalize_stock_digits(raw_code) else {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_code",
                format!("invalid stock code: {raw_code}"),
            )
            .into_response();
        };
        if let Err(response) = ensure_refresh_allowed(state) {
            return *response;
        }
        return match fetch_live_belongs(state, &code).await {
            Ok(candidates) => {
                let (items, unmatched) = match_live_sectors(state, &candidates).await;
                let mut warnings = Vec::new();
                if unmatched {
                    warnings.push(
                        "东财仅返回单个板块名，未能匹配本地目录；已保留候选名称，未写入成员关系"
                            .to_owned(),
                    );
                }
                if items.is_empty() {
                    warnings.push("东财未返回所属板块".to_owned());
                }
                Json(json!({
                    "ok": true,
                    "kind": "stock_belongs",
                    "sector_id": null,
                    "source": "em",
                    "code": code,
                    "items": items,
                    "upserted": { "catalog": 0, "members": 0, "snapshots": 0, "flows": 0 },
                    "degraded": false,
                    "warnings": warnings,
                    "diagnostics": state.sector_gate().diagnostics().to_value(),
                }))
                .into_response()
            }
            Err(error) => {
                if is_cooldown_error(&error) {
                    return cooldown_response(None, error.message());
                }
                error.into_response()
            }
        };
    }
    let Some(kind) = SectorKind::parse(&kind_text) else {
        return ApiError::bad_request(format!("unknown sector refresh kind: {kind_text}"))
            .into_response();
    };
    if kind == SectorKind::MemberFlow {
        return ApiError::bad_request(
            "member_flow is not a refresh kind; create a sector.member_flow task",
        )
        .into_response();
    }
    let body_sector_id = body
        .sector_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let (Some(path), Some(body_id)) = (path_sector_id.as_deref(), body_sector_id.as_deref()) {
        if path.trim() != body_id.trim() {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "sector_id_mismatch",
                format!("path sector_id {path} does not match body sector_id {body_id}"),
            )
            .into_response();
        }
    }
    let raw_sector_id = path_sector_id.or(body_sector_id);
    let sector_id = match raw_sector_id {
        Some(raw) => match parse_sector_id(&raw) {
            Ok(id) => Some(id),
            Err(error) => return error.into_response(),
        },
        None if kind == SectorKind::Catalog => None,
        None => {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_sector_id",
                "sector_id is required",
            )
            .into_response();
        }
    };
    let source = body
        .source
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(id) = sector_id.as_deref() {
        let namespace = sector::sector_namespace(id).unwrap_or_default();
        let resolved = source
            .clone()
            .or_else(|| sector::default_sector_source(kind, namespace).map(str::to_owned));
        if resolved.as_deref() == Some("tdx") {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "sector_source_unavailable",
                format!("tdx source is disabled for {kind_text} refresh"),
            )
            .with_hint("请改用 f10/em/kph 映射对应的来源")
            .into_response();
        }
    } else if source.as_deref() == Some("tdx") {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            "sector_source_unavailable",
            "tdx catalog helper is disabled",
        )
        .into_response();
    }
    let date = match parse_date_option(body.date.as_deref(), "date") {
        Ok(date) => date,
        Err(error) => return error.into_response(),
    };
    let (from, to) = match parse_date_range(body.from.as_deref(), body.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    // Resolve source mapping and validate before checking pacer coverage so
    // illegal combinations always report 400 rather than a configuration error.
    {
        let mut params = Map::new();
        if let Some(source) = source.as_ref() {
            params.insert("source".to_owned(), json!(source));
        }
        if let Some(id) = sector_id.as_ref() {
            params.insert("sector_ids".to_owned(), json!([id]));
        }
        for (key, value) in [("date", &date), ("from", &from), ("to", &to)] {
            if let Some(value) = value {
                params.insert(key.to_owned(), json!(value));
            }
        }
        for (key, value) in [
            ("sector_type", &body.sector_type),
            ("arg", &body.arg),
            ("zs_type", &body.zs_type),
        ] {
            if let Some(value) = value
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                params.insert(key.to_owned(), json!(value));
            }
        }
        let params_value = Value::Object(params);
        if let Err(errors) = sector::validate_sector_task_fields(
            kind.dataset(),
            kind.dataset(),
            &params_value,
            1,
            "full",
        ) {
            return validation_response(&errors);
        }
        if kind == SectorKind::Catalog {
            let resolved = source
                .clone()
                .unwrap_or_else(|| sector::SECTOR_SOURCE_EM.to_owned());
            let has_type = body
                .sector_type
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty());
            if resolved == sector::SECTOR_SOURCE_EM && !has_type {
                return ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "sector_type_required",
                    "em_sectors refresh requires sector_type (industry/concept/region)",
                )
                .with_hint("在请求体提供 sector_type，例如 industry 或 concept")
                .into_response();
            }
        }
    }
    if let Err(response) = ensure_refresh_allowed(state) {
        return *response;
    }
    let fallback_name = {
        let store = state.store_handle();
        match sector_id.clone() {
            Some(id) => tokio::task::spawn_blocking(move || store.get_sector_catalog(&id))
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .map(|row| row.sector_name),
            None => None,
        }
    };
    let request = SectorRefreshRequest {
        kind,
        sector_id: sector_id.clone(),
        code: None,
        source,
        date,
        from,
        to,
        sector_type: body
            .sector_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        arg: body
            .arg
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        zs_type: body
            .zs_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        fallback_name,
    };
    let context = state.sector_context();
    match execute_sector_refresh(state.store_handle(), &context, request).await {
        Ok(outcome) => {
            if (kind == SectorKind::Snapshot || kind == SectorKind::Flow)
                && outcome
                    .warnings
                    .iter()
                    .any(|warning| warning == "kph_target_plate_not_in_ranking")
            {
                return ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "sector_not_in_ranking",
                    format!(
                        "target sector was not in the KPH top-N ranking ({})",
                        outcome.source
                    ),
                )
                .with_hint("仅查询了前 N 名，不做无界扫描；请稍后重试或改用其他来源")
                .into_response();
            }
            Json(json!({
                "ok": outcome.ok,
                "kind": outcome.kind,
                "sector_id": outcome.sector_id,
                "source": outcome.source,
                "upserted": {
                    "catalog": outcome.upserted.catalog,
                    "members": outcome.upserted.members,
                    "snapshots": outcome.upserted.snapshots,
                    "flows": outcome.upserted.flows,
                },
                "degraded": outcome.degraded,
                "warnings": outcome.warnings,
                "diagnostics": outcome.diagnostics,
            }))
            .into_response()
        }
        Err(error) => sector_refresh_error_response(error),
    }
}

// ---------------------------------------------------------------------------
// POST /api/sectors/tasks
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct SectorTaskRequest {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    sector_ids: Vec<String>,
    #[serde(default)]
    codes: Vec<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    sector_type: Option<String>,
    #[serde(default)]
    arg: Option<String>,
    #[serde(default)]
    zs_type: Option<String>,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    schedule_kind: String,
    #[serde(default)]
    schedule_expr: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    max_records: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default = "default_concurrency")]
    concurrency: i64,
}

fn default_true() -> bool {
    true
}

fn default_concurrency() -> i64 {
    1
}

fn default_max_records(kind: SectorKind) -> i64 {
    match kind {
        SectorKind::Catalog | SectorKind::Members | SectorKind::Flow => 5_000,
        SectorKind::Snapshot => 1_000,
        SectorKind::MemberFlow => 200,
    }
}

fn validation_response(errors: &[SectorValidationError]) -> Response {
    match errors.first() {
        Some(first) => {
            let mut error =
                ApiError::new(StatusCode::BAD_REQUEST, first.code, first.message.clone());
            if let Some(hint) = &first.hint {
                error = error.with_hint(hint.clone());
            }
            error.into_response()
        }
        None => ApiError::bad_request("invalid sector task").into_response(),
    }
}

fn task_summary(task: &etdx_store::CollectionTask, created: bool) -> Value {
    json!({
        "id": task.id,
        "name": task.name,
        "dataset": task.dataset,
        "method": task.method,
        "params": task.params,
        "enabled": task.enabled,
        "schedule_kind": task.schedule_kind,
        "schedule_expr": task.schedule_expr,
        "mode": task.mode,
        "max_records": task.max_records,
        "created": created,
    })
}

async fn create_sector_task(
    State(state): State<Arc<ConsoleState>>,
    Json(body): Json<SectorTaskRequest>,
) -> Response {
    let Some(kind) = SectorKind::parse(&body.kind) else {
        return ApiError::bad_request(format!("unknown sector task kind: {}", body.kind))
            .into_response();
    };
    let schedule_kind = body.schedule_kind.trim();
    let schedule_kind = if schedule_kind.is_empty() {
        "manual"
    } else {
        schedule_kind
    };
    if let Err(error) = Schedule::parse(schedule_kind, body.schedule_expr.as_deref()) {
        return ApiError::bad_request(format!("schedule: {error}")).into_response();
    }
    let mode_text = body
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("full");
    let Ok(mode) = CollectionMode::from_str(mode_text) else {
        return ApiError::bad_request(format!(
            "mode must be one of full, incremental, backfill, refresh (got {mode_text})"
        ))
        .into_response();
    };
    let date = match parse_date_option(body.date.as_deref(), "date") {
        Ok(date) => date,
        Err(error) => return error.into_response(),
    };
    let (from, to) = match parse_date_range(body.from.as_deref(), body.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    if mode == CollectionMode::Backfill && date.is_none() && from.is_none() && to.is_none() {
        return ApiError::bad_request("backfill requires date or from/to").into_response();
    }
    let source = body
        .source
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let sector_ids: Vec<String> = body
        .sector_ids
        .iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect();
    let mut codes: Vec<String> = Vec::new();
    for raw in &body.codes {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let Some(code) = sector::normalize_stock_digits(raw) else {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_code",
                format!("invalid stock code: {raw}"),
            )
            .into_response();
        };
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    let mut params = Map::new();
    match kind {
        SectorKind::Catalog => {
            params.insert(
                "source".to_owned(),
                json!(source
                    .clone()
                    .unwrap_or_else(|| sector::SECTOR_SOURCE_EM.to_owned())),
            );
            params.insert("categories".to_owned(), json!(body.categories));
            if !sector_ids.is_empty() {
                params.insert("sector_ids".to_owned(), json!(sector_ids));
            }
            if !codes.is_empty() {
                params.insert("codes".to_owned(), json!(codes));
            }
            params.insert("date".to_owned(), json!(date));
            if let Some(value) = &body.sector_type {
                params.insert("sector_type".to_owned(), json!(value.trim()));
            }
        }
        SectorKind::Members => {
            params.insert("source".to_owned(), json!(source));
            params.insert("sector_ids".to_owned(), json!(sector_ids));
            params.insert("date".to_owned(), json!(date));
        }
        SectorKind::Snapshot | SectorKind::Flow => {
            params.insert("source".to_owned(), json!(source));
            params.insert("sector_ids".to_owned(), json!(sector_ids));
            params.insert("codes".to_owned(), json!(codes));
            params.insert("date".to_owned(), json!(date));
            if let Some(value) = &body.sector_type {
                params.insert("sector_type".to_owned(), json!(value.trim()));
            }
            if kind == SectorKind::Flow {
                if let Some(value) = &body.arg {
                    params.insert("arg".to_owned(), json!(value.trim()));
                }
            }
        }
        SectorKind::MemberFlow => {
            params.insert(
                "source".to_owned(),
                json!(source.unwrap_or_else(|| sector::SECTOR_SOURCE_MONEY_FLOW.to_owned())),
            );
            params.insert("codes".to_owned(), json!(codes));
            params.insert("sector_ids".to_owned(), json!(sector_ids));
            params.insert("date".to_owned(), json!(date));
        }
    }
    if let Some(value) = from.as_ref() {
        params.insert("from".to_owned(), json!(value));
    }
    if let Some(value) = to.as_ref() {
        params.insert("to".to_owned(), json!(value));
    }
    if let Some(value) = body
        .zs_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        params.insert("zs_type".to_owned(), json!(value));
    }
    let params = Value::Object(params);
    let dataset = kind.dataset().to_owned();
    // tdx helpers are not verified/enabled yet; reject them explicitly rather
    // than letting a task fail silently at execution time.
    {
        let requested_source = params.get("source").and_then(Value::as_str);
        let resolved_sources: Vec<&str> = match kind {
            SectorKind::Catalog => vec![requested_source.unwrap_or(sector::SECTOR_SOURCE_EM)],
            SectorKind::Members => {
                let mut sources = Vec::new();
                if let Some(source) = requested_source {
                    sources.push(source);
                }
                for raw in params
                    .get("sector_ids")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default()
                {
                    if let Some(namespace) = sector::sector_namespace(raw) {
                        if let Some(source) = sector::default_sector_source(kind, namespace) {
                            sources.push(source);
                        }
                    }
                }
                sources
            }
            _ => Vec::new(),
        };
        if resolved_sources.contains(&"tdx") {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "sector_source_unavailable",
                "tdx sector helper source is disabled",
            )
            .with_hint("请使用 em 或 kph 来源；tdx 仅作为 F10 快照/资金流的 namespace")
            .into_response();
        }
    }
    if let Err(errors) = sector::validate_sector_task_fields(
        &dataset,
        &dataset,
        &params,
        body.concurrency,
        mode.as_str(),
    ) {
        return validation_response(&errors);
    }
    let max_records = match body.max_records {
        Some(value) if value < 1 => {
            return ApiError::bad_request("max_records must be positive").into_response();
        }
        Some(value) => Some(value),
        None => Some(default_max_records(kind)),
    };
    let store = state.store_handle();
    let mut task = NewTask::new(
        body.name
            .clone()
            .unwrap_or_else(|| format!("板块{} · {}", kind.as_str(), dataset)),
        7709,
        dataset.clone(),
        dataset.clone(),
        params.clone(),
        mode,
    );
    task.mode = mode;
    task.shard_size = 1;
    task.concurrency = 1;
    task.timeout_ms = 15_000;
    task.retry = 0;
    task.schedule_kind = schedule_kind.to_owned();
    task.schedule_expr = body
        .schedule_expr
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    task.max_records = max_records;
    let params_for_dedupe = params.clone();
    let request_sector_ids: Vec<String> = params_for_dedupe
        .get("sector_ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let request_codes: Vec<String> = params_for_dedupe
        .get("codes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let request_source = params_for_dedupe
        .get("source")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let body_enabled = body.enabled;
    let audit_source = request_source.clone();
    let audit_sector_ids = request_sector_ids.clone();
    let audit_codes = request_codes.clone();
    let outcome = tokio::task::spawn_blocking(
        move || -> Result<(etdx_store::CollectionTask, bool), ApiError> {
            // Non-catalog sector tasks must reference an existing catalog row.
            if kind != SectorKind::Catalog {
                for sector_id in params_for_dedupe
                    .get("sector_ids")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default()
                {
                    if store
                        .get_sector_catalog(sector_id)
                        .map_err(store_error)?
                        .is_none()
                    {
                        return Err(ApiError::new(
                            StatusCode::NOT_FOUND,
                            "sector_not_found",
                            format!("sector {sector_id} does not exist"),
                        ));
                    }
                }
            }
            let existing = store.list_tasks().map_err(store_error)?;
            let mut wanted_sectors = request_sector_ids.clone();
            wanted_sectors.sort();
            let mut wanted_codes = request_codes.clone();
            wanted_codes.sort();
            for task in existing {
                if task.dataset != dataset && task.method != dataset {
                    continue;
                }
                let source = task
                    .params
                    .get("source")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if source != request_source {
                    continue;
                }
                let mut sectors: Vec<String> = task
                    .params
                    .get("sector_ids")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                sectors.sort();
                let mut task_codes: Vec<String> = task
                    .params
                    .get("codes")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                task_codes.sort();
                if sectors == wanted_sectors && task_codes == wanted_codes {
                    return Ok((task, false));
                }
            }
            let id = store
                .create_task(&task)
                .map_err(|error| ApiError::bad_request(error.to_string()))?;
            if !body_enabled {
                store.set_task_enabled(id, false).map_err(store_error)?;
            }
            let mut created = store.get_task(id).map_err(store_error)?.ok_or_else(|| {
                ApiError::internal(format!("created task {id} could not be loaded"))
            })?;
            created.enabled = body_enabled;
            Ok((created, true))
        },
    )
    .await;
    match outcome {
        Ok(Ok((task, created))) => {
            if created {
                audit(
                    &state,
                    &require_actor(),
                    "sector.task.create",
                    &format!("collection_tasks/{}", task.id),
                    json!({
                        "id": task.id,
                        "dataset": task.dataset,
                        "source": audit_source,
                        "sector_ids": audit_sector_ids,
                        "codes": audit_codes,
                    }),
                    None,
                );
            }
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (status, Json(task_summary(&task, created))).into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => spawn_error(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// GET /api/sectors/status
// ---------------------------------------------------------------------------

async fn status(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let counts = match tokio::task::spawn_blocking(move || store.sector_counts()).await {
        Ok(Ok(counts)) => counts,
        Ok(Err(error)) => return store_error(error).into_response(),
        Err(error) => return spawn_error(error).into_response(),
    };
    let diagnostics = state.sector_gate().diagnostics();
    let cache = state.sector_cache().stats();
    let counts = SectorCounts {
        catalog: counts.catalog,
        members: counts.members,
        snapshots: counts.snapshots,
        flows: counts.flows,
        watchlist: counts.watchlist,
        aliases: counts.aliases,
        last_snapshot_at: counts.last_snapshot_at,
        last_flow_at: counts.last_flow_at,
    };
    Json(json!({
        "min_interval_ms": diagnostics.min_interval_ms,
        "jitter_percent": diagnostics.jitter_percent,
        "max_retries": diagnostics.max_retries,
        "retry_base_delay_ms": diagnostics.retry_base_delay_ms,
        "cooldown_ms": diagnostics.cooldown_ms,
        "timeout_ms": diagnostics.timeout_ms,
        "operation_budget_ms": diagnostics.operation_budget_ms,
        "requests_started": diagnostics.requests_started,
        "completed_requests": diagnostics.completed_requests,
        "retries": diagnostics.retries,
        "consecutive_failures": diagnostics.consecutive_failures,
        "cooldown_remaining_ms": diagnostics.cooldown_remaining_ms,
        "last_success_at": diagnostics.last_success_at,
        "last_error_at": diagnostics.last_error_at,
        "last_error": diagnostics.last_error,
        "cache_entries": cache.entries,
        "cache_hits": cache.hits,
        "cache_misses": cache.misses,
        "cache_coalesced": cache.coalesced,
        "counts": {
            "catalog": counts.catalog,
            "members": counts.members,
            "snapshots": counts.snapshots,
            "flows": counts.flows,
            "watchlist": counts.watchlist,
            "aliases": counts.aliases,
        },
        "last_snapshot_at": counts.last_snapshot_at,
        "last_flow_at": counts.last_flow_at,
        "sources": {
            "tdx": "disabled",
            "em": "available",
            "kph": "available",
            "cninfo": "unverified",
        },
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Mutex;
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Method, Request};
    use etdx_store::model::NewsStock;
    use etdx_store::{
        NewsArticleInput, SectorCatalogRow, SectorFlowRow, SectorMemberRow, SectorSnapshotRow,
        Store,
    };
    use serde_json::json;
    use tower::ServiceExt;

    use super::*;
    use crate::clock::{format_iso_utc, now_epoch, shanghai_date};

    #[derive(Clone)]
    struct MockSectorRpc {
        calls: Arc<Mutex<Vec<(String, Value)>>>,
        response: Value,
        error: Option<String>,
    }

    impl MockSectorRpc {
        fn new(response: Value) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                response,
                error: None,
            }
        }

        fn failing(message: &str) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                response: Value::Null,
                error: Some(message.to_owned()),
            }
        }
    }

    impl crate::collect::SectorRpc for MockSectorRpc {
        fn call<'a>(
            &'a self,
            method: &'a str,
            params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, etdx_tools::rpc::RpcError>> + Send + 'a>>
        {
            self.calls.lock().unwrap().push((method.to_owned(), params));
            let response = self.response.clone();
            let error = self.error.clone();
            Box::pin(async move {
                match error {
                    Some(message) => Err(etdx_tools::rpc::RpcError::internal(message)),
                    None => Ok(response),
                }
            })
        }
    }

    fn now_iso() -> String {
        format_iso_utc(now_epoch())
    }

    fn days_ago(days: i64) -> String {
        shanghai_date(now_epoch() - days * 86_400)
    }

    fn seed_store() -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let fetched_at = now_iso();
        for (sector_id, source, code, name, category, members) in [
            ("tdx:880472", "tdx", "880472", "证券", "industry", 1_i64),
            ("em:BK0475", "em", "BK0475", "券商", "industry", 1_i64),
        ] {
            store
                .upsert_sector_catalog(&SectorCatalogRow {
                    sector_id: sector_id.to_owned(),
                    source: source.to_owned(),
                    sector_code: code.to_owned(),
                    sector_name: name.to_owned(),
                    category: category.to_owned(),
                    level: None,
                    parent_id: None,
                    member_count: Some(members),
                    raw_json: Some("{\"raw\":true}".to_owned()),
                    fetched_at: fetched_at.clone(),
                    run_id: None,
                })
                .unwrap();
        }
        store
            .replace_sector_members(
                "tdx:880472",
                "f10",
                &[SectorMemberRow {
                    sector_id: "tdx:880472".to_owned(),
                    stock_code: "600030".to_owned(),
                    stock_name: Some("中信证券".to_owned()),
                    exchange: Some("sh".to_owned()),
                    weight: None,
                    in_date: None,
                    source: "f10".to_owned(),
                    raw_json: None,
                    fetched_at: fetched_at.clone(),
                    run_id: None,
                }],
            )
            .unwrap();
        let snapshot = |sector_id: &str, date: &str, source: &str, index: f64, pct: Option<f64>| {
            SectorSnapshotRow {
                sector_id: sector_id.to_owned(),
                trade_date: date.to_owned(),
                source: source.to_owned(),
                index_value: Some(index),
                change_pct: pct,
                change_pct_unit: "unknown".to_owned(),
                turnover_amount: Some(12_219_684_864.0),
                amount_unit: "unknown".to_owned(),
                turnover_rate: None,
                amplitude: None,
                up_count: Some(5),
                down_count: Some(42),
                member_count: Some(49),
                lead_stock_code: None,
                lead_stock_name: None,
                lead_stock_change_pct: None,
                raw_json: Some("{\"N002\":1}".to_owned()),
                fetched_at: fetched_at.clone(),
                run_id: None,
            }
        };
        for row in [
            snapshot("tdx:880472", &days_ago(1), "f10", 1373.92, None),
            snapshot("tdx:880472", &days_ago(2), "f10", 1360.0, None),
            snapshot("tdx:880472", &days_ago(1), "em", 1370.0, None),
            snapshot("em:BK0475", &days_ago(1), "em", 1000.0, Some(1.5)),
        ] {
            store.upsert_sector_snapshot(&row).unwrap();
        }
        for (sector_id, date, source, stock_code, main_net, extra) in [
            (
                "tdx:880472",
                days_ago(1),
                "f10",
                "",
                -983_676_674.0,
                Some("{\"N006\":-2253107477,\"N007\":-8645699961}"),
            ),
            ("tdx:880472", days_ago(2), "f10", "", -100.0, None),
            ("tdx:880472", days_ago(1), "f10", "600030", 12_345.5, None),
            (
                "tdx:880472",
                days_ago(1),
                "money_flow.daily",
                "600030",
                999.0,
                None,
            ),
            ("em:BK0475", days_ago(1), "em", "", 100_000.0, None),
        ] {
            store
                .upsert_sector_flow(&SectorFlowRow {
                    sector_id: sector_id.to_owned(),
                    trade_date: date,
                    source: source.to_owned(),
                    stock_code: stock_code.to_owned(),
                    main_net: Some(main_net),
                    main_net_ratio: None,
                    super_large_net: None,
                    large_net: None,
                    medium_net: None,
                    small_net: None,
                    main_buy_net: None,
                    amount_unit: "unknown".to_owned(),
                    ratio_unit: "unknown".to_owned(),
                    extra_json: extra.map(str::to_owned),
                    raw_json: Some("{}".to_owned()),
                    fetched_at: fetched_at.clone(),
                    run_id: None,
                })
                .unwrap();
        }
        store
            .add_sector_watch("tdx:880472", Some("主线观察"))
            .unwrap();
        store
            .add_sector_alias("tdx:880472", "券商", Some("常用简称"))
            .unwrap();
        let mut article = NewsArticleInput::new(
            "news.telegraph",
            "cls",
            "market",
            "all",
            "telegraph",
            "rec-1",
            "article-1",
            "券商板块午后走强",
        );
        article.published_at = Some(format!("{} 16:42:00", days_ago(1)));
        article.summary = Some("证券板块拉升".to_owned());
        article.url = Some("https://example.test/a".to_owned());
        article.stocks = vec![NewsStock {
            code: "600030".to_owned(),
            name: "中信证券".to_owned(),
            change_percent: None,
        }];
        store.upsert_news_article(&article).unwrap();
        store
    }

    async fn call_json(
        state: &Arc<ConsoleState>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:8787");
        let body = match body {
            Some(value) => {
                builder = builder.header("content-type", "application/json");
                Body::from(serde_json::to_vec(&value).unwrap())
            }
            None => Body::empty(),
        };
        let response = crate::server::router(Arc::clone(state))
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    async fn call_csv(state: &Arc<ConsoleState>, uri: &str) -> (StatusCode, String) {
        let response = crate::server::router(Arc::clone(state))
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn overview_keeps_single_source_series_and_never_fills_missing_days() {
        let store = seed_store();
        let state = crate::server::test_console_state(store);
        let as_of = days_ago(1);
        let (status, body) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/overview?days=7&as_of={as_of}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["days"], 7);
        assert_eq!(body["total"], 2);
        assert_eq!(body["degraded"], false);
        let items = body["items"].as_array().unwrap();
        let tdx = items
            .iter()
            .find(|item| item["sector_id"] == "tdx:880472")
            .unwrap();
        assert_eq!(tdx["series_source"], "f10");
        assert_eq!(tdx["chart_metric"], "index_value");
        assert_eq!(tdx["seven_day"].as_array().unwrap().len(), 2);
        for point in tdx["seven_day"].as_array().unwrap() {
            assert_eq!(point["source"], "f10");
            assert!(point["trade_date"] != days_ago(3));
        }
        assert_eq!(tdx["latest"]["trade_date"], as_of);
        assert_eq!(tdx["flow_source"], "f10");
        assert_eq!(tdx["flow_latest"]["main_net"], -983_676_674.0);
        assert_eq!(tdx["mixed_source"], true);
        assert_eq!(tdx["status"], "ok");
        assert!(tdx["fetched_at"].is_string());
        let warnings: Vec<&str> = tdx["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(warnings.contains(&"partial_series"));
        assert!(warnings.iter().any(|w| w.contains("mixed_source")));
        assert!(warnings.iter().any(|w| w.contains("资金/涨跌幅单位未确认")));

        // Flow ranking uses the same single-source latest flow values.
        let (status, ranking) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/flow-ranking?days=7&as_of={as_of}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{ranking}");
        let ranked = ranking["items"].as_array().unwrap();
        assert_eq!(ranked[0]["sector_id"], "em:BK0475");
        assert_eq!(ranked[1]["sector_id"], "tdx:880472");

        // Empty database is still HTTP 200 with an actionable warning.
        let empty_state =
            crate::server::test_console_state(Arc::new(Store::open_in_memory().unwrap()));
        let (status, empty) =
            call_json(&empty_state, Method::GET, "/api/sectors/overview", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["items"].as_array().unwrap().len(), 0);
        assert!(empty["warnings"][0]
            .as_str()
            .unwrap()
            .contains("本地尚无板块数据"));

        for uri in [
            "/api/sectors/overview?days=0",
            "/api/sectors/overview?days=15",
            "/api/sectors/overview?limit=201",
            "/api/sectors/overview?offset=-1",
            "/api/sectors/overview?sort=bad",
            "/api/sectors/overview?as_of=2026/12/23",
            "/api/sectors/overview?namespace=cninfo",
        ] {
            let (status, error) = call_json(&state, Method::GET, uri, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {error}");
        }
    }

    #[tokio::test]
    async fn catalog_detail_members_snapshots_flows_and_news_read_local_tables() {
        let store = seed_store();
        let state = crate::server::test_console_state(store);
        let as_of = days_ago(1);

        let (status, catalog) = call_json(&state, Method::GET, "/api/sectors", None).await;
        assert_eq!(status, StatusCode::OK, "{catalog}");
        assert_eq!(catalog["total"], 2);
        let (status, filtered) = call_json(
            &state,
            Method::GET,
            "/api/sectors/catalog?q=%E5%88%B8%E5%95%86&watched=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{filtered}");
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["items"][0]["sector_id"], "tdx:880472");
        assert_eq!(filtered["items"][0]["aliases"][0], "券商");
        assert_eq!(filtered["items"][0]["watched"], true);
        assert_eq!(filtered["items"][0]["latest_trade_date"], as_of);

        let (status, detail) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472?as_of={as_of}&days=7&include_raw=true"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["sector"]["sector_name"], "证券");
        assert_eq!(detail["watch"]["watched"], true);
        assert_eq!(detail["watch"]["note"], "主线观察");
        assert_eq!(detail["aliases"][0]["alias"], "券商");
        assert_eq!(detail["series_source"], "f10");
        assert_eq!(detail["seven_day"].as_array().unwrap().len(), 2);
        assert_eq!(detail["flow_source"], "f10");
        assert_eq!(detail["meta"]["amount_unit"], "unknown");
        assert_eq!(detail["meta"]["stale"], false);
        assert!(detail["raw"]["snapshots"].as_array().unwrap().len() >= 2);
        assert!(detail["raw"]["snapshots"][0]["raw_json"].is_string());

        let (status, missing) =
            call_json(&state, Method::GET, "/api/sectors/tdx:000000", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing["error"]["code"], "sector_not_found");
        let (status, invalid) = call_json(&state, Method::GET, "/api/sectors/Bad:1", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(invalid["error"]["code"], "invalid_sector_id");

        let (status, members) = call_json(
            &state,
            Method::GET,
            "/api/sectors/tdx:880472/members?q=%E4%B8%AD%E4%BF%A1",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{members}");
        assert_eq!(members["total"], 1);
        assert_eq!(members["items"][0]["stock_code"], "600030");
        let (status, no_members) = call_json(
            &state,
            Method::GET,
            "/api/sectors/tdx:880472/members?source=em",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(no_members["total"], 0);
        assert!(!no_members["warnings"].as_array().unwrap().is_empty());

        let (status, snapshots) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472/snapshots?as_of={as_of}&days=7&include_raw=true"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{snapshots}");
        let rows = snapshots["items"].as_array().unwrap();
        assert!(rows.len() >= 3, "{snapshots}");
        assert!(rows.iter().all(|row| row["raw_json"].is_string()));
        let (status, f10_only) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472/snapshots?as_of={as_of}&days=7&source=f10"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(f10_only["items"].as_array().unwrap().len(), 2);
        let (status, ranged) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472/snapshots?from={as_of}&to={as_of}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ranged["items"].as_array().unwrap().len(), 2);

        let (status, flows) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472/flows?scope=sector&as_of={as_of}&days=7"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{flows}");
        assert_eq!(flows["scope"], "sector");
        assert_eq!(flows["flow_source"], "f10");
        assert_eq!(flows["items"].as_array().unwrap().len(), 2);
        assert_eq!(flows["items"][0]["extra"]["N006"], -2253107477.0);
        assert!(flows["unit_note"].as_str().unwrap().contains("不换算为元"));
        let (status, member_flows) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472/flows?scope=member&as_of={as_of}&days=7"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(member_flows["flow_source"], "f10");
        assert_eq!(member_flows["items"][0]["stock_code"], "600030");
        assert_eq!(member_flows["items"].as_array().unwrap().len(), 1);
        let (status, missing_source) = call_json(
            &state,
            Method::GET,
            &format!("/api/sectors/tdx:880472/flows?as_of={as_of}&source=kph"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(missing_source["items"].as_array().unwrap().len(), 0);
        assert!(!missing_source["warnings"].as_array().unwrap().is_empty());

        let (status, news) = call_json(
            &state,
            Method::GET,
            &format!(
                "/api/sectors/tdx:880472/news?from={}&to={}",
                days_ago(3),
                days_ago(0)
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{news}");
        assert_eq!(news["total"], 1);
        assert_eq!(news["items"][0]["title"], "券商板块午后走强");
        assert_eq!(news["items"][0]["matched_by"], "alias:券商");
        assert_eq!(news["items"][0]["stocks"][0]["code"], "600030");
        assert!(news["items"][0].get("content").is_none());
        let keywords: Vec<&str> = news["keywords"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(keywords.contains(&"证券"));
        assert!(keywords.contains(&"券商"));
    }

    #[tokio::test]
    async fn watchlist_and_alias_crud_handle_unicode_and_body_delete() {
        let state = crate::server::test_console_state(seed_store());
        let (status, watch) = call_json(&state, Method::GET, "/api/sectors/watchlist", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(watch["items"].as_array().unwrap().len(), 1);

        let (status, created) = call_json(
            &state,
            Method::POST,
            "/api/sectors/watchlist",
            Some(json!({"sector_id": "em:BK0475", "note": "  跟踪  "})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["created"], true);
        assert_eq!(created["note"], "跟踪");
        let (status, updated) = call_json(
            &state,
            Method::POST,
            "/api/sectors/watchlist",
            Some(json!({"sector_id": "em:BK0475"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["created"], false);
        assert_eq!(updated["note"], Value::Null);

        let (status, unknown) = call_json(
            &state,
            Method::POST,
            "/api/sectors/watchlist",
            Some(json!({"sector_id": "em:missing"})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(unknown["error"]["code"], "sector_not_found");
        let (status, _) = call_json(
            &state,
            Method::POST,
            "/api/sectors/watchlist",
            Some(json!({"sector_id": "bad id"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, long_note) = call_json(
            &state,
            Method::POST,
            "/api/sectors/watchlist",
            Some(json!({"sector_id": "em:BK0475", "note": "x".repeat(201)})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{long_note}");

        let (status, removed) = call_json(
            &state,
            Method::DELETE,
            "/api/sectors/watchlist/em:BK0475",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(removed["removed"], true);
        let (status, missing) = call_json(
            &state,
            Method::DELETE,
            "/api/sectors/watchlist/em:BK0475",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing["error"]["code"], "sector_watch_not_found");

        let (status, list) =
            call_json(&state, Method::GET, "/api/sectors/tdx:880472/aliases", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["items"][0]["alias"], "券商");

        let tricky = "券商/龙头🚀";
        let (status, added) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tdx:880472/aliases",
            Some(json!({"alias": tricky, "note": "复杂别名"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{added}");
        assert_eq!(added["alias"], tricky);
        assert_eq!(added["alias_key"], tricky.to_lowercase());
        assert_eq!(added["note"], "复杂别名");
        let (status, again) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tdx:880472/aliases",
            Some(json!({"alias": " 券商/龙头🚀 "})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(again["created"], false);

        for bad in ["", &"x".repeat(65), "bad\nline"] {
            let (status, error) = call_json(
                &state,
                Method::POST,
                "/api/sectors/tdx:880472/aliases",
                Some(json!({"alias": bad})),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {error}");
        }

        let (status, deleted) = call_json(
            &state,
            Method::DELETE,
            "/api/sectors/tdx:880472/aliases",
            Some(json!({"alias": tricky})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{deleted}");
        assert_eq!(deleted["removed"], true);
        let (status, missing_alias) = call_json(
            &state,
            Method::DELETE,
            "/api/sectors/tdx:880472/aliases",
            Some(json!({"alias": tricky})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing_alias["error"]["code"], "sector_alias_not_found");
    }

    #[tokio::test]
    async fn stock_sectors_prefers_local_and_refresh_is_cached_and_rate_gated() {
        let store = seed_store();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let (status, local) =
            call_json(&state, Method::GET, "/api/sectors/stock/600030", None).await;
        assert_eq!(status, StatusCode::OK, "{local}");
        assert_eq!(local["source"], "local");
        assert_eq!(local["items"][0]["sector_id"], "tdx:880472");
        assert_eq!(local["items"][0]["namespace"], "tdx");

        let (status, invalid) =
            call_json(&state, Method::GET, "/api/sectors/stock/abc", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(invalid["error"]["code"], "invalid_code");

        let (status, empty) =
            call_json(&state, Method::GET, "/api/sectors/stock/000001", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["source"], "empty");
        assert_eq!(empty["items"].as_array().unwrap().len(), 0);

        // No paced client and no RPC override: never send a request.
        let (status, uncovered) = call_json(
            &state,
            Method::GET,
            "/api/sectors/stock/000001?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(uncovered["error"]["code"], "gate_uncovered");

        let rpc = MockSectorRpc::new(json!({
            "items": [{"stock_code": "000001", "stock_name": "平安银行", "sector_name": "券商"}]
        }));
        let calls = Arc::clone(&rpc.calls);
        let mock_state = crate::server::test_console_state_with_sector_rpc(
            Arc::new(Store::open_in_memory().unwrap()),
            rpc,
        );
        // The empty store has no catalog; seed it before refreshing.
        mock_state
            .store()
            .upsert_sector_catalog(&SectorCatalogRow {
                sector_id: "tdx:880472".to_owned(),
                source: "tdx".to_owned(),
                sector_code: "880472".to_owned(),
                sector_name: "证券".to_owned(),
                category: "industry".to_owned(),
                level: None,
                parent_id: None,
                member_count: Some(1),
                raw_json: None,
                fetched_at: now_iso(),
                run_id: None,
            })
            .unwrap();
        mock_state
            .store()
            .add_sector_alias("tdx:880472", "券商", None)
            .unwrap();
        let (status, live) = call_json(
            &mock_state,
            Method::GET,
            "/api/sectors/stock/000001?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{live}");
        assert_eq!(live["source"], "live");
        assert_eq!(live["items"][0]["sector_id"], "tdx:880472");
        assert_eq!(live["items"][0]["matched"], true);
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(calls.lock().unwrap()[0].0, "market.em_stock_belongs");

        // Second call within TTL is served by the single-flight cache.
        let (status, cached) = call_json(
            &mock_state,
            Method::GET,
            "/api/sectors/stock/000001?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cached}");
        assert_eq!(calls.lock().unwrap().len(), 1);
        let stats = mock_state.sector_cache().stats();
        assert_eq!(stats.misses, 1);
        assert!(stats.hits >= 1);

        // Cooldown refuses before any new request.
        mock_state
            .sector_gate()
            .start_cooldown(Duration::from_secs(60));
        let (status, cooldown) = call_json(
            &mock_state,
            Method::GET,
            "/api/sectors/stock/000001?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(cooldown["error"]["code"], "sector_cooldown");
        assert_eq!(calls.lock().unwrap().len(), 1);

        // An unmatched Eastmoney name is preserved as a candidate with warning.
        let unmatched_rpc = MockSectorRpc::new(json!({
            "items": [{"stock_code": "000002", "stock_name": "万科A", "sector_name": "房地产"}]
        }));
        let unmatched_state = crate::server::test_console_state_with_sector_rpc(
            Arc::new(Store::open_in_memory().unwrap()),
            unmatched_rpc,
        );
        let (status, unmatched) = call_json(
            &unmatched_state,
            Method::GET,
            "/api/sectors/stock/000002?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{unmatched}");
        assert_eq!(unmatched["source"], "live");
        assert_eq!(unmatched["items"][0]["sector_id"], Value::Null);
        assert_eq!(unmatched["items"][0]["sector_name"], "房地产");
        assert!(unmatched["warnings"][0]
            .as_str()
            .unwrap()
            .contains("东财仅返回单个板块名"));
    }

    #[tokio::test]
    async fn sector_task_creation_validates_sources_and_deduplicates() {
        let state = crate::server::test_console_state(seed_store());

        let (status, f10_catalog) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "catalog", "source": "f10"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            f10_catalog["error"]["code"],
            "sector_catalog_f10_unsupported"
        );

        let (status, tdx_catalog) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "catalog", "source": "tdx", "categories": ["概念"]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(tdx_catalog["error"]["code"], "sector_source_unavailable");

        let (status, missing_type) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "catalog", "source": "em", "categories": ["industry"]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{missing_type}");
        assert_eq!(missing_type["error"]["code"], "sector_type_required");

        let (status, catalog) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({
                "kind": "catalog",
                "source": "em",
                "sector_type": "concept",
                "categories": ["industry"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{catalog}");
        assert_eq!(catalog["created"], true);
        assert_eq!(catalog["dataset"], "sector.catalog");
        assert_eq!(catalog["method"], "sector.catalog");
        assert_eq!(catalog["params"]["source"], "em");
        assert_eq!(catalog["params"]["sector_type"], "concept");
        let task_id = catalog["id"].as_i64().unwrap();
        let stored = state.store().get_task(task_id).unwrap().unwrap();
        assert_eq!(stored.concurrency, 1);
        assert_eq!(stored.shard_size, 1);
        assert_eq!(stored.timeout_ms, 15_000);
        assert_eq!(stored.port, 7709);
        assert_eq!(stored.mode, CollectionMode::Full);

        let (status, duplicate) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({
                "kind": "catalog",
                "source": "em",
                "sector_type": "concept",
                "categories": []
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{duplicate}");
        assert_eq!(duplicate["created"], false);
        assert_eq!(duplicate["id"], catalog["id"]);

        let (status, snapshot) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "snapshot", "source": "f10", "sector_ids": ["tdx:880472"]})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{snapshot}");
        assert_eq!(snapshot["dataset"], "sector.snapshot");
        let (status, snapshot_again) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "snapshot", "source": "f10", "sector_ids": ["tdx:880472"]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(snapshot_again["created"], false);
        assert_eq!(snapshot_again["id"], snapshot["id"]);

        let (status, mismatch) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "snapshot", "source": "em", "sector_ids": ["tdx:880472"]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(mismatch["error"]["code"], "sector_source_mismatch");

        let (status, missing_catalog) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "snapshot", "source": "em", "sector_ids": ["em:missing"]})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(missing_catalog["error"]["code"], "sector_not_found");

        let (status, backfill) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({
                "kind": "snapshot",
                "source": "f10",
                "sector_ids": ["tdx:880472"],
                "date": "2026-12-20",
                "mode": "backfill"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(backfill["error"]["code"], "sector_backfill_unsupported");

        let (status, tdx_members) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "members", "sector_ids": ["tdx:880472"]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(tdx_members["error"]["code"], "sector_source_unavailable");

        let (status, member_flow) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "member_flow", "codes": ["600030"]})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{member_flow}");
        let stored = state
            .store()
            .get_task(member_flow["id"].as_i64().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(stored.max_records, Some(200));
        assert_eq!(stored.params["source"], "money_flow.daily");
        let (status, empty) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "member_flow", "codes": []})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(empty["error"]["code"], "codes_required");

        let too_many: Vec<String> = (0..21)
            .map(|index| format!("{:06}", 600000 + index))
            .collect();
        let (status, limited) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({"kind": "member_flow", "codes": too_many})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(limited["error"]["code"], "sector_limit_exceeded");

        // Generic task create/update share the same sector validator.
        let (status, generic) = call_json(
            &state,
            Method::POST,
            "/api/tasks",
            Some(json!({
                "name": "generic sector",
                "dataset": "sector.snapshot",
                "method": "sector.snapshot",
                "params": {"source": "f10", "sector_ids": ["tdx:880472"]},
                "concurrency": 2
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{generic}");
        assert_eq!(generic["error"]["code"], "sector_concurrency_invalid");
    }

    #[tokio::test]
    async fn refresh_endpoints_write_typed_rows_and_map_errors() {
        let store = seed_store();
        let today_number = days_ago(1).replace('-', "").parse::<i64>().unwrap();
        let response = json!({
            "result_sets": [{
                "rows": [{
                    "N001": today_number,
                    "N002": 1373.92,
                    "N003": 12219684864_i64,
                    "N004": 5,
                    "N005": 42
                }]
            }]
        });
        let rpc = MockSectorRpc::new(response);
        let calls = Arc::clone(&rpc.calls);
        let state = crate::server::test_console_state_with_sector_rpc(Arc::clone(&store), rpc);

        let (status, refreshed) = call_json(
            &state,
            Method::POST,
            "/api/sectors/refresh",
            Some(json!({"kind": "snapshot", "sector_id": "tdx:880472", "source": "f10"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{refreshed}");
        assert_eq!(refreshed["ok"], true);
        assert_eq!(refreshed["kind"], "snapshot");
        assert_eq!(refreshed["source"], "f10");
        assert_eq!(refreshed["upserted"]["snapshots"], 1);
        assert_eq!(refreshed["upserted"]["catalog"], 1);
        assert!(refreshed["diagnostics"].is_object());
        let calls_now = calls.lock().unwrap().clone();
        assert_eq!(calls_now.len(), 1);
        assert_eq!(calls_now[0].0, "f10.market_report");
        assert_eq!(calls_now[0].1["section"], "board_trading");
        let snapshots = store
            .list_sector_snapshots("tdx:880472", None, None, 10)
            .unwrap();
        assert!(snapshots
            .iter()
            .any(|row| row.trade_date == days_ago(1) && row.index_value == Some(1373.92)));

        // Path version with matching sector_id behaves the same.
        let (status, path_refresh) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tdx:880472/refresh",
            Some(json!({"kind": "snapshot", "source": "f10"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path_refresh}");
        let (status, mismatch) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tdx:880472/refresh",
            Some(json!({"kind": "snapshot", "sector_id": "em:BK0475", "source": "f10"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(mismatch["error"]["code"], "sector_id_mismatch");

        for (body, code) in [
            (
                json!({"kind": "snapshot", "sector_id": "tdx:880472", "source": "em"}),
                "sector_source_mismatch",
            ),
            (
                json!({"kind": "snapshot", "sector_id": "tdx:880472", "source": "f10", "date": "2026-12-20"}),
                "sector_backfill_unsupported",
            ),
            (
                json!({"kind": "members", "sector_id": "tdx:880472"}),
                "sector_source_unavailable",
            ),
            (
                json!({"kind": "catalog", "source": "em"}),
                "sector_type_required",
            ),
            (
                json!({"kind": "member_flow", "sector_id": "tdx:880472"}),
                "invalid_request",
            ),
        ] {
            let (status, error) =
                call_json(&state, Method::POST, "/api/sectors/refresh", Some(body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
            assert_eq!(error["error"]["code"], code, "{error}");
        }

        // Member refresh through em_sector_stocks replaces only that sector's members.
        let member_rpc = MockSectorRpc::new(json!({
            "items": [{"stock_code": "000001", "stock_name": "平安银行"}]
        }));
        let member_calls = Arc::clone(&member_rpc.calls);
        let member_store = seed_store();
        let member_state = crate::server::test_console_state_with_sector_rpc(
            Arc::clone(&member_store),
            member_rpc,
        );
        let (status, members) = call_json(
            &member_state,
            Method::GET,
            "/api/sectors/em:BK0475/members?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{members}");
        assert_eq!(members["total"], 1);
        assert_eq!(members["items"][0]["stock_code"], "000001");
        assert_eq!(members["items"][0]["source"], "em");
        let calls_now = member_calls.lock().unwrap().clone();
        assert_eq!(calls_now[0].0, "market.em_sector_stocks");
        assert_eq!(calls_now[0].1["sector_code"], "BK0475");
        let (status, mismatch) = call_json(
            &member_state,
            Method::GET,
            "/api/sectors/em:BK0475/members?refresh=true&source=f10",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(mismatch["error"]["code"], "sector_source_mismatch");

        // Upstream failure keeps local rows and marks degraded; empty local is 502.
        let degraded_store = seed_store();
        degraded_store
            .replace_sector_members(
                "em:BK0475",
                "em",
                &[SectorMemberRow {
                    sector_id: "em:BK0475".to_owned(),
                    stock_code: "000001".to_owned(),
                    stock_name: Some("平安银行".to_owned()),
                    exchange: Some("sz".to_owned()),
                    weight: None,
                    in_date: None,
                    source: "em".to_owned(),
                    raw_json: None,
                    fetched_at: now_iso(),
                    run_id: None,
                }],
            )
            .unwrap();
        let failing_state = crate::server::test_console_state_with_sector_rpc(
            degraded_store,
            MockSectorRpc::failing("boom"),
        );
        let (status, degraded) = call_json(
            &failing_state,
            Method::GET,
            "/api/sectors/em:BK0475/members?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{degraded}");
        assert_eq!(degraded["degraded"], true);
        assert!(degraded["warnings"][0]
            .as_str()
            .unwrap()
            .contains("refresh_failed"));
        let empty_store = Arc::new(Store::open_in_memory().unwrap());
        let empty_state = crate::server::test_console_state_with_sector_rpc(
            empty_store,
            MockSectorRpc::failing("boom"),
        );
        empty_state
            .store()
            .upsert_sector_catalog(&SectorCatalogRow {
                sector_id: "em:BK0475".to_owned(),
                source: "em".to_owned(),
                sector_code: "BK0475".to_owned(),
                sector_name: "券商".to_owned(),
                category: "industry".to_owned(),
                level: None,
                parent_id: None,
                member_count: None,
                raw_json: None,
                fetched_at: now_iso(),
                run_id: None,
            })
            .unwrap();
        let (status, upstream) = call_json(
            &empty_state,
            Method::GET,
            "/api/sectors/em:BK0475/members?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(upstream["error"]["code"], "sector_upstream_error");

        // Cooldown is 429 and sends no request.
        let cooldown_rpc = MockSectorRpc::new(json!({}));
        let cooldown_calls = Arc::clone(&cooldown_rpc.calls);
        let cooldown_state =
            crate::server::test_console_state_with_sector_rpc(seed_store(), cooldown_rpc);
        cooldown_state
            .sector_gate()
            .start_cooldown(Duration::from_secs(60));
        let (status, cooldown) = call_json(
            &cooldown_state,
            Method::POST,
            "/api/sectors/refresh",
            Some(json!({"kind": "snapshot", "sector_id": "tdx:880472", "source": "f10"})),
        )
        .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(cooldown["error"]["code"], "sector_cooldown");
        assert!(cooldown["error"]["retry_after_ms"].as_u64().unwrap() > 0);
        assert_eq!(cooldown_calls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn status_and_exports_reflect_local_counts_and_units() {
        let store = seed_store();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let (status, body) = call_json(&state, Method::GET, "/api/sectors/status", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["min_interval_ms"], 5000);
        assert_eq!(body["jitter_percent"], 20);
        assert_eq!(body["max_retries"], 1);
        assert_eq!(body["cooldown_ms"], 1_800_000);
        assert_eq!(body["timeout_ms"], 15_000);
        assert_eq!(body["operation_budget_ms"], 90_000);
        assert_eq!(body["counts"]["catalog"], 2);
        assert_eq!(body["counts"]["members"], 1);
        assert_eq!(body["counts"]["snapshots"], 4);
        assert_eq!(body["counts"]["flows"], 5);
        assert_eq!(body["counts"]["watchlist"], 1);
        assert_eq!(body["counts"]["aliases"], 1);
        assert_eq!(body["sources"]["cninfo"], "unverified");
        assert_eq!(body["sources"]["tdx"], "disabled");
        assert!(body["last_snapshot_at"].is_string());
        assert_eq!(body["cache_entries"], 0);

        let as_of = days_ago(1);
        let (status, catalog_csv) = call_csv(&state, "/api/export/sectors").await;
        assert_eq!(status, StatusCode::OK, "{catalog_csv}");
        assert!(catalog_csv.starts_with(
            "sector_id,namespace,sector_code,sector_name,category,level,parent_id,member_count,fetched_at,run_id"
        ));
        assert!(catalog_csv.contains("tdx:880472,tdx,880472,证券,industry,,,1,"));
        assert!(catalog_csv.contains(",,"));

        let (status, members_csv) =
            call_csv(&state, "/api/export/sector-members?sector_id=tdx:880472").await;
        assert_eq!(status, StatusCode::OK, "{members_csv}");
        assert!(members_csv.contains("tdx:880472,600030,中信证券,sh,,,f10,"));

        let (status, snapshots_csv) = call_csv(
            &state,
            &format!(
                "/api/export/sector-snapshots?sector_id=tdx:880472&source=f10&from={as_of}&to={as_of}"
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{snapshots_csv}");
        assert!(snapshots_csv.contains("tdx:880472,"));
        assert!(snapshots_csv.contains("1373.92"));
        assert!(snapshots_csv.contains(",unknown,"));

        let (status, flows_csv) = call_csv(
            &state,
            &format!(
                "/api/export/sector-flows?sector_id=tdx:880472&scope=member&from={as_of}&to={as_of}"
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{flows_csv}");
        assert!(flows_csv.contains("600030,12345.5"));
        assert!(flows_csv.contains("money_flow.daily"));
        let (status, sector_flows_csv) = call_csv(
            &state,
            &format!(
                "/api/export/sector-flows?sector_id=tdx:880472&scope=sector&source=f10&from={as_of}&to={as_of}"
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{sector_flows_csv}");
        assert!(
            sector_flows_csv.contains("\"{\"\"N006\"\":-2253107477,\"\"N007\"\":-8645699961}\"")
        );

        let (status, watch_csv) = call_csv(&state, "/api/export/sector-watchlist").await;
        assert_eq!(status, StatusCode::OK, "{watch_csv}");
        assert!(watch_csv.contains("tdx:880472,主线观察,"));
        let (status, alias_csv) = call_csv(&state, "/api/export/sector-aliases").await;
        assert_eq!(status, StatusCode::OK, "{alias_csv}");
        assert!(alias_csv.contains("券商,券商,tdx:880472,常用简称,"));

        let (status, bad) = call_csv(
            &state,
            "/api/export/sector-flows?sector_id=bad&scope=member",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(bad.contains("invalid_sector_id"));

        // Egress switch closes the export surface.
        store.set_setting("egress.csv.enabled", "false").unwrap();
        state.reload_egress();
        let (status, _) = call_csv(&state, "/api/export/sectors").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn launched_sector_task_uses_the_sector_execution_context() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let today_number = days_ago(1).replace('-', "").parse::<i64>().unwrap();
        let rpc = MockSectorRpc::new(json!({
            "result_sets": [{
                "rows": [{
                    "N001": today_number,
                    "N002": 1373.92,
                    "N003": 12219684864_i64,
                    "N004": 5,
                    "N005": 42
                }]
            }]
        }));
        let calls = Arc::clone(&rpc.calls);
        let state = crate::server::test_console_state_with_sector_rpc(Arc::clone(&store), rpc);
        state
            .store()
            .upsert_sector_catalog(&SectorCatalogRow {
                sector_id: "tdx:880472".to_owned(),
                source: "tdx".to_owned(),
                sector_code: "880472".to_owned(),
                sector_name: "证券".to_owned(),
                category: "industry".to_owned(),
                level: None,
                parent_id: None,
                member_count: Some(1),
                raw_json: None,
                fetched_at: now_iso(),
                run_id: None,
            })
            .unwrap();
        let (status, created) = call_json(
            &state,
            Method::POST,
            "/api/sectors/tasks",
            Some(json!({
                "kind": "snapshot",
                "source": "f10",
                "sector_ids": ["tdx:880472"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let task_id = created["id"].as_i64().unwrap();
        let (status, started) = call_json(
            &state,
            Method::POST,
            &format!("/api/tasks/{task_id}/run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{started}");
        let mut finished = false;
        for _ in 0..100 {
            let runs = store.recent_runs(10).unwrap();
            if let Some(run) = runs.iter().find(|run| run.task_id == task_id) {
                if run.status.as_str() != "running" {
                    assert_eq!(run.status.as_str(), "success", "{:?}", run.error);
                    finished = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(finished, "sector task did not finish in time");
        assert_eq!(calls.lock().unwrap()[0].0, "f10.market_report");
        let snapshots = store
            .list_sector_snapshots("tdx:880472", None, None, 10)
            .unwrap();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].index_value, Some(1373.92));
    }

    #[tokio::test]
    async fn snapshots_respect_as_of_and_large_member_flow_lists_page_in_sql() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let fetched_at = "2026-12-24T00:00:00.000Z".to_owned();
        store
            .upsert_sector_catalog(&SectorCatalogRow {
                sector_id: "tdx:880472".to_owned(),
                source: "tdx".to_owned(),
                sector_code: "880472".to_owned(),
                sector_name: "证券".to_owned(),
                category: "industry".to_owned(),
                level: None,
                parent_id: None,
                member_count: Some(2006),
                raw_json: None,
                fetched_at: now_iso(),
                run_id: None,
            })
            .unwrap();
        for (date, index) in [("2026-12-23", 100.0), ("2026-12-25", 999.0)] {
            store
                .upsert_sector_snapshot(&SectorSnapshotRow {
                    sector_id: "tdx:880472".to_owned(),
                    trade_date: date.to_owned(),
                    source: "f10".to_owned(),
                    index_value: Some(index),
                    change_pct: None,
                    change_pct_unit: "unknown".to_owned(),
                    turnover_amount: None,
                    amount_unit: "unknown".to_owned(),
                    turnover_rate: None,
                    amplitude: None,
                    up_count: None,
                    down_count: None,
                    member_count: None,
                    lead_stock_code: None,
                    lead_stock_name: None,
                    lead_stock_change_pct: None,
                    raw_json: None,
                    fetched_at: fetched_at.clone(),
                    run_id: None,
                })
                .unwrap();
        }
        let f10_members: Vec<SectorMemberRow> = (0..2005)
            .map(|index| SectorMemberRow {
                sector_id: "tdx:880472".to_owned(),
                stock_code: format!("{:06}", 600000 + index),
                stock_name: Some("F10".to_owned()),
                exchange: Some("sh".to_owned()),
                weight: None,
                in_date: None,
                source: "f10".to_owned(),
                raw_json: None,
                fetched_at: fetched_at.clone(),
                run_id: None,
            })
            .collect();
        store
            .replace_sector_members("tdx:880472", "f10", &f10_members)
            .unwrap();
        store
            .replace_sector_members(
                "tdx:880472",
                "em",
                &[SectorMemberRow {
                    sector_id: "tdx:880472".to_owned(),
                    stock_code: "000001".to_owned(),
                    stock_name: Some("平安银行".to_owned()),
                    exchange: Some("sz".to_owned()),
                    weight: None,
                    in_date: None,
                    source: "em".to_owned(),
                    raw_json: None,
                    fetched_at: fetched_at.clone(),
                    run_id: None,
                }],
            )
            .unwrap();
        for stock in 0..300 {
            for day in 17..=23 {
                store
                    .upsert_sector_flow(&SectorFlowRow {
                        sector_id: "tdx:880472".to_owned(),
                        trade_date: format!("2026-12-{day:02}"),
                        source: "money_flow.daily".to_owned(),
                        stock_code: format!("{:06}", 600000 + stock),
                        main_net: Some(1.0),
                        main_net_ratio: None,
                        super_large_net: None,
                        large_net: None,
                        medium_net: None,
                        small_net: None,
                        main_buy_net: None,
                        amount_unit: "unknown".to_owned(),
                        ratio_unit: "percentage_points".to_owned(),
                        extra_json: None,
                        raw_json: None,
                        fetched_at: fetched_at.clone(),
                        run_id: None,
                    })
                    .unwrap();
            }
        }
        let state = crate::server::test_console_state(Arc::clone(&store));

        let (status, snapshots) = call_json(
            &state,
            Method::GET,
            "/api/sectors/tdx:880472/snapshots?as_of=2026-12-23&days=7",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{snapshots}");
        let rows = snapshots["items"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{snapshots}");
        assert_eq!(rows[0]["trade_date"], "2026-12-23");
        assert_eq!(snapshots["to"], "2026-12-23");

        let (status, em_members) = call_json(
            &state,
            Method::GET,
            "/api/sectors/tdx:880472/members?source=em",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{em_members}");
        assert_eq!(em_members["total"], 1, "{em_members}");
        assert_eq!(em_members["items"][0]["stock_code"], "000001");
        let (status, tail_members) = call_json(
            &state,
            Method::GET,
            "/api/sectors/tdx:880472/members?source=f10&limit=10&offset=2000",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{tail_members}");
        assert_eq!(tail_members["total"], 2005, "{tail_members}");
        assert_eq!(tail_members["items"].as_array().unwrap().len(), 5);

        let (status, flows) = call_json(
            &state,
            Method::GET,
            "/api/sectors/tdx:880472/flows?scope=member&as_of=2026-12-23&days=7&limit=10&offset=2095",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{flows}");
        let flow_items = flows["items"].as_array().unwrap();
        assert_eq!(flow_items.len(), 5, "{flows}");
        assert!(flow_items
            .iter()
            .all(|row| row["trade_date"] == "2026-12-17"));
    }
}
