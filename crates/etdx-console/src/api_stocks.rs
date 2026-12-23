//! Stock lookup for the "我的数据" page.
//!
//! Two kinds of data meet here:
//!
//! - The code → name index comes from the gateway (`codes.latest_stock_list`).
//!   It is cached for ten minutes because scanning the whole market is not
//!   something a search box should do per keystroke.
//! - The per-security summary and the market-wide completeness read local
//!   SQLite only, so they still work when the gateway is unreachable.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use etdx_store::{
    StockBusinessCompositionRow, StockBuybackRow, StockCapitalChangeRow, StockDividendRow,
    StockFinancialMetricRow, StockFinancialPeriodRow, StockFinancialStatementRow, StockProfileRow,
    StockRestrictedDetailRow, StockRestrictedListingRow, StockShareCapitalRow,
    StockShareholderCountRow, StockValuationSnapshotRow, Store,
};

use crate::server::{ApiError, ConsoleState};
use crate::stock_data::{
    normalized_date, rebuild_stock_projection, FINANCIAL_REPORT_TYPES, STOCK_NORMALIZER_VERSION,
};

const INDEX_TTL: Duration = Duration::from_secs(600);
const COVERAGE_TTL: Duration = Duration::from_secs(60);
const STALE_AFTER_DAYS: i64 = 7;

#[derive(Clone)]
struct Stock {
    code: String,
    name: String,
}

/// Cached code → name list. `None` means "never fetched successfully".
#[derive(Default)]
pub struct StockIndex {
    entries: Mutex<Option<(Instant, Vec<Stock>)>>,
}

impl StockIndex {
    pub fn new() -> Self {
        Self::default()
    }

    fn fresh(&self) -> Option<Vec<Stock>> {
        let guard = self.lock();
        guard
            .as_ref()
            .and_then(|(at, list)| (at.elapsed() < INDEX_TTL).then(|| list.clone()))
    }

    fn store(&self, list: Vec<Stock>) {
        *self.lock() = Some((Instant::now(), list));
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Instant, Vec<Stock>)>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Market completeness is a handful of `COUNT(DISTINCT code)` scans; caching
/// keeps a page refresh from re-running them.
#[derive(Default)]
pub struct CoverageCache {
    entry: Mutex<Option<(Instant, Value)>>,
}

impl CoverageCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn fresh(&self) -> Option<Value> {
        let guard = self.lock();
        guard
            .as_ref()
            .and_then(|(at, value)| (at.elapsed() < COVERAGE_TTL).then(|| value.clone()))
    }

    fn store(&self, value: Value) {
        *self.lock() = Some((Instant::now(), value));
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Instant, Value)>> {
        self.entry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/stocks/search", get(search))
        .route("/api/stocks/{code}", get(summary))
        .route("/api/stocks/{code}/overview", get(overview))
        .route("/api/stocks/{code}/financials", get(financials))
        .route("/api/stocks/{code}/valuation", get(valuation))
        .route("/api/stocks/{code}/statements", get(statements))
        .route("/api/stocks/{code}/share-capital", get(share_capital))
        .route(
            "/api/stocks/{code}/shareholder-counts",
            get(shareholder_counts),
        )
        .route("/api/stocks/{code}/dividends", get(dividends))
        .route(
            "/api/stocks/{code}/business-composition",
            get(business_composition),
        )
        .route("/api/stocks/{code}/capital-changes", get(capital_changes))
        .route("/api/stocks/{code}/buybacks", get(buybacks))
        .route(
            "/api/stocks/{code}/restricted-listings",
            get(restricted_listings),
        )
        .route(
            "/api/stocks/{code}/restricted-details",
            get(restricted_details),
        )
        .route("/api/stocks/{code}/data-status", get(data_status))
        .route(
            "/api/stocks/{code}/projection/rebuild",
            post(rebuild_projection),
        )
        .route("/api/coverage", get(coverage))
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn search(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SearchQuery>,
) -> Response {
    let raw = query.q.unwrap_or_default().trim().to_owned();
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    if raw.is_empty() {
        return Json(json!({ "items": [], "source": "empty" })).into_response();
    }

    let needle = raw.to_ascii_lowercase();
    let normalized = normalize_code(&raw);
    let index = match state.stock_index().fresh() {
        Some(entries) => Some(entries),
        None => fetch_index(&state).await,
    };
    let source = if index.is_some() {
        "index"
    } else {
        "code_only"
    };
    let mut items: Vec<Value> = Vec::new();
    match index {
        Some(entries) => {
            for stock in entries {
                if items.len() >= limit {
                    break;
                }
                if stock.code.to_ascii_lowercase().contains(&needle)
                    || stock.name.to_lowercase().contains(&needle)
                {
                    items.push(json!({ "code": stock.code, "name": stock.name }));
                }
            }
            // 名称索引里没有这只票（新股、退市、名称刚改）时，仍允许按代码看本地数据。
            if let Some(code) = normalized {
                if items.len() < limit
                    && !items
                        .iter()
                        .any(|item| item["code"].as_str() == Some(code.as_str()))
                {
                    items.insert(0, json!({ "code": code, "name": Value::Null }));
                }
            }
        }
        None => {
            if let Some(code) = normalized {
                items.push(json!({ "code": code, "name": Value::Null }));
            }
        }
    }
    items.truncate(limit);
    Json(json!({ "items": items, "source": source })).into_response()
}

async fn fetch_index(state: &ConsoleState) -> Option<Vec<Stock>> {
    // 冷进程里第一次全市场扫描可能撞上操作截止时间；第二次通常已经在 SDK
    // 自己的缓存里，所以重试一次比把"名称未知"丢给用户更划算。
    for attempt in 0..2 {
        let value = match state
            .gateway()
            .call("codes.latest_stock_list", json!({}))
            .await
        {
            Ok(value) => value,
            Err(_) if attempt == 0 => continue,
            Err(_) => return None,
        };
        let rows = value.as_array()?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(exchange) = row.get("exchange").and_then(Value::as_str) else {
                continue;
            };
            let Some(number) = row.get("code").and_then(Value::as_str) else {
                continue;
            };
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if name.is_empty() {
                continue;
            }
            out.push(Stock {
                code: format!("{}{number}", exchange.to_ascii_lowercase()),
                name: name.to_owned(),
            });
        }
        if !out.is_empty() {
            state.stock_index().store(out.clone());
            return Some(out);
        }
        if attempt == 0 {
            continue;
        }
    }
    None
}

async fn summary(State(state): State<Arc<ConsoleState>>, Path(code): Path<String>) -> Response {
    let code = normalize_code(&code).unwrap_or_else(|| code.to_ascii_lowercase());
    // 名称只从已有缓存里取，不在详情请求里联网：详情页不该因为网关慢而转圈。
    let name = state
        .stock_index()
        .fresh()
        .and_then(|list| list.into_iter().find(|stock| stock.code == code))
        .map(|stock| stock.name);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || store.summarize_symbol(&lookup)).await;
    match result {
        Ok(Ok(datasets)) => {
            Json(json!({ "code": code, "name": name, "datasets": datasets })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

const PROFILE_FIELDS: [&str; 10] = [
    "name",
    "market",
    "industry_code",
    "province_code",
    "ipo_date",
    "total_shares",
    "float_shares",
    "shareholders",
    "stock_type",
    "themes_json",
];

const FINANCIAL_METRIC_FIELDS: [&str; 10] = [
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
];

const VALUATION_FIELDS: [&str; 9] = [
    "pe_ttm",
    "pe_percentile",
    "pb_mrq",
    "pb_percentile",
    "pcf_ttm",
    "ps_ttm",
    "peg",
    "float_market_cap",
    "total_market_cap",
];

struct StockBundle {
    profile: Option<StockProfileRow>,
    periods: Vec<StockFinancialPeriodRow>,
    metrics: Vec<StockFinancialMetricRow>,
    valuations: Vec<StockValuationSnapshotRow>,
    statements: Vec<StockFinancialStatementRow>,
    capital: Vec<StockShareCapitalRow>,
    shareholder_counts: Vec<StockShareholderCountRow>,
    dividends: Vec<StockDividendRow>,
    business_compositions: Vec<StockBusinessCompositionRow>,
    capital_changes: Vec<StockCapitalChangeRow>,
    buybacks: Vec<StockBuybackRow>,
    restricted_listings: Vec<StockRestrictedListingRow>,
    restricted_details: Vec<StockRestrictedDetailRow>,
}

fn load_stock_bundle(store: &Store, code: &str) -> Result<StockBundle, etdx_store::StoreError> {
    Ok(StockBundle {
        profile: store.get_stock_profile(code)?,
        periods: store.list_stock_financial_periods(code, 200, 0)?,
        metrics: store.list_stock_financial_metrics(code, 1000, 0)?,
        valuations: store.list_stock_valuation_snapshots(code, 200, 0)?,
        statements: store.list_stock_financial_statements(code, None, 2000, 0)?,
        capital: store.list_stock_share_capital(code, 200, 0)?,
        shareholder_counts: store.list_stock_shareholder_counts(code, 200, 0)?,
        dividends: store.list_stock_dividends(code, 200, 0)?,
        business_compositions: store.list_stock_business_compositions(code, None, 2000, 0)?,
        capital_changes: store.list_stock_capital_changes(code, 200, 0)?,
        buybacks: store.list_stock_buybacks(code, 200, 0)?,
        restricted_listings: store.list_stock_restricted_listings(code, 200, 0)?,
        restricted_details: store.list_stock_restricted_details(code, 2000, 0)?,
    })
}

fn statement_summary_value(statements: &[StockFinancialStatementRow]) -> Value {
    let mut report_types = Vec::new();
    for report_type in FINANCIAL_REPORT_TYPES {
        let rows: Vec<&StockFinancialStatementRow> = statements
            .iter()
            .filter(|row| row.report_type == report_type)
            .collect();
        if let Some(latest) = rows.iter().map(|row| row.report_date.as_str()).max() {
            report_types.push(json!({
                "report_type": report_type,
                "rows": rows.len(),
                "latest_report_date": latest,
            }));
        }
    }
    let latest_report_date = statements.iter().map(|row| row.report_date.as_str()).max();
    json!({
        "count": statements.len(),
        "latest_report_date": latest_report_date,
        "report_types": report_types,
    })
}

fn themes_value(raw: Option<&str>) -> Value {
    raw.and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]))
}

fn profile_value(profile: Option<&StockProfileRow>) -> Value {
    match profile {
        Some(profile) => json!({
            "code": profile.code,
            "name": profile.name,
            "market": profile.market,
            "industry_code": profile.industry_code,
            "industry_name": profile.industry_name,
            "province_code": profile.province_code,
            "ipo_date": profile.ipo_date,
            "total_shares": profile.total_shares,
            "float_shares": profile.float_shares,
            "shareholders": profile.shareholders,
            "stock_type": profile.stock_type,
            "themes": themes_value(profile.themes_json.as_deref()),
            "themes_json": profile.themes_json,
            "source": profile.source,
            "fetched_at": profile.fetched_at,
            "run_id": profile.run_id,
        }),
        None => Value::Null,
    }
}

fn latest_period_metrics<'a>(
    periods: &[StockFinancialPeriodRow],
    metrics: &'a [StockFinancialMetricRow],
) -> Vec<&'a StockFinancialMetricRow> {
    let Some(latest) = periods.first() else {
        return Vec::new();
    };
    metrics
        .iter()
        .filter(|metric| {
            metric.report_date == latest.report_date && metric.period_type == latest.period_type
        })
        .collect()
}

fn latest_fetched_at(bundle: &StockBundle) -> Option<String> {
    bundle
        .profile
        .iter()
        .map(|row| row.fetched_at.as_str())
        .chain(bundle.periods.iter().map(|row| row.fetched_at.as_str()))
        .chain(bundle.metrics.iter().map(|row| row.fetched_at.as_str()))
        .chain(bundle.valuations.iter().map(|row| row.fetched_at.as_str()))
        .max()
        .map(str::to_owned)
}

fn data_status_value(code: &str, bundle: &StockBundle) -> Value {
    let profile_present = bundle.profile.is_some();
    let financials_present = !bundle.periods.is_empty() && !bundle.metrics.is_empty();
    let valuation_present = !bundle.valuations.is_empty();
    let statements_present = !bundle.statements.is_empty();
    let capital_present = !bundle.capital.is_empty();
    let shareholder_counts_present = !bundle.shareholder_counts.is_empty();
    let dividends_present = !bundle.dividends.is_empty();
    let business_composition_present = !bundle.business_compositions.is_empty();
    let capital_changes_present = !bundle.capital_changes.is_empty();
    let buybacks_present = !bundle.buybacks.is_empty();
    let restricted_listings_present = !bundle.restricted_listings.is_empty();
    let restricted_details_present = !bundle.restricted_details.is_empty();
    let statement_report_types: Vec<&str> = FINANCIAL_REPORT_TYPES
        .into_iter()
        .filter(|report_type| {
            bundle
                .statements
                .iter()
                .any(|row| row.report_type == *report_type)
        })
        .collect();
    let missing_statement_report_types: Vec<&str> = FINANCIAL_REPORT_TYPES
        .into_iter()
        .filter(|report_type| !statement_report_types.contains(report_type))
        .collect();

    let mut missing_profile_fields = Vec::new();
    if let Some(profile) = &bundle.profile {
        for field in PROFILE_FIELDS {
            let missing = match field {
                "name" => profile.name.is_none(),
                "market" => profile.market.is_none(),
                "industry_code" => profile.industry_code.is_none(),
                "province_code" => profile.province_code.is_none(),
                "ipo_date" => profile.ipo_date.is_none(),
                "total_shares" => profile.total_shares.is_none(),
                "float_shares" => profile.float_shares.is_none(),
                "shareholders" => profile.shareholders.is_none(),
                "stock_type" => profile.stock_type.is_none(),
                "themes_json" => profile.themes_json.is_none(),
                _ => false,
            };
            if missing {
                missing_profile_fields.push(field);
            }
        }
    }

    let latest_metrics = latest_period_metrics(&bundle.periods, &bundle.metrics);
    let mut missing_financial_fields = Vec::new();
    if financials_present {
        for field in FINANCIAL_METRIC_FIELDS {
            if !latest_metrics
                .iter()
                .any(|metric| metric.metric_key == field)
            {
                missing_financial_fields.push(field);
            }
        }
    }

    let mut missing_valuation_fields = Vec::new();
    if let Some(latest) = bundle.valuations.first() {
        for field in VALUATION_FIELDS {
            let missing = match field {
                "pe_ttm" => latest.pe_ttm.is_none(),
                "pe_percentile" => latest.pe_percentile.is_none(),
                "pb_mrq" => latest.pb_mrq.is_none(),
                "pb_percentile" => latest.pb_percentile.is_none(),
                "pcf_ttm" => latest.pcf_ttm.is_none(),
                "ps_ttm" => latest.ps_ttm.is_none(),
                "peg" => latest.peg.is_none(),
                "float_market_cap" => latest.float_market_cap.is_none(),
                "total_market_cap" => latest.total_market_cap.is_none(),
                _ => false,
            };
            if missing {
                missing_valuation_fields.push(field);
            }
        }
    }

    let fetched_at = latest_fetched_at(bundle);
    let age_seconds = fetched_at
        .as_deref()
        .and_then(crate::clock::parse_iso_utc)
        .map(|epoch| (crate::clock::now_epoch() - epoch).max(0));
    let stale = age_seconds.is_some_and(|age| age > STALE_AFTER_DAYS * 86_400);
    let sections_present = usize::from(profile_present)
        + usize::from(financials_present)
        + usize::from(valuation_present)
        + usize::from(statements_present);
    let status = match sections_present {
        4 => "complete",
        0 => "empty",
        _ => "partial",
    };

    json!({
        "code": code,
        "status": status,
        "profile_status": if profile_present { "present" } else { "missing" },
        "financials_status": if financials_present { "present" } else { "missing" },
        "valuation_status": if valuation_present { "present" } else { "missing" },
        "statements_status": if statements_present { "present" } else { "missing" },
        "capital_structure_status": if capital_present { "present" } else { "missing" },
        "shareholder_counts_status": if shareholder_counts_present { "present" } else { "missing" },
        "dividends_status": if dividends_present { "present" } else { "missing" },
        "business_composition_status": if business_composition_present { "present" } else { "missing" },
        "capital_changes_status": if capital_changes_present { "present" } else { "missing" },
        "buybacks_status": if buybacks_present { "present" } else { "missing" },
        "restricted_listings_status": if restricted_listings_present { "present" } else { "missing" },
        "restricted_details_status": if restricted_details_present { "present" } else { "missing" },
        "profile_present": profile_present,
        "financials_present": financials_present,
        "valuation_present": valuation_present,
        "statements_present": statements_present,
        "capital_structure_present": capital_present,
        "shareholder_counts_present": shareholder_counts_present,
        "dividends_present": dividends_present,
        "business_composition_present": business_composition_present,
        "capital_changes_present": capital_changes_present,
        "buybacks_present": buybacks_present,
        "restricted_listings_present": restricted_listings_present,
        "restricted_details_present": restricted_details_present,
        "stock_profile": profile_present,
        "stock_financial_periods": bundle.periods.len(),
        "stock_financial_metrics": bundle.metrics.len(),
        "stock_valuation_snapshots": bundle.valuations.len(),
        "stock_financial_statement_rows": bundle.statements.len(),
        "stock_share_capital_rows": bundle.capital.len(),
        "stock_shareholder_count_rows": bundle.shareholder_counts.len(),
        "stock_dividend_rows": bundle.dividends.len(),
        "stock_business_composition_rows": bundle.business_compositions.len(),
        "stock_capital_change_rows": bundle.capital_changes.len(),
        "stock_buyback_rows": bundle.buybacks.len(),
        "stock_restricted_listing_rows": bundle.restricted_listings.len(),
        "stock_restricted_detail_rows": bundle.restricted_details.len(),
        "statement_report_types": statement_report_types,
        "missing_statement_report_types": missing_statement_report_types,
        "latest_period": bundle.periods.first(),
        "latest_valuation_date": bundle.valuations.first().map(|row| row.as_of_date.as_str()),
        "latest_statement_date": bundle.statements.iter().map(|row| row.report_date.as_str()).max(),
        "latest_capital_as_of": bundle.capital.first().map(|row| row.as_of_date.as_str()),
        "latest_shareholder_report_date": bundle.shareholder_counts.first().map(|row| row.report_date.as_str()),
        "latest_dividend_report_date": bundle.dividends.first().map(|row| row.report_date.as_str()),
        "latest_business_report_date": bundle
            .business_compositions
            .iter()
            .map(|row| row.report_date.as_str())
            .max(),
        "latest_capital_change_date": bundle.capital_changes.first().map(|row| row.change_date.as_str()),
        "latest_buyback_announcement_date": bundle
            .buybacks
            .first()
            .map(|row| row.latest_announcement_date.as_str()),
        "latest_restricted_unlock_date": bundle
            .restricted_listings
            .first()
            .map(|row| row.unlock_date.as_str()),
        "latest_restricted_detail_unlock_date": bundle
            .restricted_details
            .first()
            .map(|row| row.unlock_date.as_str()),
        "missing_fields": {
            "profile": missing_profile_fields,
            "financials": missing_financial_fields,
            "valuation": missing_valuation_fields,
        },
        "fetched_at": fetched_at,
        "age_seconds": age_seconds,
        "stale": stale,
        "stale_after_days": STALE_AFTER_DAYS,
        "normalizer_version": STOCK_NORMALIZER_VERSION,
        "policy": {
            "read_only": true,
            "no_network_on_read": true,
        }
    })
}

fn normalized_path_code(code: &str) -> Result<String, ApiError> {
    normalize_code(code)
        .ok_or_else(|| ApiError::bad_request("invalid stock code; expected 6 digits"))
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn overview(State(state): State<Arc<ConsoleState>>, Path(code): Path<String>) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let cached_name = state
        .stock_index()
        .fresh()
        .and_then(|list| list.into_iter().find(|stock| stock.code == code))
        .map(|stock| stock.name);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        let bundle = load_stock_bundle(&store, &lookup)?;
        let status = data_status_value(&lookup, &bundle);
        Ok::<_, etdx_store::StoreError>((bundle, status))
    })
    .await;
    match result {
        Ok(Ok((bundle, status))) => {
            let latest_metrics = latest_period_metrics(&bundle.periods, &bundle.metrics);
            let latest_period = bundle.periods.first();
            let latest_valuation = bundle.valuations.first();
            let profile_name = bundle.profile.as_ref().and_then(|row| row.name.clone());
            Json(json!({
                "code": code,
                "name": profile_name.or(cached_name),
                "profile": profile_value(bundle.profile.as_ref()),
                "financials": {
                    "latest_period": latest_period,
                    "latest_metrics": latest_metrics,
                    "period_count": bundle.periods.len(),
                    "metric_count": bundle.metrics.len(),
                },
                "valuation": {
                    "latest": latest_valuation,
                    "count": bundle.valuations.len(),
                },
                "statements": statement_summary_value(&bundle.statements),
                "share_capital": {
                    "latest": bundle.capital.first(),
                    "count": bundle.capital.len(),
                },
                "shareholder_counts": {
                    "latest": bundle.shareholder_counts.first(),
                    "count": bundle.shareholder_counts.len(),
                },
                "dividends": {
                    "latest": bundle.dividends.first(),
                    "count": bundle.dividends.len(),
                },
                "business_composition": {
                    "count": bundle.business_compositions.len(),
                    "latest_report_date": bundle
                        .business_compositions
                        .iter()
                        .map(|row| row.report_date.as_str())
                        .max(),
                },
                "capital_changes": {
                    "latest": bundle.capital_changes.first(),
                    "count": bundle.capital_changes.len(),
                },
                "buybacks": {
                    "latest": bundle.buybacks.first(),
                    "count": bundle.buybacks.len(),
                },
                "restricted_listings": {
                    "latest": bundle.restricted_listings.first(),
                    "count": bundle.restricted_listings.len(),
                },
                "restricted_details": {
                    "latest": bundle.restricted_details.first(),
                    "count": bundle.restricted_details.len(),
                },
                "data_status": status,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn financials(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        let periods = store.list_stock_financial_periods(&lookup, limit, offset)?;
        let metrics = store.list_stock_financial_metrics(&lookup, limit, offset)?;
        Ok::<_, etdx_store::StoreError>((periods, metrics))
    })
    .await;
    match result {
        Ok(Ok((periods, metrics))) => Json(json!({
            "code": code,
            "periods": periods,
            "metrics": metrics,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn valuation(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_valuation_snapshots(&lookup, limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct StatementQuery {
    report_type: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn statements(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<StatementQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let report_type = query
        .report_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(report_type) = &report_type {
        if !FINANCIAL_REPORT_TYPES.contains(&report_type.as_str()) {
            return ApiError::bad_request(format!(
                "invalid report_type {report_type}; expected zcfzb, lyb or xjllb"
            ))
            .into_response();
        }
    }
    let limit = query.limit.unwrap_or(1000).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let report_type_query = report_type.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_financial_statements(&lookup, report_type_query.as_deref(), limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "report_type": report_type,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn share_capital(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result =
        tokio::task::spawn_blocking(move || store.list_stock_share_capital(&lookup, limit, offset))
            .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn shareholder_counts(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_shareholder_counts(&lookup, limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn dividends(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result =
        tokio::task::spawn_blocking(move || store.list_stock_dividends(&lookup, limit, offset))
            .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct BusinessQuery {
    report_date: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn business_composition(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<BusinessQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let report_date = match query
        .report_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match normalized_date(raw) {
            Some(date) => Some(date),
            None => {
                return ApiError::bad_request("report_date must be YYYY-MM-DD or YYYYMMDD")
                    .into_response();
            }
        },
        None => None,
    };
    let limit = query.limit.unwrap_or(500).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let date_query = report_date.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_business_compositions(&lookup, date_query.as_deref(), limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "report_date": report_date,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn capital_changes(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_capital_changes(&lookup, limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn buybacks(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result =
        tokio::task::spawn_blocking(move || store.list_stock_buybacks(&lookup, limit, offset))
            .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn restricted_listings(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_restricted_listings(&lookup, limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn restricted_details(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_restricted_details(&lookup, limit, offset)
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "items": items,
            "limit": limit,
            "offset": offset,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn data_status(State(state): State<Arc<ConsoleState>>, Path(code): Path<String>) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        let bundle = load_stock_bundle(&store, &lookup)?;
        Ok::<_, etdx_store::StoreError>(data_status_value(&lookup, &bundle))
    })
    .await;
    match result {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn rebuild_projection(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let lookup = code.clone();
    let store = state.store_handle();
    let result =
        tokio::task::spawn_blocking(move || rebuild_stock_projection(&store, &lookup)).await;
    match result {
        Ok(Ok(outcome)) => Json(json!({
            "code": code,
            "rebuilt": {
                "profiles": outcome.profiles,
                "periods": outcome.periods,
                "metrics": outcome.metrics,
                "statements": outcome.statements,
                "valuations": outcome.valuations,
                "capital_snapshots": outcome.capital_snapshots,
                "shareholder_counts": outcome.shareholder_counts,
                "dividends": outcome.dividends,
                "business_compositions": outcome.business_compositions,
                "capital_changes": outcome.capital_changes,
                "buybacks": outcome.buybacks,
                "restricted_listings": outcome.restricted_listings,
                "restricted_details": outcome.restricted_details,
                "normalizer_version": STOCK_NORMALIZER_VERSION,
            }
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Warms the code → name index in the background.
///
/// The first `codes.latest_stock_list` of a process can take long enough to
/// fail; doing it once at startup means the first search a user types already
/// hits the cache instead of returning "名称未知".
pub fn spawn_prefetch(state: Arc<ConsoleState>) {
    tokio::spawn(async move {
        if state.stock_index().fresh().is_none() {
            let _ = fetch_index(&state).await;
        }
    });
}

async fn coverage(State(state): State<Arc<ConsoleState>>) -> Response {
    if let Some(value) = state.coverage().fresh() {
        return Json(value).into_response();
    }
    let store = state.store_handle();
    let bars = tokio::task::spawn_blocking(move || store.market_coverage()).await;
    match bars {
        Ok(Ok(bars)) => {
            let value = json!({ "items": bars });
            state.coverage().store(value.clone());
            Json(value).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// `600519` / `sh600519` / `SH600519` → `sh600519`. Anything else is returned
/// as `None` so the caller can fall back to name matching.
pub(crate) fn normalize_code(raw: &str) -> Option<String> {
    let text = raw.trim().to_ascii_lowercase();
    for prefix in ["sh", "sz", "bj"] {
        if let Some(digits) = text.strip_prefix(prefix) {
            return (digits.len() == 6 && digits.chars().all(|char| char.is_ascii_digit()))
                .then(|| format!("{prefix}{digits}"));
        }
    }
    if text.len() == 6 && text.chars().all(|char| char.is_ascii_digit()) {
        let prefix = match text.as_bytes()[0] {
            b'6' => "sh",
            b'0' | b'3' => "sz",
            b'4' | b'8' | b'9' => "bj",
            _ => "sz",
        };
        return Some(format!("{prefix}{text}"));
    }
    None
}

#[cfg(test)]
mod stock_projection_api_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx_store::{
        FinancialSnapshotRow, StockBusinessCompositionRow, StockDividendRow,
        StockFinancialMetricRow, StockFinancialPeriodRow, StockFinancialStatementRow,
        StockShareCapitalRow, StockShareholderCountRow, StockValuationSnapshotRow, Store,
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;

    use super::*;

    fn seed_complete_stock(store: &Store) {
        store
            .upsert_stock_profile(&StockProfileRow {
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
                themes_json: Some(r#"[{"topic_id":"1","topic_name":"云计算"}]"#.to_owned()),
                source: "f10.company_profile:8".to_owned(),
                fetched_at: "2026-12-23T02:00:00.000Z".to_owned(),
                run_id: Some(11),
            })
            .unwrap();
        store
            .upsert_stock_financial_period(&StockFinancialPeriodRow {
                code: "sz000034".to_owned(),
                report_date: "2026-09-30".to_owned(),
                period_type: "snapshot".to_owned(),
                announced_at: None,
                available_at: None,
                source: "corporate.finance_batch".to_owned(),
                fetched_at: "2026-12-23T02:01:00.000Z".to_owned(),
                run_id: Some(12),
            })
            .unwrap();
        for (key, value, unit) in [
            ("eps", 0.5, "元/股"),
            ("bvps", 5.0, "元/股"),
            ("total_assets", 1000.0, "元"),
            ("net_assets", 500.0, "元"),
            ("revenue", 300.0, "元"),
            ("net_profit", 30.0, "元"),
            ("operating_profit", 35.0, "元"),
            ("total_shares", 660.0, "股"),
            ("float_shares", 660.0, "股"),
            ("shareholders", 42000.0, "户"),
        ] {
            store
                .upsert_stock_financial_metric(&StockFinancialMetricRow {
                    code: "sz000034".to_owned(),
                    report_date: "2026-09-30".to_owned(),
                    period_type: "snapshot".to_owned(),
                    metric_key: key.to_owned(),
                    value_num: Some(value),
                    value_text: None,
                    unit: Some(unit.to_owned()),
                    source: "corporate.finance_batch".to_owned(),
                    source_field: Some(key.to_owned()),
                    normalizer_version: "stock-normalizer-v1".to_owned(),
                    fetched_at: "2026-12-23T02:01:00.000Z".to_owned(),
                    run_id: Some(12),
                })
                .unwrap();
        }
        store
            .upsert_stock_valuation_snapshot(&StockValuationSnapshotRow {
                code: "sz000034".to_owned(),
                as_of_date: "2026-12-22".to_owned(),
                pe_ttm: Some(49.31),
                pe_percentile: Some(86.78),
                pb_mrq: Some(2.38),
                pb_percentile: Some(56.2),
                pcf_ttm: Some(-3.49),
                ps_ttm: Some(0.18),
                peg: Some(0.35),
                float_market_cap: Some(22_307_115_008.0),
                total_market_cap: Some(26_709_751_808.0),
                source: "f10.valuation".to_owned(),
                fetched_at: "2026-12-23T02:02:00.000Z".to_owned(),
                run_id: Some(13),
            })
            .unwrap();
        store
            .upsert_stock_financial_statement(&StockFinancialStatementRow {
                code: "sz000034".to_owned(),
                report_date: "2026-09-30".to_owned(),
                report_type: "zcfzb".to_owned(),
                industry_template: 0,
                field_key: "T039".to_owned(),
                field_label: Some("资产总计".to_owned()),
                field_note: None,
                value_num: Some(56_061_255_922.07),
                value_text: None,
                unit: None,
                source: "f10.finance_report".to_owned(),
                normalizer_version: "stock-normalizer-v1".to_owned(),
                fetched_at: "2026-12-23T02:03:00.000Z".to_owned(),
                run_id: Some(14),
            })
            .unwrap();
        store
            .upsert_stock_share_capital(&StockShareCapitalRow {
                code: "sz000034".to_owned(),
                as_of_date: "2026-06-30".to_owned(),
                total_shares: Some(80_088_000.0),
                circulating_shares: Some(80_088_000.0),
                restricted_shares: None,
                a_shares: Some(80_088_000.0),
                unrestricted_circulating: Some(80_088_000.0),
                circulating_total: Some(80_088_000.0),
                source: "f10.capital_structure:structure".to_owned(),
                fetched_at: "2026-12-23T02:04:00.000Z".to_owned(),
                run_id: Some(15),
            })
            .unwrap();
        store
            .upsert_stock_shareholder_count(&StockShareholderCountRow {
                code: "sz000034".to_owned(),
                report_date: "2026-06-30".to_owned(),
                shareholder_count: Some(5465.0),
                avg_shares: Some(14_654.711_8),
                shareholders_change_pct: Some(-9.1136),
                avg_shares_change_pct: Some(10.0274),
                avg_market_value_wan: Some(18.2),
                shareholders_change: Some(-548.0),
                source: "f10.shareholders:count".to_owned(),
                fetched_at: "2026-12-23T02:05:00.000Z".to_owned(),
                run_id: Some(16),
            })
            .unwrap();
        store
            .upsert_stock_dividend(&StockDividendRow {
                code: "sz000034".to_owned(),
                report_date: "2025-12-31".to_owned(),
                board_date: "2026-03-31".to_owned(),
                plan_text: Some("10转4派0.73元(含税)".to_owned()),
                eps: Some(0.7711),
                roe_weighted: Some(5.05),
                record_date: Some("2026-05-18".to_owned()),
                ex_dividend_date: Some("2026-05-19".to_owned()),
                progress: Some("实施分配".to_owned()),
                progress_code: Some("036003".to_owned()),
                payout_ratio: Some(10.14),
                distribution_target: Some("全体股东".to_owned()),
                source: "f10.dividends:fh".to_owned(),
                fetched_at: "2026-12-23T02:06:00.000Z".to_owned(),
                run_id: Some(18),
            })
            .unwrap();
        store
            .upsert_stock_business_composition(&StockBusinessCompositionRow {
                code: "sz000034".to_owned(),
                report_date: "2025-12-31".to_owned(),
                category: "按行业".to_owned(),
                sequence: "1".to_owned(),
                item_name: "IT分销及增值服务".to_owned(),
                revenue: Some(135_519_017_296.02),
                revenue_share_pct: Some(94.273_414),
                cost: Some(131_902_017_296.02),
                cost_share_pct: Some(94.4),
                gross_profit: Some(3_617_000_000.0),
                profit_share_pct: Some(97.33),
                gross_margin_pct: Some(2.67),
                source: "f10.business_composition:zygc".to_owned(),
                fetched_at: "2026-12-23T02:07:00.000Z".to_owned(),
                run_id: Some(19),
            })
            .unwrap();
        store
            .upsert_stock_capital_change(&StockCapitalChangeRow {
                code: "sz000034".to_owned(),
                change_date: "2026-03-31".to_owned(),
                total_shares_after: Some(500_000_000.0),
                total_shares_before: Some(480_000_000.0),
                change_shares: Some(20_000_000.0),
                change_pct: Some(4.1667),
                reason_code: "1".to_owned(),
                source: "f10.capital_structure:changes".to_owned(),
                fetched_at: "2026-12-23T02:08:00.000Z".to_owned(),
                run_id: Some(20),
            })
            .unwrap();
        store
            .upsert_stock_buyback(&StockBuybackRow {
                code: "sz000034".to_owned(),
                latest_announcement_date: "2025-10-10".to_owned(),
                first_announcement_date: "2024-10-09".to_owned(),
                progress: Some("回购完成".to_owned()),
                repurchased_shares: Some(1_332_623.0),
                repurchased_share_pct: Some(1.6639),
                avg_price: Some(37.52),
                planned_amount_cap: Some(50_000_000.0),
                start_date: Some("2024-10-07".to_owned()),
                end_date: Some("2025-10-06".to_owned()),
                purpose: Some("将股份用于员工持股计划或者股权激励".to_owned()),
                latest_close_price: Some(42.73),
                source: "f10.capital_structure:buyback".to_owned(),
                fetched_at: "2026-12-23T02:09:00.000Z".to_owned(),
                run_id: Some(21),
            })
            .unwrap();
        store
            .upsert_stock_restricted_listing(&StockRestrictedListingRow {
                code: "sz000034".to_owned(),
                unlock_date: "2023-06-12".to_owned(),
                announcement_date: Some("2023-06-05".to_owned()),
                start_date: Some("2020-06-12".to_owned()),
                unlock_shares: Some(5680.0),
                unlock_shares_wan: Some(28.77),
                unlock_market_value_wan: Some(1695.668),
                query_date: Some("2026-10-13".to_owned()),
                status: Some("实施".to_owned()),
                share_source: "首发、公开增发网下配售股份".to_owned(),
                price: Some(39.1),
                source: "f10.capital_structure:restricted".to_owned(),
                fetched_at: "2026-12-23T02:10:00.000Z".to_owned(),
                run_id: Some(22),
            })
            .unwrap();
        store
            .upsert_stock_restricted_detail(&StockRestrictedDetailRow {
                code: "sz000034".to_owned(),
                unlock_date: "2026-06-30".to_owned(),
                shareholder_name: "股东A".to_owned(),
                unlock_quantity: Some(123_456.0),
                announcement_date: Some("2026-01-01".to_owned()),
                reason: Some("首发限售".to_owned()),
                query_date: Some("2026-06-30".to_owned()),
                source: "f10.capital_structure:restricted_detail".to_owned(),
                fetched_at: "2026-12-23T02:11:00.000Z".to_owned(),
                run_id: Some(23),
            })
            .unwrap();
    }

    async fn request_json(
        state: Arc<ConsoleState>,
        method: &str,
        uri: &str,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:8787")
            .header("content-type", "application/json");
        if method != "GET" {
            builder = builder.header("origin", "http://127.0.0.1:8787");
        }
        let response = crate::server::router(state)
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn overview_financials_valuation_and_status_expose_provenance() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        seed_complete_stock(&store);
        let state = crate::server::test_console_state(store);

        let (status, overview) =
            request_json(state.clone(), "GET", "/api/stocks/000034/overview").await;
        assert_eq!(status, StatusCode::OK, "{overview}");
        assert_eq!(overview["code"], "sz000034");
        assert_eq!(overview["name"], "神州数码");
        assert_eq!(overview["profile"]["themes"][0]["topic_name"], "云计算");
        assert_eq!(
            overview["financials"]["latest_period"]["report_date"],
            "2026-09-30"
        );
        assert_eq!(
            overview["financials"]["latest_metrics"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
        assert_eq!(overview["valuation"]["latest"]["pe_ttm"], 49.31);
        assert_eq!(overview["share_capital"]["count"], 1);
        assert_eq!(
            overview["share_capital"]["latest"]["as_of_date"],
            "2026-06-30"
        );
        assert_eq!(
            overview["shareholder_counts"]["latest"]["shareholder_count"],
            5465.0
        );
        assert_eq!(
            overview["dividends"]["latest"]["plan_text"],
            "10转4派0.73元(含税)"
        );
        assert_eq!(overview["business_composition"]["count"], 1);
        assert_eq!(
            overview["business_composition"]["latest_report_date"],
            "2025-12-31"
        );
        assert_eq!(overview["capital_changes"]["count"], 1);
        assert_eq!(
            overview["capital_changes"]["latest"]["change_date"],
            "2026-03-31"
        );
        assert_eq!(overview["buybacks"]["latest"]["progress"], "回购完成");
        assert_eq!(
            overview["restricted_listings"]["latest"]["unlock_date"],
            "2023-06-12"
        );
        assert_eq!(
            overview["restricted_details"]["latest"]["shareholder_name"],
            "股东A"
        );
        assert_eq!(overview["data_status"]["status"], "complete");
        assert_eq!(
            overview["data_status"]["capital_structure_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["shareholder_counts_status"],
            "present"
        );
        assert_eq!(overview["data_status"]["dividends_status"], "present");
        assert_eq!(
            overview["data_status"]["business_composition_status"],
            "present"
        );
        assert_eq!(overview["data_status"]["stock_share_capital_rows"], 1);
        assert_eq!(overview["data_status"]["stock_shareholder_count_rows"], 1);
        assert_eq!(overview["data_status"]["stock_dividend_rows"], 1);
        assert_eq!(
            overview["data_status"]["stock_business_composition_rows"],
            1
        );
        assert_eq!(
            overview["data_status"]["latest_business_report_date"],
            "2025-12-31"
        );
        assert_eq!(overview["data_status"]["capital_changes_status"], "present");
        assert_eq!(overview["data_status"]["buybacks_status"], "present");
        assert_eq!(
            overview["data_status"]["restricted_listings_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["restricted_details_status"],
            "present"
        );
        assert_eq!(overview["data_status"]["stock_capital_change_rows"], 1);
        assert_eq!(overview["data_status"]["stock_buyback_rows"], 1);
        assert_eq!(overview["data_status"]["stock_restricted_listing_rows"], 1);
        assert_eq!(overview["data_status"]["stock_restricted_detail_rows"], 1);
        assert_eq!(
            overview["data_status"]["latest_capital_change_date"],
            "2026-03-31"
        );
        assert_eq!(
            overview["data_status"]["latest_buyback_announcement_date"],
            "2025-10-10"
        );
        assert_eq!(
            overview["data_status"]["latest_restricted_unlock_date"],
            "2023-06-12"
        );
        assert_eq!(
            overview["data_status"]["latest_restricted_detail_unlock_date"],
            "2026-06-30"
        );
        assert_eq!(overview["data_status"]["stale"], false);
        assert_eq!(
            overview["data_status"]["policy"]["no_network_on_read"],
            true
        );

        let (status, financials) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/sz000034/financials?limit=2&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{financials}");
        assert_eq!(financials["periods"].as_array().unwrap().len(), 1);
        assert_eq!(financials["metrics"].as_array().unwrap().len(), 2);

        let (status, valuation) =
            request_json(state.clone(), "GET", "/api/stocks/sz000034/valuation").await;
        assert_eq!(status, StatusCode::OK, "{valuation}");
        assert_eq!(valuation["items"][0]["as_of_date"], "2026-12-22");

        let (status, capital) =
            request_json(state.clone(), "GET", "/api/stocks/sz000034/share-capital").await;
        assert_eq!(status, StatusCode::OK, "{capital}");
        assert_eq!(capital["items"][0]["total_shares"], 80_088_000.0);

        let (status, counts) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/sz000034/shareholder-counts",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{counts}");
        assert_eq!(counts["items"][0]["shareholders_change"], -548.0);

        let (status, dividends) =
            request_json(state.clone(), "GET", "/api/stocks/sz000034/dividends").await;
        assert_eq!(status, StatusCode::OK, "{dividends}");
        assert_eq!(dividends["items"][0]["progress"], "实施分配");

        let (status, composition) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/business-composition?report_date=2025-12-31",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{composition}");
        assert_eq!(composition["report_date"], "2025-12-31");
        assert_eq!(composition["items"][0]["item_name"], "IT分销及增值服务");
        assert_eq!(composition["items"][0]["revenue"], 135_519_017_296.02);

        let (status, _) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/business-composition?report_date=bad",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, changes) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/capital-changes?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{changes}");
        assert_eq!(changes["items"][0]["change_date"], "2026-03-31");
        assert_eq!(changes["items"][0]["change_shares"], 20_000_000.0);

        let (status, buybacks) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/buybacks?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{buybacks}");
        assert_eq!(
            buybacks["items"][0]["latest_announcement_date"],
            "2025-10-10"
        );
        assert_eq!(buybacks["items"][0]["progress"], "回购完成");

        let (status, listings) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/restricted-listings?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{listings}");
        assert_eq!(listings["items"][0]["unlock_date"], "2023-06-12");
        assert_eq!(listings["items"][0]["unlock_shares"], 5680.0);

        let (status, details) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/restricted-details?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{details}");
        assert_eq!(details["items"][0]["shareholder_name"], "股东A");
        assert_eq!(details["items"][0]["unlock_quantity"], 123_456.0);

        let (status, status_body) =
            request_json(state, "GET", "/api/stocks/sz000034/data-status").await;
        assert_eq!(status, StatusCode::OK, "{status_body}");
        assert_eq!(
            status_body["missing_fields"]["financials"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            status_body["missing_fields"]["valuation"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn missing_data_and_old_fetch_stay_explicit_without_network() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_stock_profile(&StockProfileRow {
                code: "sz000001".to_owned(),
                name: Some("平安银行".to_owned()),
                market: None,
                industry_code: None,
                industry_name: None,
                province_code: None,
                ipo_date: None,
                total_shares: None,
                float_shares: None,
                shareholders: None,
                stock_type: None,
                themes_json: None,
                source: "f10.stock_info".to_owned(),
                fetched_at: "2026-01-01T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        let state = crate::server::test_console_state(store);

        let (status, body) =
            request_json(state.clone(), "GET", "/api/stocks/sz000001/overview").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data_status"]["status"], "partial");
        assert_eq!(body["data_status"]["stale"], true);
        assert_eq!(body["data_status"]["financials_status"], "missing");
        assert_eq!(body["data_status"]["valuation_status"], "missing");
        assert_eq!(body["data_status"]["statements_status"], "missing");
        assert_eq!(body["data_status"]["capital_structure_status"], "missing");
        assert_eq!(body["data_status"]["shareholder_counts_status"], "missing");
        assert_eq!(body["data_status"]["dividends_status"], "missing");
        assert!(body["data_status"]["missing_fields"]["profile"]
            .as_array()
            .unwrap()
            .contains(&json!("market")));
        assert!(body["financials"]["latest_period"].is_null());
        assert!(body["valuation"]["latest"].is_null());

        let (status, empty) =
            request_json(state.clone(), "GET", "/api/stocks/sz999999/data-status").await;
        assert_eq!(status, StatusCode::OK, "{empty}");
        assert_eq!(empty["status"], "empty");

        let (status, _) = request_json(state, "GET", "/api/stocks/not-a-code/overview").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn rebuild_endpoint_projects_existing_local_raw_data_without_gateway() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_f10_document(
                "000034",
                "HQServ.hq_nlp_gpsj",
                "default",
                &json!({
                    "entry": "HQServ.hq_nlp_gpsj",
                    "result_sets": [{"rows": [{"DATE": "20260528", "PETTM": "49.31"}]}]
                }),
                "2026-12-23T01:00:00.000Z",
                Some(1),
            )
            .unwrap();
        store
            .upsert_financial_snapshot(
                &FinancialSnapshotRow {
                    code: "sz000034".to_owned(),
                    updated_date: "2026-09-30".to_owned(),
                    ipo_date: Some("1994-05-09".to_owned()),
                    eps: Some(0.5),
                    bvps: None,
                    total_assets: None,
                    net_assets: None,
                    revenue: Some(300.0),
                    net_profit: None,
                    operating_profit: None,
                    total_shares: None,
                    float_shares: None,
                    shareholders: None,
                    province_code: None,
                    industry_code: Some(1),
                },
                Some(1),
            )
            .unwrap();
        let state = crate::server::test_console_state(store);

        let (status, body) = request_json(
            state.clone(),
            "POST",
            "/api/stocks/sz000034/projection/rebuild",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["rebuilt"]["valuations"].as_u64().unwrap() >= 1);
        assert!(body["rebuilt"]["metrics"].as_u64().unwrap() >= 2);

        let (status, stat) = request_json(state, "GET", "/api/stocks/sz000034/data-status").await;
        assert_eq!(status, StatusCode::OK, "{stat}");
        assert_eq!(stat["valuation_status"], "present");
        assert_eq!(stat["financials_status"], "present");
        assert_eq!(stat["profile_status"], "present");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_codes_gain_the_right_exchange() {
        assert_eq!(normalize_code("600519").as_deref(), Some("sh600519"));
        assert_eq!(normalize_code("000001").as_deref(), Some("sz000001"));
        assert_eq!(normalize_code("300750").as_deref(), Some("sz300750"));
        assert_eq!(normalize_code("830799").as_deref(), Some("bj830799"));
    }

    #[test]
    fn prefixed_and_upper_case_codes_are_normalised() {
        assert_eq!(normalize_code("SH600519").as_deref(), Some("sh600519"));
        assert_eq!(normalize_code(" sz000001 ").as_deref(), Some("sz000001"));
        assert_eq!(normalize_code("sh60051"), None);
        assert_eq!(normalize_code("贵州茅台"), None);
    }

    #[test]
    fn the_index_cache_is_used_until_it_expires() {
        let index = StockIndex::new();
        assert!(index.fresh().is_none());
        index.store(vec![Stock {
            code: "sh600519".to_owned(),
            name: "贵州茅台".to_owned(),
        }]);
        assert_eq!(index.fresh().map(|list| list.len()), Some(1));
        // 手动把时间戳推回过期之前，验证 fresh 只看 TTL。
        {
            let mut guard = index.lock();
            if let Some((at, _)) = guard.as_mut() {
                *at = Instant::now() - INDEX_TTL - Duration::from_secs(1);
            }
        }
        assert!(index.fresh().is_none());
    }
}
