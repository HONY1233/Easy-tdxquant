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
    StockAllotmentDateRow, StockAllotmentDetailRow, StockBondHolderRow,
    StockBusinessCompositionRow, StockBuybackRow, StockCapitalChangeRow, StockControllerRow,
    StockDividendRow, StockF10RawRow, StockFinanceDiagnosisRow, StockFinanceReviewRow,
    StockFinancialMetricRow, StockFinancialPeriodRow, StockFinancialStatementRow,
    StockGuaranteeRow, StockIndexChangeRow, StockInstitutionRow, StockInstitutionTypeRow,
    StockNewsCacheRow, StockNorthboundHoldingRow, StockOverallRatingRow, StockProfileRow,
    StockProfitForecastActualRow, StockProfitForecastRow, StockResearchReportRow,
    StockRestrictedDetailRow, StockRestrictedListingRow, StockShareCapitalRow,
    StockShareholderChangePlanRow, StockShareholderChangeRow, StockShareholderCountRow,
    StockShareholderRankingRow, StockSupervisionMeasureRow, StockTopCirculatingSnapshotRow,
    StockTopShareholderRow, StockValuationSnapshotRow, StockViolationRow, Store,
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
        .route(
            "/api/stocks/{code}/shareholder-controllers",
            get(shareholder_controllers),
        )
        .route("/api/stocks/{code}/top-shareholders", get(top_shareholders))
        .route(
            "/api/stocks/{code}/shareholder-changes",
            get(shareholder_changes),
        )
        .route(
            "/api/stocks/{code}/shareholder-change-plans",
            get(shareholder_change_plans),
        )
        .route("/api/stocks/{code}/institutions", get(institutions))
        .route(
            "/api/stocks/{code}/institution-types",
            get(institution_types),
        )
        .route(
            "/api/stocks/{code}/shareholder-rankings",
            get(shareholder_rankings),
        )
        .route(
            "/api/stocks/{code}/top-circulating-snapshots",
            get(top_circulating_snapshots),
        )
        .route("/api/stocks/{code}/bond-holders", get(bond_holders))
        .route("/api/stocks/{code}/overall-ratings", get(overall_ratings))
        .route("/api/stocks/{code}/profit-forecasts", get(profit_forecasts))
        .route(
            "/api/stocks/{code}/profit-forecast-actuals",
            get(profit_forecast_actuals),
        )
        .route(
            "/api/stocks/{code}/finance-diagnoses",
            get(finance_diagnoses),
        )
        .route("/api/stocks/{code}/violations", get(violations))
        .route("/api/stocks/{code}/guarantees", get(guarantees))
        .route(
            "/api/stocks/{code}/northbound-holdings",
            get(northbound_holdings),
        )
        .route("/api/stocks/{code}/allotment-dates", get(allotment_dates))
        .route(
            "/api/stocks/{code}/allotment-details",
            get(allotment_details),
        )
        .route("/api/stocks/{code}/index-changes", get(index_changes))
        .route("/api/stocks/{code}/research-reports", get(research_reports))
        .route(
            "/api/stocks/{code}/supervision-measures",
            get(supervision_measures),
        )
        .route("/api/stocks/{code}/finance-reviews", get(finance_reviews))
        .route("/api/stocks/{code}/news-cache", get(news_cache))
        .route("/api/stocks/{code}/digest", get(digest_rows))
        .route("/api/stocks/{code}/f10/raw", get(f10_raw_rows))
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
    controllers: Vec<StockControllerRow>,
    top_shareholders: Vec<StockTopShareholderRow>,
    shareholder_changes: Vec<StockShareholderChangeRow>,
    shareholder_change_plans: Vec<StockShareholderChangePlanRow>,
    institutions: Vec<StockInstitutionRow>,
    institution_types: Vec<StockInstitutionTypeRow>,
    shareholder_rankings: Vec<StockShareholderRankingRow>,
    top_circulating_snapshots: Vec<StockTopCirculatingSnapshotRow>,
    bond_holders: Vec<StockBondHolderRow>,
    overall_ratings: Vec<StockOverallRatingRow>,
    profit_forecasts: Vec<StockProfitForecastRow>,
    profit_forecast_actuals: Vec<StockProfitForecastActualRow>,
    finance_diagnoses: Vec<StockFinanceDiagnosisRow>,
    violations: Vec<StockViolationRow>,
    guarantees: Vec<StockGuaranteeRow>,
    northbound_holdings: Vec<StockNorthboundHoldingRow>,
    allotment_dates: Vec<StockAllotmentDateRow>,
    allotment_details: Vec<StockAllotmentDetailRow>,
    index_changes: Vec<StockIndexChangeRow>,
    research_reports: Vec<StockResearchReportRow>,
    supervision_measures: Vec<StockSupervisionMeasureRow>,
    finance_reviews: Vec<StockFinanceReviewRow>,
    news_cache: Vec<StockNewsCacheRow>,
    raw_rows_count: i64,
    raw_sections: Vec<(String, String, i64)>,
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
        controllers: store.list_stock_controllers(code, 200, 0)?,
        top_shareholders: store.list_stock_top_shareholders(code, 500, 0)?,
        shareholder_changes: store.list_stock_shareholder_changes(code, 200, 0)?,
        shareholder_change_plans: store.list_stock_shareholder_change_plans(code, 200, 0)?,
        institutions: store.list_stock_institutions(code, 200, 0)?,
        institution_types: store.list_stock_institution_types(code, 500, 0)?,
        shareholder_rankings: store.list_stock_shareholder_rankings(code, 500, 0)?,
        top_circulating_snapshots: store.list_stock_top_circulating_snapshots(code, 200, 0)?,
        bond_holders: store.list_stock_bond_holders(code, 200, 0)?,
        overall_ratings: store.list_stock_overall_ratings(code, 200, 0)?,
        profit_forecasts: store.list_stock_profit_forecasts(code, 200, 0)?,
        profit_forecast_actuals: store.list_stock_profit_forecast_actuals(code, 200, 0)?,
        finance_diagnoses: store.list_stock_finance_diagnoses(code, 200, 0)?,
        violations: store.list_stock_violations(code, 200, 0)?,
        guarantees: store.list_stock_guarantees(code, 200, 0)?,
        northbound_holdings: store.list_stock_northbound_holdings(code, 200, 0)?,
        allotment_dates: store.list_stock_allotment_dates(code, 200, 0)?,
        allotment_details: store.list_stock_allotment_details(code, 2000, 0)?,
        index_changes: store.list_stock_index_changes(code, 200, 0)?,
        research_reports: store.list_stock_research_reports(code, 500, 0)?,
        supervision_measures: store.list_stock_supervision_measures(code, 500, 0)?,
        finance_reviews: store.list_stock_finance_reviews(code, 500, 0)?,
        news_cache: store.list_stock_news_cache(code, None, None, None, 500, 0)?,
        raw_rows_count: store.count_stock_f10_raw_rows(code)?,
        raw_sections: store.list_stock_f10_raw_sections(code)?,
    })
}

fn raw_sections_value(sections: &[(String, String, i64)]) -> Value {
    Value::Array(
        sections
            .iter()
            .map(|(entry, section, rows)| json!({"entry": entry, "section": section, "rows": rows}))
            .collect(),
    )
}

fn has_raw_section(sections: &[(String, String, i64)], entry: &str, section: &str) -> bool {
    sections.iter().any(|(item_entry, item_section, rows)| {
        item_entry == entry && item_section == section && *rows > 0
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
        .chain(bundle.violations.iter().map(|row| row.fetched_at.as_str()))
        .chain(bundle.guarantees.iter().map(|row| row.fetched_at.as_str()))
        .chain(
            bundle
                .northbound_holdings
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .allotment_dates
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .allotment_details
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .index_changes
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .shareholder_rankings
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .top_circulating_snapshots
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .bond_holders
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .overall_ratings
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .research_reports
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .supervision_measures
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(
            bundle
                .finance_reviews
                .iter()
                .map(|row| row.fetched_at.as_str()),
        )
        .chain(bundle.news_cache.iter().map(|row| row.fetched_at.as_str()))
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
    let controllers_present = !bundle.controllers.is_empty();
    let top_shareholders_present = !bundle.top_shareholders.is_empty();
    let shareholder_changes_present = !bundle.shareholder_changes.is_empty();
    let shareholder_change_plans_present = !bundle.shareholder_change_plans.is_empty();
    let institutions_present = !bundle.institutions.is_empty();
    let institution_types_present = !bundle.institution_types.is_empty();
    let profit_forecasts_present = !bundle.profit_forecasts.is_empty();
    let profit_forecast_actuals_present = !bundle.profit_forecast_actuals.is_empty();
    let finance_diagnoses_present = !bundle.finance_diagnoses.is_empty();
    let violations_present = !bundle.violations.is_empty();
    let guarantees_present = !bundle.guarantees.is_empty();
    let northbound_present = !bundle.northbound_holdings.is_empty();
    let allotment_dates_present = !bundle.allotment_dates.is_empty();
    let allotment_details_present = !bundle.allotment_details.is_empty();
    let index_changes_present = !bundle.index_changes.is_empty();
    let shareholder_rankings_present = !bundle.shareholder_rankings.is_empty();
    let top_circulating_present = !bundle.top_circulating_snapshots.is_empty();
    let bond_holders_present = !bundle.bond_holders.is_empty();
    let overall_ratings_present = !bundle.overall_ratings.is_empty();
    let research_reports_present = !bundle.research_reports.is_empty();
    let supervision_measures_present = !bundle.supervision_measures.is_empty();
    let finance_reviews_present = !bundle.finance_reviews.is_empty();
    let news_cache_present = !bundle.news_cache.is_empty();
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
    let raw_status = |present: bool, entry: &str, section: &str| {
        if present {
            "present"
        } else if has_raw_section(&bundle.raw_sections, entry, section) {
            "raw_only"
        } else {
            "missing"
        }
    };
    let violations_status = raw_status(violations_present, "CWServ.tdxf10_gg_zbyz", "wgcl");
    let guarantees_status = raw_status(guarantees_present, "CWServ.tdxf10_gg_zbyz", "dbmx");
    let northbound_status = raw_status(northbound_present, "CWServ.tdxf10_gg_zlcc", "bszj");
    let allotment_dates_status = raw_status(
        allotment_dates_present,
        "CWServ.tdxf10_gg_fhrz_zfhpmx",
        "zfpg_bgq",
    );
    let allotment_details_status = raw_status(
        allotment_details_present,
        "CWServ.tdxf10_gg_fhrz_zfhpmx",
        "zfpg",
    );
    let index_changes_status = raw_status(index_changes_present, "CWServ.tdxf10_gg_gsgk", "9");
    let shareholder_rankings_status = raw_status(
        shareholder_rankings_present,
        "CWServ.tdxf10_gg_gdyj",
        "ranking",
    );
    let top_circulating_status = raw_status(
        top_circulating_present,
        "CWServ.tdxf10_gg_gdyj",
        "top_circulating",
    );
    let bond_holders_status = raw_status(bond_holders_present, "CWServ.tdxf10_gg_gdyj", "bonds");
    let institution_holdings_status = raw_status(
        false,
        "CWServ.tdxf10_gg_gdyj_jgcgmx",
        "institution_holdings",
    );
    let overall_ratings_status = raw_status(overall_ratings_present, "CWServ.tdxf10_gg_ggzp", "pf");
    let research_reports_status =
        raw_status(research_reports_present, "CWServ.tdxf10_gg_gszx", "gsyj");
    let supervision_measures_status = raw_status(
        supervision_measures_present,
        "CWServ.tdxf10_gg_gszx",
        "jgcs",
    );
    let finance_reviews_status = raw_status(
        finance_reviews_present,
        "CWServ.tdxf10_gg_cwfx_cbdp",
        "finance_review",
    );
    let news_cache_raw_present = ["gg", "xw", "ly"]
        .into_iter()
        .any(|kind| has_raw_section(&bundle.raw_sections, "CWSearch.tzx_rcache", kind));
    let news_cache_status = if news_cache_present {
        "present"
    } else if news_cache_raw_present {
        "raw_only"
    } else {
        "missing"
    };
    let digest_sections: Vec<Value> = bundle
        .raw_sections
        .iter()
        .filter(|(entry, _, _)| {
            matches!(
                entry.as_str(),
                "CWServ.tdxf10_gg_zxts" | "CWServ.tdxf10_gg_zxtstzzhd"
            )
        })
        .map(|(entry, section, rows)| json!({"entry": entry, "section": section, "rows": rows}))
        .collect();
    let digest_status = if digest_sections.is_empty() {
        "missing"
    } else {
        "raw_only"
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
        "shareholder_controllers_status": if controllers_present { "present" } else { "missing" },
        "top_shareholders_status": if top_shareholders_present { "present" } else { "missing" },
        "shareholder_changes_status": if shareholder_changes_present { "present" } else { "missing" },
        "shareholder_change_plans_status": if shareholder_change_plans_present { "present" } else { "missing" },
        "institutions_status": if institutions_present { "present" } else { "missing" },
        "institution_types_status": if institution_types_present { "present" } else { "missing" },
        "profit_forecasts_status": if profit_forecasts_present { "present" } else { "missing" },
        "profit_forecast_actuals_status": if profit_forecast_actuals_present { "present" } else { "missing" },
        "finance_diagnoses_status": if finance_diagnoses_present { "present" } else { "missing" },
        "violations_status": violations_status,
        "guarantees_status": guarantees_status,
        "northbound_holdings_status": northbound_status,
        "allotment_dates_status": allotment_dates_status,
        "allotment_details_status": allotment_details_status,
        "index_changes_status": index_changes_status,
        "shareholder_rankings_status": shareholder_rankings_status,
        "top_circulating_snapshots_status": top_circulating_status,
        "bond_holders_status": bond_holders_status,
        "institution_holdings_status": institution_holdings_status,
        "overall_ratings_status": overall_ratings_status,
        "research_reports_status": research_reports_status,
        "supervision_measures_status": supervision_measures_status,
        "finance_reviews_status": finance_reviews_status,
        "news_cache_status": news_cache_status,
        "digest_status": digest_status,
        "digest_sections": digest_sections,
        "raw_f10_status": if bundle.raw_rows_count > 0 { "present" } else { "missing" },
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
        "shareholder_controllers_present": controllers_present,
        "top_shareholders_present": top_shareholders_present,
        "shareholder_changes_present": shareholder_changes_present,
        "shareholder_change_plans_present": shareholder_change_plans_present,
        "institutions_present": institutions_present,
        "institution_types_present": institution_types_present,
        "profit_forecasts_present": profit_forecasts_present,
        "profit_forecast_actuals_present": profit_forecast_actuals_present,
        "finance_diagnoses_present": finance_diagnoses_present,
        "violations_present": violations_present,
        "guarantees_present": guarantees_present,
        "northbound_holdings_present": northbound_present,
        "allotment_dates_present": allotment_dates_present,
        "allotment_details_present": allotment_details_present,
        "index_changes_present": index_changes_present,
        "shareholder_rankings_present": shareholder_rankings_present,
        "top_circulating_snapshots_present": top_circulating_present,
        "bond_holders_present": bond_holders_present,
        "overall_ratings_present": overall_ratings_present,
        "research_reports_present": research_reports_present,
        "supervision_measures_present": supervision_measures_present,
        "finance_reviews_present": finance_reviews_present,
        "news_cache_present": news_cache_present,
        "raw_f10_present": bundle.raw_rows_count > 0,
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
        "stock_controller_rows": bundle.controllers.len(),
        "stock_top_shareholder_rows": bundle.top_shareholders.len(),
        "stock_shareholder_change_rows": bundle.shareholder_changes.len(),
        "stock_shareholder_change_plan_rows": bundle.shareholder_change_plans.len(),
        "stock_institution_rows": bundle.institutions.len(),
        "stock_institution_type_rows": bundle.institution_types.len(),
        "stock_profit_forecast_rows": bundle.profit_forecasts.len(),
        "stock_profit_forecast_actual_rows": bundle.profit_forecast_actuals.len(),
        "stock_finance_diagnosis_rows": bundle.finance_diagnoses.len(),
        "stock_violation_rows": bundle.violations.len(),
        "stock_guarantee_rows": bundle.guarantees.len(),
        "stock_northbound_holding_rows": bundle.northbound_holdings.len(),
        "stock_allotment_date_rows": bundle.allotment_dates.len(),
        "stock_allotment_detail_rows": bundle.allotment_details.len(),
        "stock_index_change_rows": bundle.index_changes.len(),
        "stock_shareholder_ranking_rows": bundle.shareholder_rankings.len(),
        "stock_top_circulating_snapshot_rows": bundle.top_circulating_snapshots.len(),
        "stock_bond_holder_rows": bundle.bond_holders.len(),
        "stock_overall_rating_rows": bundle.overall_ratings.len(),
        "stock_research_report_rows": bundle.research_reports.len(),
        "stock_supervision_measure_rows": bundle.supervision_measures.len(),
        "stock_finance_review_rows": bundle.finance_reviews.len(),
        "stock_news_cache_rows": bundle.news_cache.len(),
        "stock_f10_raw_row_count": bundle.raw_rows_count,
        "stock_f10_raw_sections": raw_sections_value(&bundle.raw_sections),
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
        "latest_controller_report_date": bundle.controllers.first().map(|row| row.report_date.as_str()),
        "latest_top_shareholder_report_date": bundle
            .top_shareholders
            .first()
            .map(|row| row.report_date.as_str()),
        "latest_shareholder_change_date": bundle
            .shareholder_changes
            .first()
            .map(|row| row.start_date.as_str()),
        "latest_shareholder_plan_announcement_date": bundle
            .shareholder_change_plans
            .first()
            .map(|row| row.latest_announcement_date.as_str()),
        "latest_institution_report_date": bundle.institutions.first().map(|row| row.report_date.as_str()),
        "latest_institution_type_report_date": bundle
            .institution_types
            .first()
            .map(|row| row.report_date.as_str()),
        "latest_profit_forecast_base_year": bundle
            .profit_forecasts
            .first()
            .map(|row| row.base_year.as_str()),
        "latest_profit_forecast_actual_year": bundle
            .profit_forecast_actuals
            .first()
            .map(|row| row.year.as_str()),
        "latest_finance_diagnosis_report_date": bundle
            .finance_diagnoses
            .first()
            .map(|row| row.report_date.as_str()),
        "latest_violation_filing_date": bundle
            .violations
            .first()
            .and_then(|row| row.filing_date.as_deref()),
        "latest_guarantee_report_date": bundle
            .guarantees
            .first()
            .and_then(|row| row.report_date.as_deref()),
        "latest_northbound_metric_date": bundle
            .northbound_holdings
            .first()
            .map(|row| row.metric_date.as_str()),
        "latest_allotment_date": bundle
            .allotment_dates
            .first()
            .map(|row| row.allotment_date.as_str()),
        "latest_allotment_detail_date": bundle
            .allotment_details
            .first()
            .map(|row| row.allotment_date.as_str()),
        "latest_index_change_adjust_date": bundle
            .index_changes
            .first()
            .and_then(|row| row.adjust_date.as_deref()),
        "latest_top_circulating_report_date": bundle
            .top_circulating_snapshots
            .first()
            .map(|row| row.report_date.as_str()),
        "latest_overall_rating_date": bundle
            .overall_ratings
            .first()
            .map(|row| row.as_of_date.as_str()),
        "latest_research_report_date": bundle
            .research_reports
            .first()
            .and_then(|row| row.report_date.as_deref()),
        "latest_supervision_publish_date": bundle
            .supervision_measures
            .first()
            .and_then(|row| row.publish_date.as_deref()),
        "latest_finance_review_date": bundle
            .finance_reviews
            .first()
            .and_then(|row| row.review_date.as_deref()),
        "latest_news_cache_date": bundle
            .news_cache
            .first()
            .and_then(|row| row.issue_date.as_deref().or(row.start_date.as_deref())),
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
                "shareholder_controllers": {
                    "latest": bundle.controllers.first(),
                    "count": bundle.controllers.len(),
                },
                "top_shareholders": {
                    "latest": bundle.top_shareholders.first(),
                    "count": bundle.top_shareholders.len(),
                },
                "shareholder_changes": {
                    "latest": bundle.shareholder_changes.first(),
                    "count": bundle.shareholder_changes.len(),
                },
                "shareholder_change_plans": {
                    "latest": bundle.shareholder_change_plans.first(),
                    "count": bundle.shareholder_change_plans.len(),
                },
                "institutions": {
                    "latest": bundle.institutions.first(),
                    "count": bundle.institutions.len(),
                },
                "institution_types": {
                    "latest": bundle.institution_types.first(),
                    "count": bundle.institution_types.len(),
                },
                "profit_forecasts": {
                    "latest": bundle.profit_forecasts.first(),
                    "count": bundle.profit_forecasts.len(),
                },
                "profit_forecast_actuals": {
                    "latest": bundle.profit_forecast_actuals.first(),
                    "count": bundle.profit_forecast_actuals.len(),
                },
                "finance_diagnoses": {
                    "latest": bundle.finance_diagnoses.first(),
                    "count": bundle.finance_diagnoses.len(),
                },
                "violations": {
                    "latest": bundle.violations.first(),
                    "count": bundle.violations.len(),
                },
                "guarantees": {
                    "latest": bundle.guarantees.first(),
                    "count": bundle.guarantees.len(),
                },
                "northbound_holdings": {
                    "latest": bundle.northbound_holdings.first(),
                    "count": bundle.northbound_holdings.len(),
                },
                "allotment_dates": {
                    "latest": bundle.allotment_dates.first(),
                    "count": bundle.allotment_dates.len(),
                },
                "allotment_details": {
                    "latest": bundle.allotment_details.first(),
                    "count": bundle.allotment_details.len(),
                },
                "index_changes": {
                    "latest": bundle.index_changes.first(),
                    "count": bundle.index_changes.len(),
                },
                "shareholder_rankings": {
                    "latest": bundle.shareholder_rankings.first(),
                    "count": bundle.shareholder_rankings.len(),
                },
                "top_circulating_snapshots": {
                    "latest": bundle.top_circulating_snapshots.first(),
                    "count": bundle.top_circulating_snapshots.len(),
                },
                "bond_holders": {
                    "latest": bundle.bond_holders.first(),
                    "count": bundle.bond_holders.len(),
                },
                "overall_ratings": {
                    "latest": bundle.overall_ratings.first(),
                    "count": bundle.overall_ratings.len(),
                },
                "research_reports": {
                    "latest": bundle.research_reports.first(),
                    "count": bundle.research_reports.len(),
                },
                "supervision_measures": {
                    "latest": bundle.supervision_measures.first(),
                    "count": bundle.supervision_measures.len(),
                },
                "finance_reviews": {
                    "latest": bundle.finance_reviews.first(),
                    "count": bundle.finance_reviews.len(),
                },
                "news_cache": {
                    "latest": bundle.news_cache.first(),
                    "count": bundle.news_cache.len(),
                },
                "f10_raw": {
                    "count": bundle.raw_rows_count,
                    "sections": raw_sections_value(&bundle.raw_sections),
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

async fn shareholder_controllers(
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
        tokio::task::spawn_blocking(move || store.list_stock_controllers(&lookup, limit, offset))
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

async fn top_shareholders(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(500).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_top_shareholders(&lookup, limit, offset)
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

async fn shareholder_changes(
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
        store.list_stock_shareholder_changes(&lookup, limit, offset)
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

async fn shareholder_change_plans(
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
        store.list_stock_shareholder_change_plans(&lookup, limit, offset)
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

async fn institutions(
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
        tokio::task::spawn_blocking(move || store.list_stock_institutions(&lookup, limit, offset))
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

async fn institution_types(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(500).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_institution_types(&lookup, limit, offset)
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

async fn profit_forecasts(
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
        store.list_stock_profit_forecasts(&lookup, limit, offset)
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

async fn profit_forecast_actuals(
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
        store.list_stock_profit_forecast_actuals(&lookup, limit, offset)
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

async fn finance_diagnoses(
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
        store.list_stock_finance_diagnoses(&lookup, limit, offset)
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

async fn violations(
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
        tokio::task::spawn_blocking(move || store.list_stock_violations(&lookup, limit, offset))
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

async fn guarantees(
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
        tokio::task::spawn_blocking(move || store.list_stock_guarantees(&lookup, limit, offset))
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

async fn northbound_holdings(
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
        store.list_stock_northbound_holdings(&lookup, limit, offset)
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

async fn allotment_dates(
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
        store.list_stock_allotment_dates(&lookup, limit, offset)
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

async fn allotment_details(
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
        store.list_stock_allotment_details(&lookup, limit, offset)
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

async fn index_changes(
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
        tokio::task::spawn_blocking(move || store.list_stock_index_changes(&lookup, limit, offset))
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

async fn shareholder_rankings(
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
        store.list_stock_shareholder_rankings(&lookup, limit, offset)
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

async fn top_circulating_snapshots(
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
        store.list_stock_top_circulating_snapshots(&lookup, limit, offset)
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

async fn bond_holders(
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
        tokio::task::spawn_blocking(move || store.list_stock_bond_holders(&lookup, limit, offset))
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

async fn overall_ratings(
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
        store.list_stock_overall_ratings(&lookup, limit, offset)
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

async fn research_reports(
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
        store.list_stock_research_reports(&lookup, limit, offset)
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

async fn supervision_measures(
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
        store.list_stock_supervision_measures(&lookup, limit, offset)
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

async fn finance_reviews(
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
        store.list_stock_finance_reviews(&lookup, limit, offset)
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
struct NewsCacheQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    kind: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

async fn news_cache(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<NewsCacheQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let kind = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(value) = kind.as_deref() {
        if !matches!(value, "gg" | "xw" | "ly") {
            return ApiError::bad_request(format!("invalid kind {value}; expected gg, xw or ly"))
                .into_response();
        }
    }
    let range = match crate::api_export::date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let kind_label = kind.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_news_cache(
            &lookup,
            kind.as_deref(),
            range.from.as_deref(),
            range.to.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match result {
        Ok(Ok(items)) => Json(json!({
            "code": code,
            "kind": kind_label,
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
struct DigestQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    section: Option<String>,
}

async fn digest_rows(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<DigestQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let section = query
        .section
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(value) = section.as_deref() {
        if !matches!(
            value,
            "tips"
                | "profile"
                | "events"
                | "news"
                | "announcements"
                | "reports"
                | "roadshows"
                | "interaction"
        ) {
            return ApiError::bad_request(format!(
                "invalid digest section {value}; expected tips, profile, events, news, announcements, reports, roadshows or interaction"
            ))
            .into_response();
        }
    }
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let section_label = section.clone();
    let store = state.store_handle();
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_digest_rows(&lookup, section.as_deref(), limit, offset)
    })
    .await;
    match result {
        Ok(Ok(rows)) => Json(json!({
            "code": code,
            "section": section_label,
            "items": rows.iter().map(raw_row_value).collect::<Vec<_>>(),
            "limit": limit,
            "offset": offset,
            "note": "digest rows keep their raw JSON; the method docs confirm no field mapping",
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct RawRowsQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    entry: Option<String>,
    section: Option<String>,
    query_key: Option<String>,
}

fn raw_row_value(row: &StockF10RawRow) -> Value {
    json!({
        "code": row.code,
        "entry": row.entry,
        "section": row.section,
        "query_key": row.query_key,
        "result_set": row.result_set,
        "row_ordinal": row.row_ordinal,
        "row_key": row.row_key,
        "columns": serde_json::from_str::<Value>(&row.columns_json)
            .unwrap_or_else(|_| json!([])),
        "row": serde_json::from_str::<Value>(&row.row_json).unwrap_or(Value::Null),
        "row_cells": row
            .row_cells_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
        "source": row.source,
        "fetched_at": row.fetched_at,
        "run_id": row.run_id,
    })
}

async fn f10_raw_rows(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<RawRowsQuery>,
) -> Response {
    let code = match normalized_path_code(&code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let lookup = code.clone();
    let store = state.store_handle();
    let entry = query.entry;
    let section = query.section;
    let query_key = query.query_key;
    let result = tokio::task::spawn_blocking(move || {
        store.list_stock_f10_raw_rows(
            &lookup,
            entry.as_deref(),
            section.as_deref(),
            query_key.as_deref(),
            limit,
            offset,
        )
    })
    .await;
    match result {
        Ok(Ok(rows)) => Json(json!({
            "code": code,
            "items": rows.iter().map(raw_row_value).collect::<Vec<_>>(),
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
                "controllers": outcome.controllers,
                "top_shareholders": outcome.top_shareholders,
                "shareholder_changes": outcome.shareholder_changes,
                "shareholder_change_plans": outcome.shareholder_change_plans,
                "institution_summaries": outcome.institution_summaries,
                "institution_types": outcome.institution_types,
                "shareholder_rankings": outcome.shareholder_rankings,
                "top_circulating_snapshots": outcome.top_circulating_snapshots,
                "bond_holders": outcome.bond_holders,
                "overall_ratings": outcome.overall_ratings,
                "profit_forecasts": outcome.profit_forecasts,
                "profit_forecast_actuals": outcome.profit_forecast_actuals,
                "finance_diagnoses": outcome.finance_diagnoses,
                "violations": outcome.violations,
                "guarantees": outcome.guarantees,
                "northbound_holdings": outcome.northbound_holdings,
                "allotment_dates": outcome.allotment_dates,
                "allotment_details": outcome.allotment_details,
                "index_changes": outcome.index_changes,
                "research_reports": outcome.research_reports,
                "supervision_measures": outcome.supervision_measures,
                "finance_reviews": outcome.finance_reviews,
                "news_cache_items": outcome.news_cache_items,
                "detail_bodies": outcome.detail_bodies,
                "raw_rows": outcome.raw_rows,
                "raw_only_sections": outcome.raw_only_sections,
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
        store
            .upsert_stock_controller(&StockControllerRow {
                code: "sz000034".to_owned(),
                report_date: "2025-12-31".to_owned(),
                controlling_shareholder: Some("股东甲".to_owned()),
                actual_controller: Some("股东甲".to_owned()),
                ultimate_controller: Some("股东甲".to_owned()),
                controlling_share_pct: Some(17.61),
                controlling_total_pct: Some(17.61),
                controlling_shares: Some(112_146.0),
                control_chain: Some("控制链A".to_owned()),
                control_chain_detail: Some("控制链B".to_owned()),
                controller_summary: Some("股东甲(17.61%)".to_owned()),
                company_full_name: Some("示例股份有限公司".to_owned()),
                source: "f10.shareholders:controller".to_owned(),
                fetched_at: "2026-12-23T02:12:00.000Z".to_owned(),
                run_id: Some(24),
            })
            .unwrap();
        store
            .upsert_stock_top_shareholder(&StockTopShareholderRow {
                code: "sz000034".to_owned(),
                report_date: "2026-06-30".to_owned(),
                shareholder_name: "股东甲".to_owned(),
                rank: "1".to_owned(),
                shares: Some(112_146.0),
                holding_pct: Some(17.61),
                share_nature: Some("流通A股".to_owned()),
                shareholder_type: Some("境内非国有法人".to_owned()),
                source: "f10.shareholders:top".to_owned(),
                fetched_at: "2026-12-23T02:13:00.000Z".to_owned(),
                run_id: Some(25),
            })
            .unwrap();
        store
            .upsert_stock_shareholder_change(&StockShareholderChangeRow {
                code: "sz000034".to_owned(),
                start_date: "2026-01-01".to_owned(),
                end_date: "2026-03-31".to_owned(),
                shareholder_name: "股东乙".to_owned(),
                avg_price: Some(12.5),
                change_shares: Some(200_000.0),
                shares_after: Some(1_200_000.0),
                change_method: "集中竞价".to_owned(),
                identity: Some("董事".to_owned()),
                source: "f10.shareholders:changes".to_owned(),
                fetched_at: "2026-12-23T02:14:00.000Z".to_owned(),
                run_id: Some(26),
            })
            .unwrap();
        store
            .upsert_stock_shareholder_change_plan(&StockShareholderChangePlanRow {
                code: "sz000034".to_owned(),
                latest_announcement_date: "2026-03-13".to_owned(),
                shareholder_name: "股东乙".to_owned(),
                detail_record_id: "1078327".to_owned(),
                direction: Some("减持".to_owned()),
                shareholder_identity: Some("董事".to_owned()),
                planned_max_shares: Some(220_937.0),
                planned_max_pct: Some(0.0305),
                planned_max_amount: Some(3_000_000.0),
                start_date: Some("2026-04-07".to_owned()),
                end_date: Some("2026-07-06".to_owned()),
                progress: Some("进行中".to_owned()),
                source: "f10.shareholders:plan".to_owned(),
                fetched_at: "2026-12-23T02:15:00.000Z".to_owned(),
                run_id: Some(27),
            })
            .unwrap();
        store
            .upsert_stock_institution(&StockInstitutionRow {
                code: "sz000034".to_owned(),
                report_date: "2026-06-30".to_owned(),
                institution_count: Some(42.0),
                total_shares: Some(12_345_678.0),
                change_shares: Some(234_567.0),
                market_value: Some(987_654_321.0),
                holding_pct: Some(15.25),
                market_value_pct: Some(14.75),
                avg_shares: Some(293_944.7),
                source: "f10.shareholders:institutions".to_owned(),
                fetched_at: "2026-12-23T02:16:00.000Z".to_owned(),
                run_id: Some(28),
            })
            .unwrap();
        store
            .upsert_stock_institution_type(&StockInstitutionTypeRow {
                code: "sz000034".to_owned(),
                report_date: "2026-06-30".to_owned(),
                institution_type: "基金".to_owned(),
                shares: Some(8_000_000.0),
                holding_pct: Some(9.88),
                change_value: Some(120_000.0),
                change_text: Some("增持".to_owned()),
                source: "f10.shareholders:institution_types".to_owned(),
                fetched_at: "2026-12-23T02:17:00.000Z".to_owned(),
                run_id: Some(29),
            })
            .unwrap();
        store
            .upsert_stock_profit_forecast(&StockProfitForecastRow {
                code: "sz000034".to_owned(),
                base_year: "2026".to_owned(),
                alignment_flag: Some(0),
                eps_year1: Some(1.183),
                eps_year2: Some(1.513),
                eps_year3: Some(2.0),
                net_profit_year1: Some(85_636.75),
                net_profit_year2: Some(109_685.5),
                net_profit_year3: Some(145_129.25),
                revenue_year1: Some(16_179_042.5),
                revenue_year2: Some(18_074_898.75),
                revenue_year3: Some(20_479_405.0),
                institution_count: Some(18),
                source: "f10.profit_forecast:ylyctj".to_owned(),
                fetched_at: "2026-12-23T02:18:00.000Z".to_owned(),
                run_id: Some(30),
            })
            .unwrap();
        store
            .upsert_stock_profit_forecast_actual(&StockProfitForecastActualRow {
                code: "sz000034".to_owned(),
                year: "2025".to_owned(),
                eps_actual: Some(1.05),
                net_profit_actual: Some(70_000.0),
                source: "f10.profit_forecast:actuals".to_owned(),
                fetched_at: "2026-12-23T02:19:00.000Z".to_owned(),
                run_id: Some(31),
            })
            .unwrap();
        store
            .upsert_stock_finance_diagnosis(&StockFinanceDiagnosisRow {
                code: "sz000034".to_owned(),
                section: "yynl".to_owned(),
                report_date: "2025-12-31".to_owned(),
                stock_name: Some("神州数码".to_owned()),
                benchmark: Some("软件服务".to_owned()),
                rank: Some(12),
                rank_change: Some(3),
                grade_code: Some("A".to_owned()),
                score: Some(78.0),
                percentile: Some(85.5),
                z_value: None,
                source: "f10.finance_diagnosis:yynl".to_owned(),
                fetched_at: "2026-12-23T02:20:00.000Z".to_owned(),
                run_id: Some(32),
            })
            .unwrap();
        store
            .upsert_stock_finance_diagnosis(&StockFinanceDiagnosisRow {
                code: "sz000034".to_owned(),
                section: "zzyj".to_owned(),
                report_date: "2025-12-31".to_owned(),
                stock_name: None,
                benchmark: None,
                rank: None,
                rank_change: None,
                grade_code: None,
                score: None,
                percentile: None,
                z_value: Some(2.35),
                source: "f10.finance_diagnosis:zzyj".to_owned(),
                fetched_at: "2026-12-23T02:21:00.000Z".to_owned(),
                run_id: Some(33),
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
        assert_eq!(overview["shareholder_controllers"]["count"], 1);
        assert_eq!(
            overview["shareholder_controllers"]["latest"]["controlling_shareholder"],
            "股东甲"
        );
        assert_eq!(
            overview["top_shareholders"]["latest"]["shareholder_name"],
            "股东甲"
        );
        assert_eq!(
            overview["shareholder_changes"]["latest"]["shareholder_name"],
            "股东乙"
        );
        assert_eq!(
            overview["shareholder_change_plans"]["latest"]["direction"],
            "减持"
        );
        assert_eq!(overview["institutions"]["count"], 1);
        assert_eq!(
            overview["institutions"]["latest"]["institution_count"],
            42.0
        );
        assert_eq!(
            overview["institution_types"]["latest"]["institution_type"],
            "基金"
        );
        assert_eq!(
            overview["institution_types"]["latest"]["change_text"],
            "增持"
        );
        assert_eq!(overview["profit_forecasts"]["count"], 1);
        assert_eq!(overview["profit_forecasts"]["latest"]["eps_year1"], 1.183);
        assert_eq!(overview["profit_forecast_actuals"]["count"], 1);
        assert_eq!(
            overview["profit_forecast_actuals"]["latest"]["year"],
            "2025"
        );
        assert_eq!(overview["finance_diagnoses"]["count"], 2);
        assert_eq!(overview["finance_diagnoses"]["latest"]["section"], "yynl");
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
        assert_eq!(
            overview["data_status"]["shareholder_controllers_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["top_shareholders_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["shareholder_changes_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["shareholder_change_plans_status"],
            "present"
        );
        assert_eq!(overview["data_status"]["stock_controller_rows"], 1);
        assert_eq!(overview["data_status"]["stock_top_shareholder_rows"], 1);
        assert_eq!(overview["data_status"]["stock_shareholder_change_rows"], 1);
        assert_eq!(
            overview["data_status"]["stock_shareholder_change_plan_rows"],
            1
        );
        assert_eq!(
            overview["data_status"]["latest_controller_report_date"],
            "2025-12-31"
        );
        assert_eq!(
            overview["data_status"]["latest_top_shareholder_report_date"],
            "2026-06-30"
        );
        assert_eq!(
            overview["data_status"]["latest_shareholder_change_date"],
            "2026-01-01"
        );
        assert_eq!(
            overview["data_status"]["latest_shareholder_plan_announcement_date"],
            "2026-03-13"
        );
        assert_eq!(overview["data_status"]["institutions_status"], "present");
        assert_eq!(
            overview["data_status"]["institution_types_status"],
            "present"
        );
        assert_eq!(overview["data_status"]["stock_institution_rows"], 1);
        assert_eq!(overview["data_status"]["stock_institution_type_rows"], 1);
        assert_eq!(
            overview["data_status"]["latest_institution_report_date"],
            "2026-06-30"
        );
        assert_eq!(
            overview["data_status"]["latest_institution_type_report_date"],
            "2026-06-30"
        );
        assert_eq!(
            overview["data_status"]["profit_forecasts_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["profit_forecast_actuals_status"],
            "present"
        );
        assert_eq!(
            overview["data_status"]["finance_diagnoses_status"],
            "present"
        );
        assert_eq!(overview["data_status"]["stock_profit_forecast_rows"], 1);
        assert_eq!(
            overview["data_status"]["stock_profit_forecast_actual_rows"],
            1
        );
        assert_eq!(overview["data_status"]["stock_finance_diagnosis_rows"], 2);
        assert_eq!(
            overview["data_status"]["latest_profit_forecast_base_year"],
            "2026"
        );
        assert_eq!(
            overview["data_status"]["latest_profit_forecast_actual_year"],
            "2025"
        );
        assert_eq!(
            overview["data_status"]["latest_finance_diagnosis_report_date"],
            "2025-12-31"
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

        let (status, controllers) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/shareholder-controllers?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{controllers}");
        assert_eq!(controllers["items"][0]["report_date"], "2025-12-31");
        assert_eq!(controllers["items"][0]["controlling_shareholder"], "股东甲");

        let (status, top) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/top-shareholders?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{top}");
        assert_eq!(top["items"][0]["report_date"], "2026-06-30");
        assert_eq!(top["items"][0]["shares"], 112_146.0);

        let (status, holder_changes) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/shareholder-changes?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{holder_changes}");
        assert_eq!(holder_changes["items"][0]["start_date"], "2026-01-01");
        assert_eq!(holder_changes["items"][0]["change_shares"], 200_000.0);

        let (status, plans) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/shareholder-change-plans?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{plans}");
        assert_eq!(plans["items"][0]["latest_announcement_date"], "2026-03-13");
        assert_eq!(plans["items"][0]["direction"], "减持");

        let (status, inst) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/institutions?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{inst}");
        assert_eq!(inst["items"][0]["report_date"], "2026-06-30");
        assert_eq!(inst["items"][0]["institution_count"], 42.0);

        let (status, inst_types) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/institution-types?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{inst_types}");
        assert_eq!(inst_types["items"][0]["institution_type"], "基金");
        assert_eq!(inst_types["items"][0]["change_value"], 120_000.0);

        let (status, forecast_body) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/profit-forecasts?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{forecast_body}");
        assert_eq!(forecast_body["items"][0]["base_year"], "2026");
        assert_eq!(forecast_body["items"][0]["institution_count"], 18);

        let (status, actual_body) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/profit-forecast-actuals?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{actual_body}");
        assert_eq!(actual_body["items"][0]["year"], "2025");
        assert_eq!(actual_body["items"][0]["net_profit_actual"], 70_000.0);

        let (status, diagnosis_body) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/finance-diagnoses?limit=5&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{diagnosis_body}");
        assert_eq!(diagnosis_body["items"][0]["section"], "yynl");
        assert_eq!(diagnosis_body["items"][0]["score"], 78.0);
        assert_eq!(diagnosis_body["items"][1]["z_value"], 2.35);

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
        for field in [
            "shareholder_rankings",
            "top_circulating_snapshots",
            "bond_holders",
            "overall_ratings",
        ] {
            assert!(
                body["rebuilt"][field].is_u64(),
                "rebuild response must include {field}: {body}"
            );
        }

        let (status, stat) = request_json(state, "GET", "/api/stocks/sz000034/data-status").await;
        assert_eq!(status, StatusCode::OK, "{stat}");
        assert_eq!(stat["valuation_status"], "present");
        assert_eq!(stat["financials_status"], "present");
        assert_eq!(stat["profile_status"], "present");
    }

    #[tokio::test]
    async fn governance_holdings_allotment_and_raw_endpoints_are_paginated_and_read_only() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let code = "sz000034";
        store
            .upsert_stock_violation(&StockViolationRow {
                code: code.to_owned(),
                row_key: "rec_id:1002115".to_owned(),
                detail_id: Some("1002115".to_owned()),
                filing_date: Some("2025-07-03".to_owned()),
                progress: Some("案情进展".to_owned()),
                penalty_decision: Some("处罚决定".to_owned()),
                penalty_published_date: Some("2025-07-10".to_owned()),
                case_type: Some("立案类型".to_owned()),
                extension: None,
                query_key: "q1:aa".to_owned(),
                source: "f10.governance:wgcl".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"rec_id":1002115}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_guarantee(&StockGuaranteeRow {
                code: code.to_owned(),
                row_key: "rs0:r0".to_owned(),
                report_date: Some("2025-12-31".to_owned()),
                guarantor: Some("担保方".to_owned()),
                guaranteed_party: Some("被担保方".to_owned()),
                amount: Some(1234.5),
                currency: Some("人民币".to_owned()),
                guarantee_type: Some("连带责任".to_owned()),
                completed_text: Some("否".to_owned()),
                related_party_text: Some("是".to_owned()),
                actual_date: Some("2025-06-01".to_owned()),
                term: Some("3年".to_owned()),
                query_key: "q1:bb".to_owned(),
                source: "f10.governance:dbmx".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"N001":"20251231"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_northbound_holding(&StockNorthboundHoldingRow {
                code: code.to_owned(),
                metric_date: "2026-03-31".to_owned(),
                holding_pct: Some(0.63),
                holding_shares: Some(4_604_186.0),
                change_shares: Some(-1_960_712.0),
                change_pct: Some(-29.8666),
                close_price: Some(33.37),
                query_key: "q1:cc".to_owned(),
                source: "f10.northbound_holding:bszj".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"N001":"20260331"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_allotment_date(&StockAllotmentDateRow {
                code: code.to_owned(),
                allotment_date: "2016-03-01".to_owned(),
                query_key: "q1:dd".to_owned(),
                source: "f10.allotment_details:zfpg_bgq".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"rq":"2016-03-01"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_allotment_detail(&StockAllotmentDetailRow {
                code: code.to_owned(),
                allotment_date: "2016-03-01".to_owned(),
                row_key: "id:7".to_owned(),
                institution_name: Some("获配机构".to_owned()),
                shareholder_id: Some("股东ID".to_owned()),
                detail_param: Some("详情参数".to_owned()),
                detail_flag: Some("7".to_owned()),
                allotted_shares: Some(1_000_000.0),
                subscribed_shares: Some(1_200_000.0),
                allotted_amount: Some(12_345_678.0),
                lockup_months: Some(6),
                institution_type: Some("机构类型".to_owned()),
                unlock_date: Some("2016-09-01".to_owned()),
                query_key: "q1:ee".to_owned(),
                source: "f10.allotment_details:zfpg".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"rq":"2016-03-01"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_index_change(&StockIndexChangeRow {
                code: code.to_owned(),
                row_key: "rs0:r0".to_owned(),
                announce_date: Some("2026-05-01".to_owned()),
                direction: Some("调入".to_owned()),
                index_name: Some("沪深300".to_owned()),
                announce_day_pct: Some(1.2),
                adjust_date: Some("2026-06-15".to_owned()),
                adjust_day_pct: Some(-0.5),
                query_key: "q1:ff".to_owned(),
                source: "f10.company_profile:9".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"N001":"20260501"}"#.to_owned(),
            })
            .unwrap();
        for (entry, section, source) in [
            ("CWServ.tdxf10_gg_zbyz", "gqzr", "f10.governance:gqzr"),
            ("CWServ.tdxf10_gg_gsgk", "0", "f10.company_profile:0"),
        ] {
            store
                .upsert_stock_f10_raw_row(&StockF10RawRow {
                    code: code.to_owned(),
                    entry: entry.to_owned(),
                    section: section.to_owned(),
                    query_key: format!("q1:{section}"),
                    result_set: 0,
                    row_ordinal: 0,
                    row_key: "r:abc".to_owned(),
                    columns_json: r#"["T001"]"#.to_owned(),
                    row_cells_json: None,
                    row_json: r#"{"T001":"原值"}"#.to_owned(),
                    source: source.to_owned(),
                    fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                    run_id: Some(1),
                })
                .unwrap();
        }
        // A second code keeps only a raw guarantee row, so status must say
        // `raw_only` instead of pretending the section is missing.
        store
            .upsert_stock_f10_raw_row(&StockF10RawRow {
                code: "sh688004".to_owned(),
                entry: "CWServ.tdxf10_gg_zbyz".to_owned(),
                section: "dbmx".to_owned(),
                query_key: "q1:dbmx".to_owned(),
                result_set: 0,
                row_ordinal: 0,
                row_key: "r:def".to_owned(),
                columns_json: r#"["N001"]"#.to_owned(),
                row_cells_json: None,
                row_json: r#"{"N001":"20251231"}"#.to_owned(),
                source: "f10.governance:dbmx".to_owned(),
                fetched_at: "2026-12-23T09:00:00.000Z".to_owned(),
                run_id: Some(1),
            })
            .unwrap();
        let state = crate::server::test_console_state(store);

        let (status, violations) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/violations?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{violations}");
        assert_eq!(violations["items"][0]["detail_id"], "1002115");
        assert_eq!(violations["items"][0]["filing_date"], "2025-07-03");

        let (status, guarantees) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/guarantees?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{guarantees}");
        assert_eq!(guarantees["items"][0]["amount"], 1234.5);
        assert_eq!(guarantees["items"][0]["guarantee_type"], "连带责任");

        let (status, holdings) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/northbound-holdings?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{holdings}");
        assert_eq!(holdings["items"][0]["metric_date"], "2026-03-31");
        assert_eq!(holdings["items"][0]["close_price"], 33.37);

        let (status, dates) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/allotment-dates?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{dates}");
        assert_eq!(dates["items"][0]["allotment_date"], "2016-03-01");

        let (status, details) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/allotment-details?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{details}");
        assert_eq!(details["items"][0]["lockup_months"], 6);
        assert_eq!(details["items"][0]["allotted_amount"], 12_345_678.0);

        let (status, changes) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/index-changes?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{changes}");
        assert_eq!(changes["items"][0]["direction"], "调入");

        let (status, raw) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/f10/raw?entry=CWServ.tdxf10_gg_zbyz&section=gqzr",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{raw}");
        assert_eq!(raw["items"].as_array().unwrap().len(), 1);
        assert_eq!(raw["items"][0]["section"], "gqzr");
        assert_eq!(raw["items"][0]["row"]["T001"], "原值");
        assert_eq!(raw["items"][0]["columns"][0], "T001");

        let (status, overview) =
            request_json(state.clone(), "GET", "/api/stocks/000034/overview").await;
        assert_eq!(status, StatusCode::OK, "{overview}");
        assert_eq!(overview["violations"]["count"], 1);
        assert_eq!(overview["f10_raw"]["count"], 2);
        assert_eq!(overview["f10_raw"]["sections"].as_array().unwrap().len(), 2);

        let (status, stat) =
            request_json(state.clone(), "GET", "/api/stocks/000034/data-status").await;
        assert_eq!(status, StatusCode::OK, "{stat}");
        assert_eq!(stat["violations_status"], "present");
        assert_eq!(stat["guarantees_status"], "present");
        assert_eq!(stat["northbound_holdings_status"], "present");
        assert_eq!(stat["allotment_dates_status"], "present");
        assert_eq!(stat["allotment_details_status"], "present");
        assert_eq!(stat["index_changes_status"], "present");
        assert_eq!(stat["stock_f10_raw_row_count"], 2);

        let (status, raw_only) = request_json(state, "GET", "/api/stocks/688004/data-status").await;
        assert_eq!(status, StatusCode::OK, "{raw_only}");
        assert_eq!(raw_only["guarantees_status"], "raw_only");
        assert_eq!(raw_only["violations_status"], "missing");
    }

    #[tokio::test]
    async fn shareholder_ranking_bond_holder_and_overall_rating_endpoints_are_read_only() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let code = "sz000034";
        store
            .upsert_stock_shareholder_ranking(&StockShareholderRankingRow {
                code: code.to_owned(),
                peer_code: "sz000001".to_owned(),
                peer_name: Some("平安银行".to_owned()),
                market: Some("0".to_owned()),
                shareholder_count: Some(5450),
                change_pct: Some(-9.1),
                row_order: 0,
                query_key: "q1:rk".to_owned(),
                source: "f10.shareholders:ranking".to_owned(),
                fetched_at: "2026-12-24T01:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"zqdm":"000001"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_top_circulating_snapshot(&StockTopCirculatingSnapshotRow {
                code: code.to_owned(),
                report_date: "2026-06-30".to_owned(),
                total_shares: Some(80_088_000.0),
                circulating_shares: Some(60_000_000.0),
                query_key: "q1:lt".to_owned(),
                source: "f10.shareholders:top_circulating".to_owned(),
                fetched_at: "2026-12-24T01:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"rq":"2026-06-30"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_bond_holder(&StockBondHolderRow {
                code: code.to_owned(),
                row_key: "rec_id:88".to_owned(),
                bond_code: Some("123001".to_owned()),
                bond_name: Some("转债".to_owned()),
                holding_count: Some(1000.0),
                holding_pct: Some(2.5),
                query_key: "q1:bd".to_owned(),
                source: "f10.shareholders:bonds".to_owned(),
                fetched_at: "2026-12-24T01:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"zqcode":"123001"}"#.to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_overall_rating(&StockOverallRatingRow {
                code: code.to_owned(),
                as_of_date: "2026-05-28".to_owned(),
                total_score: Some(3.26),
                industry_rank: Some(2),
                industry_total: Some(40),
                market_rank: Some(714),
                market_total: Some(5523),
                beat_market_pct: Some(87.09),
                capital_score: Some(1.0),
                fundamental_score: Some(2.9),
                news_score: Some(4.5),
                theme_score: Some(5.0),
                industry_name: Some("行业名".to_owned()),
                stock_name: Some("股票名".to_owned()),
                query_key: "q1:pf".to_owned(),
                source: "f10.stock_score:pf".to_owned(),
                fetched_at: "2026-12-24T01:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: r#"{"N001":3.26}"#.to_owned(),
            })
            .unwrap();
        for (entry, section, source) in [
            (
                "CWServ.tdxf10_gg_gdyj",
                "ranking",
                "f10.shareholders:ranking",
            ),
            ("CWServ.tdxf10_gg_ggzp", "pf", "f10.stock_score:pf"),
        ] {
            store
                .upsert_stock_f10_raw_row(&StockF10RawRow {
                    code: code.to_owned(),
                    entry: entry.to_owned(),
                    section: section.to_owned(),
                    query_key: format!("q1:{section}"),
                    result_set: 0,
                    row_ordinal: 0,
                    row_key: "r:new".to_owned(),
                    columns_json: r#"["T001"]"#.to_owned(),
                    row_cells_json: None,
                    row_json: r#"{"T001":"原值"}"#.to_owned(),
                    source: source.to_owned(),
                    fetched_at: "2026-12-24T01:00:00.000Z".to_owned(),
                    run_id: Some(1),
                })
                .unwrap();
        }
        store
            .upsert_stock_f10_raw_row(&StockF10RawRow {
                code: "sh688004".to_owned(),
                entry: "CWServ.tdxf10_gg_gdyj_jgcgmx".to_owned(),
                section: "institution_holdings".to_owned(),
                query_key: "q1:ih".to_owned(),
                result_set: 0,
                row_ordinal: 0,
                row_key: "r:ih".to_owned(),
                columns_json: r#"["N001"]"#.to_owned(),
                row_cells_json: None,
                row_json: r#"{"N001":"明细"}"#.to_owned(),
                source: "f10.shareholders:institution_holdings".to_owned(),
                fetched_at: "2026-12-24T01:00:00.000Z".to_owned(),
                run_id: Some(1),
            })
            .unwrap();
        let state = crate::server::test_console_state(store);

        let (status, rankings) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/shareholder-rankings?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{rankings}");
        assert_eq!(rankings["items"][0]["peer_code"], "sz000001");
        assert_eq!(rankings["items"][0]["shareholder_count"], 5450);

        let (status, top) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/top-circulating-snapshots?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{top}");
        assert_eq!(top["items"][0]["report_date"], "2026-06-30");
        assert_eq!(top["items"][0]["circulating_shares"], 60_000_000.0);

        let (status, bonds) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/bond-holders?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{bonds}");
        assert_eq!(bonds["items"][0]["bond_code"], "123001");
        assert_eq!(bonds["items"][0]["holding_pct"], 2.5);

        let (status, ratings) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/overall-ratings?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{ratings}");
        assert_eq!(ratings["items"][0]["as_of_date"], "2026-05-28");
        assert_eq!(ratings["items"][0]["total_score"], 3.26);
        assert_eq!(ratings["items"][0]["market_total"], 5523);
        assert_eq!(ratings["items"][0]["stock_name"], "股票名");

        let (status, raw) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/f10/raw?entry=CWServ.tdxf10_gg_gdyj&section=ranking",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{raw}");
        assert_eq!(raw["items"].as_array().unwrap().len(), 1);
        assert_eq!(raw["items"][0]["section"], "ranking");

        let (status, overview) =
            request_json(state.clone(), "GET", "/api/stocks/000034/overview").await;
        assert_eq!(status, StatusCode::OK, "{overview}");
        assert_eq!(overview["shareholder_rankings"]["count"], 1);
        assert_eq!(overview["top_circulating_snapshots"]["count"], 1);
        assert_eq!(overview["bond_holders"]["count"], 1);
        assert_eq!(overview["overall_ratings"]["count"], 1);
        assert_eq!(overview["f10_raw"]["count"], 2);

        let (status, stat) =
            request_json(state.clone(), "GET", "/api/stocks/000034/data-status").await;
        assert_eq!(status, StatusCode::OK, "{stat}");
        assert_eq!(stat["shareholder_rankings_status"], "present");
        assert_eq!(stat["top_circulating_snapshots_status"], "present");
        assert_eq!(stat["bond_holders_status"], "present");
        assert_eq!(stat["overall_ratings_status"], "present");
        assert_eq!(stat["institution_holdings_status"], "missing");
        assert_eq!(stat["stock_shareholder_ranking_rows"], 1);
        assert_eq!(stat["stock_overall_rating_rows"], 1);
        assert_eq!(stat["latest_top_circulating_report_date"], "2026-06-30");
        assert_eq!(stat["latest_overall_rating_date"], "2026-05-28");

        let (status, raw_only) = request_json(state, "GET", "/api/stocks/688004/data-status").await;
        assert_eq!(status, StatusCode::OK, "{raw_only}");
        assert_eq!(raw_only["institution_holdings_status"], "raw_only");
        assert_eq!(raw_only["shareholder_rankings_status"], "missing");
    }

    #[tokio::test]
    async fn company_news_cache_digest_and_detail_endpoints_are_read_only() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let code = normalize_code("000034").unwrap();
        store
            .upsert_stock_research_report(&StockResearchReportRow {
                code: code.clone(),
                row_key: "T011:1629068".to_owned(),
                detail_id: Some("1629068".to_owned()),
                title: Some("研报标题".to_owned()),
                rating: Some("买入".to_owned()),
                analyst: Some("研究员".to_owned()),
                report_date: Some("2026-05-05".to_owned()),
                server_flag: Some("0".to_owned()),
                attachment: Some("ybdz-1".to_owned()),
                query_key: "q1:r".to_owned(),
                source: "f10.company_news:gsyj".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_supervision_measure(&StockSupervisionMeasureRow {
                code: code.clone(),
                row_key: "rs0:r0".to_owned(),
                publish_date: Some("2026-05-01".to_owned()),
                target: Some("对象".to_owned()),
                measure: Some("措施".to_owned()),
                content: Some("内容".to_owned()),
                link: Some("https://example.test/letter".to_owned()),
                query_key: "q1:s".to_owned(),
                source: "f10.company_news:jgcs".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_finance_review(&StockFinanceReviewRow {
                code: code.clone(),
                row_key: "rec_id:9001".to_owned(),
                detail_id: Some("9001".to_owned()),
                title: Some("点评标题".to_owned()),
                institution: Some("机构".to_owned()),
                review_date: Some("2026-05-05".to_owned()),
                query_key: "q1:f".to_owned(),
                source: "f10.company_news:finance_review".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        for (kind, rec_id, title) in [
            ("gg", Some("1225329064"), "公告标题"),
            ("ly", None, "路演标题"),
        ] {
            store
                .upsert_stock_news_cache(&StockNewsCacheRow {
                    code: code.clone(),
                    kind: kind.to_owned(),
                    row_key: rec_id
                        .map(|value| format!("rec_id:{value}"))
                        .unwrap_or_else(|| "rs0:r0".to_owned()),
                    rec_id: rec_id.map(str::to_owned),
                    title: Some(title.to_owned()),
                    issue_date: (kind == "gg").then(|| "2026-05-26 00:00:00".to_owned()),
                    redistime: None,
                    tableid: None,
                    typecode: None,
                    typename: None,
                    url: (kind == "gg").then(|| "http://example.test/a.pdf".to_owned()),
                    source_name: Some("交易所".to_owned()),
                    relatecolumn: None,
                    roadshow_type: (kind == "ly").then(|| "业绩说明会".to_owned()),
                    start_date: (kind == "ly").then(|| "2026-05-26".to_owned()),
                    start_time: None,
                    end_time: None,
                    summary: None,
                    query_key: format!("q1:{kind}"),
                    source: format!("f10.cache_list:{kind}"),
                    fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                    run_id: None,
                    raw_json: "{}".to_owned(),
                })
                .unwrap();
        }
        for (entry, section, source) in [
            ("CWServ.tdxf10_gg_zxts", "tips", "f10.digest:tips"),
            ("CWServ.tdxf10_gg_zxts", "events", "f10.digest:events"),
        ] {
            store
                .upsert_stock_f10_raw_row(&StockF10RawRow {
                    code: code.clone(),
                    entry: entry.to_owned(),
                    section: section.to_owned(),
                    query_key: format!("q1:{section}"),
                    result_set: 0,
                    row_ordinal: 0,
                    row_key: "r:abc".to_owned(),
                    columns_json: r#"["gsdw"]"#.to_owned(),
                    row_cells_json: None,
                    row_json: r#"{"gsdw":"raw"}"#.to_owned(),
                    source: source.to_owned(),
                    fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                    run_id: None,
                })
                .unwrap();
        }
        // Another code only carries raw supervision rows: status is raw_only.
        store
            .upsert_stock_f10_raw_row(&StockF10RawRow {
                code: "sh688004".to_owned(),
                entry: "CWServ.tdxf10_gg_gszx".to_owned(),
                section: "jgcs".to_owned(),
                query_key: "q1:jgcs".to_owned(),
                result_set: 0,
                row_ordinal: 0,
                row_key: "r:abc".to_owned(),
                columns_json: r#"["N002"]"#.to_owned(),
                row_cells_json: None,
                row_json: r#"{"N002":"对象"}"#.to_owned(),
                source: "f10.company_news:jgcs".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        let state = crate::server::test_console_state(store);

        let (status, reports) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/research-reports?limit=1&offset=0",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{reports}");
        assert_eq!(reports["items"][0]["detail_id"], "1629068");
        assert_eq!(reports["items"][0]["attachment"], "ybdz-1");
        let (status, measures) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/supervision-measures",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{measures}");
        assert_eq!(measures["items"][0]["publish_date"], "2026-05-01");
        let (status, reviews) =
            request_json(state.clone(), "GET", "/api/stocks/000034/finance-reviews").await;
        assert_eq!(status, StatusCode::OK, "{reviews}");
        assert_eq!(reviews["items"][0]["detail_id"], "9001");

        let (status, notices) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/news-cache?kind=gg&from=2026-05-01&to=2026-05-31",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{notices}");
        assert_eq!(notices["items"].as_array().unwrap().len(), 1);
        assert_eq!(notices["items"][0]["rec_id"], "1225329064");
        assert_eq!(notices["items"][0]["url"], "http://example.test/a.pdf");
        let (status, all_cache) =
            request_json(state.clone(), "GET", "/api/stocks/000034/news-cache").await;
        assert_eq!(status, StatusCode::OK, "{all_cache}");
        assert_eq!(all_cache["items"].as_array().unwrap().len(), 2);
        let (status, _) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/news-cache?kind=zz",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, digest) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/digest?section=tips",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{digest}");
        assert_eq!(digest["items"].as_array().unwrap().len(), 1);
        assert_eq!(digest["items"][0]["section"], "tips");
        assert_eq!(digest["items"][0]["row"]["gsdw"], "raw");
        let (status, all_digest) =
            request_json(state.clone(), "GET", "/api/stocks/000034/digest").await;
        assert_eq!(status, StatusCode::OK, "{all_digest}");
        assert_eq!(all_digest["items"].as_array().unwrap().len(), 2);
        let (status, _) = request_json(
            state.clone(),
            "GET",
            "/api/stocks/000034/digest?section=bogus",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, overview) =
            request_json(state.clone(), "GET", "/api/stocks/000034/overview").await;
        assert_eq!(status, StatusCode::OK, "{overview}");
        assert_eq!(overview["research_reports"]["count"], 1);
        assert_eq!(overview["supervision_measures"]["count"], 1);
        assert_eq!(overview["finance_reviews"]["count"], 1);
        assert_eq!(overview["news_cache"]["count"], 2);
        let stat = &overview["data_status"];
        assert_eq!(stat["research_reports_status"], "present");
        assert_eq!(stat["supervision_measures_status"], "present");
        assert_eq!(stat["finance_reviews_status"], "present");
        assert_eq!(stat["news_cache_status"], "present");
        assert_eq!(stat["digest_status"], "raw_only");
        assert_eq!(stat["digest_sections"].as_array().unwrap().len(), 2);
        assert_eq!(stat["stock_research_report_rows"], 1);
        assert_eq!(stat["stock_supervision_measure_rows"], 1);
        assert_eq!(stat["stock_finance_review_rows"], 1);
        assert_eq!(stat["stock_news_cache_rows"], 2);
        assert_eq!(stat["latest_research_report_date"], "2026-05-05");

        let (status, raw_only) = request_json(state, "GET", "/api/stocks/688004/data-status").await;
        assert_eq!(status, StatusCode::OK, "{raw_only}");
        assert_eq!(raw_only["research_reports_status"], "missing");
        assert_eq!(raw_only["supervision_measures_status"], "raw_only");
        assert_eq!(raw_only["digest_status"], "missing");
        assert_eq!(raw_only["news_cache_status"], "missing");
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
