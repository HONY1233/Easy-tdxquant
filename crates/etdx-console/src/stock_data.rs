//! Normalized stock-data projections rebuilt from stored raw F10 documents and
//! corporate finance snapshots. Raw payloads remain the source of truth; this
//! module only writes provenance-carrying rows when a known field mapping is
//! available. Unknown fields stay NULL and are never guessed.

use std::collections::BTreeSet;

use etdx::f10::fields::{describe_projected_field, FieldContext, FieldMetadata};
use etdx::f10::EntryName;
use etdx_store::{
    Batch, FinancialSnapshotRow, StockAllotmentDateRow, StockAllotmentDetailRow,
    StockBondHolderRow, StockBusinessCompositionRow, StockBuybackRow, StockCapitalChangeRow,
    StockControllerRow, StockDetailBodyRow, StockDividendRow, StockF10RawRow,
    StockFinanceDiagnosisRow, StockFinanceReviewRow, StockFinancialMetricRow,
    StockFinancialPeriodRow, StockFinancialStatementRow, StockGuaranteeRow, StockIndexChangeRow,
    StockInstitutionRow, StockInstitutionTypeRow, StockNewsCacheRow, StockNorthboundHoldingRow,
    StockOverallRatingRow, StockProfileRow, StockProfitForecastActualRow, StockProfitForecastRow,
    StockResearchReportRow, StockRestrictedDetailRow, StockRestrictedListingRow,
    StockShareCapitalRow, StockShareholderChangePlanRow, StockShareholderChangeRow,
    StockShareholderCountRow, StockShareholderRankingRow, StockSupervisionMeasureRow,
    StockTopCirculatingSnapshotRow, StockTopShareholderRow, StockValuationSnapshotRow,
    StockViolationRow, Store, StoreError,
};
use serde_json::{Map, Value};

use crate::api_stocks::normalize_code;
use crate::clock::{format_iso_utc, now_epoch};

pub const STOCK_NORMALIZER_VERSION: &str = "stock-normalizer-v1";
pub const FINANCE_SOURCE: &str = "corporate.finance_batch";
pub const VALUATION_SOURCE: &str = "f10.valuation";
pub const STATEMENT_SOURCE: &str = "f10.finance_report";
pub const SHARE_CAPITAL_SOURCE: &str = "f10.capital_structure:structure";
pub const SHAREHOLDER_COUNT_SOURCE: &str = "f10.shareholders:count";
pub const CONTROLLER_SOURCE: &str = "f10.shareholders:controller";
pub const TOP_SHAREHOLDER_SOURCE: &str = "f10.shareholders:top";
pub const SHAREHOLDER_CHANGE_SOURCE: &str = "f10.shareholders:changes";
pub const SHAREHOLDER_CHANGE_PLAN_SOURCE: &str = "f10.shareholders:plan";
pub const INSTITUTION_SOURCE: &str = "f10.shareholders:institutions";
pub const INSTITUTION_TYPE_SOURCE: &str = "f10.shareholders:institution_types";
pub const SHAREHOLDER_RANKING_SOURCE: &str = "f10.shareholders:ranking";
pub const TOP_CIRCULATING_SOURCE: &str = "f10.shareholders:top_circulating";
pub const BOND_HOLDER_SOURCE: &str = "f10.shareholders:bonds";
pub const OVERALL_RATING_SOURCE: &str = "f10.stock_score:pf";
pub const DIVIDEND_SOURCE: &str = "f10.dividends:fh";
pub const BUSINESS_COMPOSITION_SOURCE: &str = "f10.business_composition:zygc";
pub const CAPITAL_CHANGE_SOURCE: &str = "f10.capital_structure:changes";
pub const BUYBACK_SOURCE: &str = "f10.capital_structure:buyback";
pub const RESTRICTED_LISTING_SOURCE: &str = "f10.capital_structure:restricted";
pub const RESTRICTED_DETAIL_SOURCE: &str = "f10.capital_structure:restricted_detail";
pub const PROFIT_FORECAST_SOURCE: &str = "f10.profit_forecast:ylyctj";
pub const PROFIT_FORECAST_ACTUAL_SOURCE: &str = "f10.profit_forecast:actuals";
pub const VIOLATION_SOURCE: &str = "f10.governance:wgcl";
pub const GUARANTEE_SOURCE: &str = "f10.governance:dbmx";
pub const NORTHBOUND_SOURCE: &str = "f10.northbound_holding:bszj";
pub const ALLOTMENT_DATE_SOURCE: &str = "f10.allotment_details:zfpg_bgq";
pub const ALLOTMENT_DETAIL_SOURCE: &str = "f10.allotment_details:zfpg";
pub const INDEX_CHANGE_SOURCE: &str = "f10.company_profile:9";
pub const FINANCIAL_REPORT_TYPES: [&str; 3] = ["zcfzb", "lyb", "xjllb"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StockProjectionOutcome {
    pub profiles: usize,
    pub periods: usize,
    pub metrics: usize,
    pub statements: usize,
    pub valuations: usize,
    pub capital_snapshots: usize,
    pub shareholder_counts: usize,
    pub dividends: usize,
    pub business_compositions: usize,
    pub capital_changes: usize,
    pub buybacks: usize,
    pub restricted_listings: usize,
    pub restricted_details: usize,
    pub controllers: usize,
    pub top_shareholders: usize,
    pub shareholder_changes: usize,
    pub shareholder_change_plans: usize,
    pub institution_summaries: usize,
    pub institution_types: usize,
    pub shareholder_rankings: usize,
    pub top_circulating_snapshots: usize,
    pub bond_holders: usize,
    pub overall_ratings: usize,
    pub profit_forecasts: usize,
    pub profit_forecast_actuals: usize,
    pub finance_diagnoses: usize,
    pub violations: usize,
    pub guarantees: usize,
    pub northbound_holdings: usize,
    pub allotment_dates: usize,
    pub allotment_details: usize,
    pub index_changes: usize,
    pub research_reports: usize,
    pub supervision_measures: usize,
    pub finance_reviews: usize,
    pub news_cache_items: usize,
    pub detail_bodies: usize,
    pub raw_rows: usize,
    pub raw_only_sections: usize,
}

impl StockProjectionOutcome {
    fn add(&mut self, other: Self) {
        self.profiles += other.profiles;
        self.periods += other.periods;
        self.metrics += other.metrics;
        self.statements += other.statements;
        self.valuations += other.valuations;
        self.capital_snapshots += other.capital_snapshots;
        self.shareholder_counts += other.shareholder_counts;
        self.dividends += other.dividends;
        self.business_compositions += other.business_compositions;
        self.capital_changes += other.capital_changes;
        self.buybacks += other.buybacks;
        self.restricted_listings += other.restricted_listings;
        self.restricted_details += other.restricted_details;
        self.controllers += other.controllers;
        self.top_shareholders += other.top_shareholders;
        self.shareholder_changes += other.shareholder_changes;
        self.shareholder_change_plans += other.shareholder_change_plans;
        self.institution_summaries += other.institution_summaries;
        self.institution_types += other.institution_types;
        self.shareholder_rankings += other.shareholder_rankings;
        self.top_circulating_snapshots += other.top_circulating_snapshots;
        self.bond_holders += other.bond_holders;
        self.overall_ratings += other.overall_ratings;
        self.profit_forecasts += other.profit_forecasts;
        self.profit_forecast_actuals += other.profit_forecast_actuals;
        self.finance_diagnoses += other.finance_diagnoses;
        self.violations += other.violations;
        self.guarantees += other.guarantees;
        self.northbound_holdings += other.northbound_holdings;
        self.allotment_dates += other.allotment_dates;
        self.allotment_details += other.allotment_details;
        self.index_changes += other.index_changes;
        self.research_reports += other.research_reports;
        self.supervision_measures += other.supervision_measures;
        self.finance_reviews += other.finance_reviews;
        self.news_cache_items += other.news_cache_items;
        self.detail_bodies += other.detail_bodies;
        self.raw_rows += other.raw_rows;
        self.raw_only_sections += other.raw_only_sections;
    }
}

fn normalized_code(raw: &str) -> String {
    normalize_code(raw).unwrap_or_else(|| raw.trim().to_ascii_lowercase())
}

fn code_variants(raw: &str) -> Vec<String> {
    let normalized = normalized_code(raw);
    let mut variants = vec![normalized.clone(), raw.trim().to_ascii_lowercase()];
    if normalized.len() == 8 && matches!(&normalized[..2], "sh" | "sz" | "bj") {
        variants.push(normalized[2..].to_owned());
    }
    variants.sort();
    variants.dedup();
    variants
}

fn text(value: Option<&Value>) -> Option<String> {
    let value = value?;
    match value {
        Value::String(value) => {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    let parsed = match value? {
        Value::Number(value) => value.as_f64(),
        Value::String(value) => value
            .trim()
            .trim_end_matches('%')
            .replace(',', "")
            .parse::<f64>()
            .ok(),
        _ => None,
    }?;
    parsed.is_finite().then_some(parsed)
}

pub(crate) fn normalized_date(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.len() >= 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value[..4].bytes().all(|byte| byte.is_ascii_digit())
        && value[5..7].bytes().all(|byte| byte.is_ascii_digit())
        && value[8..10].bytes().all(|byte| byte.is_ascii_digit())
    {
        return Some(value[..10].to_owned());
    }
    if value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(format!("{}-{}-{}", &value[..4], &value[4..6], &value[6..8]));
    }
    None
}

fn market_name(market_id: Option<i64>) -> Option<String> {
    match market_id {
        Some(0) => Some("sz".to_owned()),
        Some(1) => Some("sh".to_owned()),
        Some(2) => Some("bj".to_owned()),
        _ => None,
    }
}

fn rows(payload: &Value) -> impl Iterator<Item = &Map<String, Value>> {
    payload
        .get("result_sets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|table| table.get("rows").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_object)
}

fn result_set_rows(payload: &Value, index: usize) -> impl Iterator<Item = &Map<String, Value>> {
    payload
        .get("result_sets")
        .and_then(Value::as_array)
        .and_then(|tables| tables.get(index))
        .and_then(|table| table.get("rows"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
}

fn first_row(payload: &Value) -> Option<&Map<String, Value>> {
    rows(payload).next()
}

fn request_param(payload: &Value, index: usize) -> Option<&str> {
    payload
        .get("request_body")
        .and_then(|body| body.get("Params"))
        .and_then(Value::as_array)
        .and_then(|params| params.get(index))
        .and_then(Value::as_str)
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|value| value.fract() == 0.0)
                .map(|value| value as i64)
        }),
        Value::String(value) => value.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn statement_cell(value: &Value) -> Option<(Option<f64>, Option<String>)> {
    match value {
        Value::Null => None,
        Value::Number(number) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .map(|value| (Some(value), None)),
        Value::String(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return None;
            }
            match trimmed.replace(',', "").parse::<f64>() {
                Ok(number) if number.is_finite() => Some((Some(number), None)),
                _ => Some((None, Some(trimmed.to_owned()))),
            }
        }
        Value::Bool(value) => Some((None, Some(value.to_string()))),
        _ => None,
    }
}

fn date_text(value: Option<&Value>) -> Option<String> {
    text(value).and_then(|value| normalized_date(&value))
}

fn hash_hex(input: &str) -> String {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn row_json(row: &Map<String, Value>) -> String {
    Value::Object(row.clone()).to_string()
}

fn row_identity(row: &Map<String, Value>, result_set: usize, ordinal: usize) -> String {
    for field in ["rec_id", "id"] {
        if let Some(value) = text(row.get(field)) {
            return format!("{field}:{value}");
        }
    }
    format!("rs{result_set}:r{ordinal}")
}

/// Stable identity of one F10 request variant. The gateway's actual
/// `request_body` (not the task template) determines the key, so
/// `Params` arrays, `ReqId` objects and different dates never collide.
pub(crate) fn f10_query_key(entry: &str, payload: &Value) -> String {
    let request_body = payload.get("request_body").cloned().unwrap_or(Value::Null);
    let canonical = format!(
        "{entry}\n{}",
        serde_json::to_string(&request_body).unwrap_or_default()
    );
    format!("q1:{}", hash_hex(&canonical))
}

fn default_section(section: &str) -> String {
    if section.trim().is_empty() {
        "default".to_owned()
    } else {
        section.to_owned()
    }
}

/// Section derived from the actual request body where the endpoint documents
/// it. Falls back to the caller's section when the payload carries none.
fn f10_effective_section(entry: &str, section: &str, payload: &Value) -> String {
    let fallback = default_section(section);
    match entry {
        "CWServ.tdxf10_gg_gsgk" => {
            if fallback == "default" {
                request_param(payload, 0).map_or(fallback, default_section)
            } else {
                fallback
            }
        }
        "CWServ.tdxf10_gg_zbyz" => request_param(payload, 0).map_or(fallback, default_section),
        "CWServ.tdxf10_gg_zlcc" => request_param(payload, 1).map_or(fallback, default_section),
        "CWServ.tdxf10_gg_fhrz_zfhpmx" => {
            request_param(payload, 0).map_or(fallback, default_section)
        }
        "CWServ.tdxf10_gg_gdyj" => request_param(payload, 1)
            .map(shareholder_section_name)
            .unwrap_or(fallback),
        "CWServ.tdxf10_gg_gdyj_jgcgmx" => {
            if fallback == "default" {
                "institution_holdings".to_owned()
            } else {
                fallback
            }
        }
        "CWServ.tdxf10_gg_ggzp" => request_param(payload, 0).map_or(fallback, default_section),
        "CWServ.tdxf10_gg_ybpj" => request_param(payload, 1).map_or(fallback, default_section),
        "CWServ.tdxf10_gg_cwzd" => request_param(payload, 0).map_or(fallback, default_section),
        "CWServ.tdxf10_gg_gszx" => request_param(payload, 1).map_or(fallback, default_section),
        "CWServ.tdxf10_gg_cwfx_cbdp" => {
            if fallback == "default" {
                "finance_review".to_owned()
            } else {
                fallback
            }
        }
        "CWSearch.tzx_rcache" => cache_kind(payload).map_or(fallback, str::to_owned),
        "CWServ.tdxf10_gg_zxts" => request_param(payload, 1).map_or(fallback, digest_section_name),
        "CWServ.tdxf10_gg_zxtstzzhd" => {
            if fallback == "default" {
                "interaction".to_owned()
            } else {
                fallback
            }
        }
        "CWServ.tdxf10_gg_idreq" => request_param(payload, 0).map_or(fallback, default_section),
        _ => fallback,
    }
}

/// `CWSearch.tzx_rcache` encodes the feed kind in `request_body.key`
/// (`gg:0_000034`, `xw:1_600519`, `ly:0_000034`).
fn cache_kind(payload: &Value) -> Option<&str> {
    payload
        .get("request_body")
        .and_then(|body| body.get("key"))
        .and_then(Value::as_str)
        .and_then(|key| key.split(':').next())
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
}

/// Maps the `zxts` sub-command token to the documented digest section name.
fn digest_section_name(token: &str) -> String {
    match token {
        "zxts" => "tips",
        "gsgy" => "profile",
        "gsds" => "events",
        "gsxw" => "news",
        "gsgg" => "announcements",
        "gsyj" => "reports",
        "lyhd" => "roadshows",
        other => other,
    }
    .to_owned()
}

/// Maps the wire action token of `CWServ.tdxf10_gg_gdyj` to the documented
/// client section name. Unknown tokens are kept verbatim as raw sections.
fn shareholder_section_name(action: &str) -> String {
    match action {
        "gdrs" => "count",
        "thygdrs" => "ranking",
        "kggd" => "controller",
        "ltgd" => "top_circulating",
        "sdgdbgq" => "top",
        "sdzqcyr" => "bonds",
        "cgbd" => "changes",
        "jgcg" => "institutions",
        "jgcgz" => "institution_types",
        "gdzjcjh" => "plan",
        other => other,
    }
    .to_owned()
}

fn f10_method_base(entry: &str) -> &str {
    match entry {
        "CWServ.tdxf10_gg_zbyz" => "f10.governance",
        "CWServ.tdxf10_gg_zlcc" => "f10.northbound_holding",
        "CWServ.tdxf10_gg_fhrz_zfhpmx" => "f10.allotment_details",
        "CWServ.tdxf10_gg_gsgk" => "f10.company_profile",
        "CWServ.tdxf10_gg_gdyj" => "f10.shareholders",
        "CWServ.tdxf10_gg_gdyj_jgcgmx" => "f10.shareholders",
        "CWServ.tdxf10_gg_ggzp" => "f10.stock_score",
        "CWServ.tdxf10_gg_ybpj" => "f10.profit_forecast",
        "CWServ.tdxf10_gg_cwzd" => "f10.finance_diagnosis",
        "CWServ.tdxf10_gg_gszx" | "CWServ.tdxf10_gg_cwfx_cbdp" => "f10.company_news",
        "CWSearch.tzx_rcache" => "f10.cache_list",
        "CWServ.tdxf10_gg_zxts" | "CWServ.tdxf10_gg_zxtstzzhd" => "f10.digest",
        "CWServ.tdxf10_gg_idreq" => "f10.detail",
        other => other,
    }
}

fn f10_source(entry: &str, section: &str) -> String {
    format!("{}:{section}", f10_method_base(entry))
}

#[allow(clippy::too_many_arguments)]
fn write_f10_raw_rows(
    batch: &Batch<'_>,
    code: &str,
    entry: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
    outcome: &mut StockProjectionOutcome,
) -> Result<(), StoreError> {
    let Some(tables) = payload.get("result_sets").and_then(Value::as_array) else {
        return Ok(());
    };
    let source = f10_source(entry, section);
    batch.clear_stock_f10_raw_rows_for_query(code, entry, query_key)?;
    for (table_index, table) in tables.iter().enumerate() {
        let rows_array = table.get("rows").and_then(Value::as_array);
        let cells_array = table.get("row_cells").and_then(Value::as_array);
        let columns = table
            .get("columns")
            .cloned()
            .or_else(|| {
                rows_array
                    .and_then(|rows| rows.first())
                    .and_then(Value::as_object)
                    .map(|row| {
                        Value::Array(row.keys().cloned().map(Value::String).collect::<Vec<_>>())
                    })
            })
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let columns_json = columns.to_string();
        let Some(rows_array) = rows_array else {
            continue;
        };
        for (row_index, value) in rows_array.iter().enumerate() {
            let Some(row) = value.as_object() else {
                continue;
            };
            let row_as_json = row_json(row);
            let raw = StockF10RawRow {
                code: code.to_owned(),
                entry: entry.to_owned(),
                section: section.to_owned(),
                query_key: query_key.to_owned(),
                result_set: i64::try_from(table_index).unwrap_or(i64::MAX),
                row_ordinal: i64::try_from(row_index).unwrap_or(i64::MAX),
                row_key: format!("r:{}", hash_hex(&row_as_json)),
                columns_json: columns_json.clone(),
                row_cells_json: cells_array
                    .and_then(|cells| cells.get(row_index))
                    .map(Value::to_string),
                row_json: row_as_json,
                source: source.clone(),
                fetched_at: fetched_at.to_owned(),
                run_id,
            };
            batch.upsert_stock_f10_raw_row(&raw)?;
            outcome.raw_rows += 1;
        }
    }
    Ok(())
}

fn project_share_capital_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let action = request_param(payload, 1).unwrap_or(section);
    match action {
        "gbjg" | "structure" => {
            project_share_capital_structure_rows(batch, code, payload, fetched_at, run_id)
        }
        "gbbd" | "changes" => project_capital_change_rows(batch, code, payload, fetched_at, run_id),
        "gphg" | "buyback" => project_buyback_rows(batch, code, payload, fetched_at, run_id),
        "xslt" | "restricted" => {
            project_restricted_listing_rows(batch, code, payload, fetched_at, run_id)
        }
        _ => Ok(StockProjectionOutcome::default()),
    }
}

fn project_share_capital_structure_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(as_of_date) = date_text(row.get("T002")) else {
            continue;
        };
        let snapshot = StockShareCapitalRow {
            code: code.to_owned(),
            as_of_date,
            total_shares: number(row.get("T003")),
            circulating_shares: number(row.get("T004")),
            restricted_shares: number(row.get("T005")),
            a_shares: number(row.get("T010")),
            unrestricted_circulating: number(row.get("T011")),
            circulating_total: number(row.get("T019")),
            source: SHARE_CAPITAL_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if snapshot.total_shares.is_none()
            && snapshot.circulating_shares.is_none()
            && snapshot.restricted_shares.is_none()
            && snapshot.a_shares.is_none()
            && snapshot.unrestricted_circulating.is_none()
            && snapshot.circulating_total.is_none()
        {
            continue;
        }
        batch.upsert_stock_share_capital(&snapshot)?;
        outcome.capital_snapshots += 1;
    }
    Ok(outcome)
}

fn project_capital_change_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(change_date) = date_text(row.get("T002")) else {
            continue;
        };
        let entry = StockCapitalChangeRow {
            code: code.to_owned(),
            change_date,
            total_shares_after: number(row.get("T003")),
            total_shares_before: number(row.get("T004")),
            change_shares: number(row.get("T006")),
            change_pct: number(row.get("T007")),
            reason_code: text(row.get("T008")).unwrap_or_default(),
            source: CAPITAL_CHANGE_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.total_shares_after.is_none()
            && entry.total_shares_before.is_none()
            && entry.change_shares.is_none()
            && entry.change_pct.is_none()
        {
            continue;
        }
        batch.upsert_stock_capital_change(&entry)?;
        outcome.capital_changes += 1;
    }
    Ok(outcome)
}

fn project_buyback_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(latest_announcement_date) =
            date_text(row.get("N001")).or_else(|| date_text(row.get("N004")))
        else {
            continue;
        };
        let entry = StockBuybackRow {
            code: code.to_owned(),
            latest_announcement_date,
            first_announcement_date: date_text(row.get("N004")).unwrap_or_default(),
            progress: text(row.get("N002")),
            repurchased_shares: number(row.get("N005")),
            repurchased_share_pct: number(row.get("N006")),
            avg_price: number(row.get("N007")),
            planned_amount_cap: number(row.get("N008")),
            start_date: date_text(row.get("N009")),
            end_date: date_text(row.get("N010")),
            purpose: text(row.get("N021")),
            latest_close_price: number(row.get("closep")),
            source: BUYBACK_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.progress.is_none()
            && entry.repurchased_shares.is_none()
            && entry.repurchased_share_pct.is_none()
            && entry.avg_price.is_none()
            && entry.planned_amount_cap.is_none()
            && entry.start_date.is_none()
            && entry.end_date.is_none()
            && entry.purpose.is_none()
            && entry.latest_close_price.is_none()
        {
            continue;
        }
        batch.upsert_stock_buyback(&entry)?;
        outcome.buybacks += 1;
    }
    Ok(outcome)
}

fn project_restricted_listing_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(unlock_date) = date_text(row.get("T003")) else {
            continue;
        };
        let entry = StockRestrictedListingRow {
            code: code.to_owned(),
            unlock_date,
            announcement_date: date_text(row.get("T011")),
            start_date: date_text(row.get("T013")),
            unlock_shares: number(row.get("T010")),
            unlock_shares_wan: number(row.get("T014")),
            unlock_market_value_wan: number(row.get("T004")),
            query_date: date_text(row.get("cur")),
            status: text(row.get("T012")),
            share_source: text(row.get("T006")).unwrap_or_default(),
            price: number(row.get("price")),
            source: RESTRICTED_LISTING_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.unlock_shares.is_none()
            && entry.unlock_shares_wan.is_none()
            && entry.unlock_market_value_wan.is_none()
            && entry.price.is_none()
            && entry.status.is_none()
            && entry.share_source.is_empty()
        {
            continue;
        }
        batch.upsert_stock_restricted_listing(&entry)?;
        outcome.restricted_listings += 1;
    }
    Ok(outcome)
}

fn project_restricted_detail_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let fallback_date = request_param(payload, 1).and_then(normalized_date);
    for row in rows(payload) {
        let Some(shareholder_name) = text(row.get("T007")) else {
            continue;
        };
        let Some(unlock_date) = date_text(row.get("T003")).or_else(|| fallback_date.clone()) else {
            continue;
        };
        let entry = StockRestrictedDetailRow {
            code: code.to_owned(),
            unlock_date,
            shareholder_name,
            unlock_quantity: number(row.get("T004")),
            announcement_date: date_text(row.get("T011")),
            reason: text(row.get("xsyy")),
            query_date: date_text(row.get("cur")),
            source: RESTRICTED_DETAIL_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.unlock_quantity.is_none()
            && entry.announcement_date.is_none()
            && entry.reason.is_none()
            && entry.query_date.is_none()
        {
            continue;
        }
        batch.upsert_stock_restricted_detail(&entry)?;
        outcome.restricted_details += 1;
    }
    Ok(outcome)
}

fn project_shareholder_counts_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let action = request_param(payload, 1)
        .filter(|value| !value.is_empty())
        .unwrap_or(section);
    match action {
        "gdrs" | "count" => {
            project_shareholder_count_rows(batch, code, payload, fetched_at, run_id)
        }
        "kggd" | "controller" => project_controller_rows(batch, code, payload, fetched_at, run_id),
        "thygdrs" | "ranking" => {
            project_shareholder_ranking_rows(batch, code, query_key, payload, fetched_at, run_id)
        }
        "ltgd" | "top_circulating" => {
            project_top_circulating_rows(batch, code, query_key, payload, fetched_at, run_id)
        }
        "sdgdbgq" | "top" => project_top_shareholder_rows(batch, code, payload, fetched_at, run_id),
        "sdzqcyr" | "bonds" => {
            project_bond_holder_rows(batch, code, query_key, payload, fetched_at, run_id)
        }
        "cgbd" | "changes" => {
            project_shareholder_change_rows(batch, code, payload, fetched_at, run_id)
        }
        "gdzjcjh" | "plan" => {
            project_shareholder_change_plan_rows(batch, code, payload, fetched_at, run_id)
        }
        "jgcg" | "institutions" => {
            project_institution_rows(batch, code, payload, fetched_at, run_id)
        }
        "jgcgz" | "institution_types" => {
            project_institution_type_rows(batch, code, payload, fetched_at, run_id)
        }
        _ => {
            let mut outcome = StockProjectionOutcome::default();
            outcome.raw_only_sections += 1;
            Ok(outcome)
        }
    }
}

fn project_shareholder_ranking_rows(
    batch: &Batch<'_>,
    code: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    batch.clear_stock_shareholder_rankings(code, query_key, SHAREHOLDER_RANKING_SOURCE)?;
    for (ordinal, row) in result_set_rows(payload, 0).enumerate() {
        let Some(peer_code) = text(row.get("zqdm")) else {
            continue;
        };
        let entry = StockShareholderRankingRow {
            code: code.to_owned(),
            peer_code,
            peer_name: text(row.get("zqjc")),
            market: text(row.get("sc")),
            shareholder_count: row.get("T003").and_then(integer),
            change_pct: number(row.get("T005")),
            row_order: i64::try_from(ordinal).unwrap_or(i64::MAX),
            query_key: query_key.to_owned(),
            source: SHAREHOLDER_RANKING_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        batch.upsert_stock_shareholder_ranking(&entry)?;
        outcome.shareholder_rankings += 1;
    }
    Ok(outcome)
}

fn project_top_circulating_rows(
    batch: &Batch<'_>,
    code: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    batch.clear_stock_top_circulating_snapshots(code, query_key, TOP_CIRCULATING_SOURCE)?;
    for row in rows(payload) {
        let Some(report_date) = date_text(row.get("rq")) else {
            continue;
        };
        let total_shares = number(row.get("T004"));
        let circulating_shares = number(row.get("T019"));
        if total_shares.is_none() && circulating_shares.is_none() {
            continue;
        }
        let entry = StockTopCirculatingSnapshotRow {
            code: code.to_owned(),
            report_date,
            total_shares,
            circulating_shares,
            query_key: query_key.to_owned(),
            source: TOP_CIRCULATING_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        batch.upsert_stock_top_circulating_snapshot(&entry)?;
        outcome.top_circulating_snapshots += 1;
    }
    Ok(outcome)
}

fn project_bond_holder_rows(
    batch: &Batch<'_>,
    code: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    batch.clear_stock_bond_holders(code, query_key, BOND_HOLDER_SOURCE)?;
    for (ordinal, row) in rows(payload).enumerate() {
        let bond_code = text(row.get("zqcode"));
        let bond_name = text(row.get("zqname"));
        let holding_count = number(row.get("T004"));
        let holding_pct = number(row.get("T005"));
        if bond_code.is_none()
            && bond_name.is_none()
            && holding_count.is_none()
            && holding_pct.is_none()
        {
            continue;
        }
        let entry = StockBondHolderRow {
            code: code.to_owned(),
            row_key: row_identity(row, 0, ordinal),
            bond_code,
            bond_name,
            holding_count,
            holding_pct,
            query_key: query_key.to_owned(),
            source: BOND_HOLDER_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        batch.upsert_stock_bond_holder(&entry)?;
        outcome.bond_holders += 1;
    }
    Ok(outcome)
}

fn project_overall_rating_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let action = request_param(payload, 0)
        .filter(|value| !value.is_empty())
        .unwrap_or(section);
    if action != "pf" {
        outcome.raw_only_sections += 1;
        return Ok(outcome);
    }
    batch.clear_stock_overall_ratings(code, query_key, OVERALL_RATING_SOURCE)?;
    for row in rows(payload) {
        let Some(as_of_date) = date_text(row.get("N007")) else {
            continue;
        };
        let entry = StockOverallRatingRow {
            code: code.to_owned(),
            as_of_date,
            total_score: number(row.get("N001")),
            industry_rank: row.get("N002").and_then(integer),
            industry_total: row.get("N003").and_then(integer),
            market_rank: row.get("N004").and_then(integer),
            market_total: row.get("N005").and_then(integer),
            beat_market_pct: number(row.get("N006")),
            capital_score: number(row.get("N008")),
            fundamental_score: number(row.get("N009")),
            news_score: number(row.get("N010")),
            theme_score: number(row.get("N011")),
            industry_name: text(row.get("N012")),
            stock_name: text(row.get("N018")),
            query_key: query_key.to_owned(),
            source: OVERALL_RATING_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        if entry.total_score.is_none()
            && entry.industry_rank.is_none()
            && entry.industry_total.is_none()
            && entry.market_rank.is_none()
            && entry.market_total.is_none()
            && entry.beat_market_pct.is_none()
            && entry.capital_score.is_none()
            && entry.fundamental_score.is_none()
            && entry.news_score.is_none()
            && entry.theme_score.is_none()
            && entry.industry_name.is_none()
            && entry.stock_name.is_none()
        {
            continue;
        }
        batch.upsert_stock_overall_rating(&entry)?;
        outcome.overall_ratings += 1;
    }
    Ok(outcome)
}

fn project_shareholder_count_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(report_date) = date_text(row.get("T002")) else {
            continue;
        };
        let point = StockShareholderCountRow {
            code: code.to_owned(),
            report_date,
            shareholder_count: number(row.get("T003")),
            avg_shares: number(row.get("T004")),
            shareholders_change_pct: number(row.get("T005")),
            avg_shares_change_pct: number(row.get("T006")),
            avg_market_value_wan: number(row.get("T007")),
            shareholders_change: number(row.get("T012")),
            source: SHAREHOLDER_COUNT_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if point.shareholder_count.is_none()
            && point.avg_shares.is_none()
            && point.shareholders_change_pct.is_none()
            && point.avg_shares_change_pct.is_none()
            && point.avg_market_value_wan.is_none()
            && point.shareholders_change.is_none()
        {
            continue;
        }
        batch.upsert_stock_shareholder_count(&point)?;
        outcome.shareholder_counts += 1;
    }
    Ok(outcome)
}

fn project_controller_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(report_date) = date_text(row.get("T001")) else {
            continue;
        };
        let entry = StockControllerRow {
            code: code.to_owned(),
            report_date,
            controlling_shareholder: text(row.get("kggd")),
            actual_controller: text(row.get("sjkzr")),
            ultimate_controller: text(row.get("zzkzr")),
            controlling_share_pct: number(row.get("T004")),
            controlling_total_pct: number(row.get("T006")),
            controlling_shares: number(row.get("t005")),
            control_chain: text(row.get("T008")),
            control_chain_detail: text(row.get("T009")),
            controller_summary: text(row.get("N005")),
            company_full_name: text(row.get("N006")),
            source: CONTROLLER_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.controlling_shareholder.is_none()
            && entry.actual_controller.is_none()
            && entry.ultimate_controller.is_none()
            && entry.controlling_share_pct.is_none()
            && entry.controlling_total_pct.is_none()
            && entry.controlling_shares.is_none()
            && entry.control_chain.is_none()
            && entry.control_chain_detail.is_none()
            && entry.controller_summary.is_none()
            && entry.company_full_name.is_none()
        {
            continue;
        }
        batch.upsert_stock_controller(&entry)?;
        outcome.controllers += 1;
    }
    Ok(outcome)
}

fn project_top_shareholder_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(report_date) = date_text(row.get("rq")) else {
            continue;
        };
        let Some(shareholder_name) = text(row.get("gd")) else {
            continue;
        };
        let entry = StockTopShareholderRow {
            code: code.to_owned(),
            report_date,
            shareholder_name,
            rank: text(row.get("stp")).unwrap_or_default(),
            shares: number(row.get("cgs")),
            holding_pct: number(row.get("bl")),
            share_nature: text(row.get("xz")),
            shareholder_type: text(row.get("lb")),
            source: TOP_SHAREHOLDER_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.shares.is_none()
            && entry.holding_pct.is_none()
            && entry.share_nature.is_none()
            && entry.shareholder_type.is_none()
            && entry.rank.is_empty()
        {
            continue;
        }
        batch.upsert_stock_top_shareholder(&entry)?;
        outcome.top_shareholders += 1;
    }
    Ok(outcome)
}

fn project_shareholder_change_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(start_date) = date_text(row.get("qs")) else {
            continue;
        };
        let Some(shareholder_name) = text(row.get("T005")) else {
            continue;
        };
        let entry = StockShareholderChangeRow {
            code: code.to_owned(),
            start_date,
            end_date: date_text(row.get("jz")).unwrap_or_default(),
            shareholder_name,
            avg_price: number(row.get("T006")),
            change_shares: number(row.get("T007")),
            shares_after: number(row.get("T008")),
            change_method: text(row.get("T009")).unwrap_or_default(),
            identity: text(row.get("T011")),
            source: SHAREHOLDER_CHANGE_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.avg_price.is_none()
            && entry.change_shares.is_none()
            && entry.shares_after.is_none()
            && entry.change_method.is_empty()
            && entry.identity.is_none()
            && entry.end_date.is_empty()
        {
            continue;
        }
        batch.upsert_stock_shareholder_change(&entry)?;
        outcome.shareholder_changes += 1;
    }
    Ok(outcome)
}

fn project_shareholder_change_plan_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(latest_announcement_date) = date_text(row.get("N001")) else {
            continue;
        };
        let Some(shareholder_name) = text(row.get("N003")) else {
            continue;
        };
        let entry = StockShareholderChangePlanRow {
            code: code.to_owned(),
            latest_announcement_date,
            shareholder_name,
            detail_record_id: text(row.get("N012")).unwrap_or_default(),
            direction: text(row.get("N002")),
            shareholder_identity: text(row.get("N004")),
            planned_max_shares: number(row.get("N005")),
            planned_max_pct: number(row.get("N006")),
            planned_max_amount: number(row.get("N008")),
            start_date: date_text(row.get("N009")),
            end_date: date_text(row.get("N010")),
            progress: text(row.get("N011")),
            source: SHAREHOLDER_CHANGE_PLAN_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.direction.is_none()
            && entry.shareholder_identity.is_none()
            && entry.planned_max_shares.is_none()
            && entry.planned_max_pct.is_none()
            && entry.planned_max_amount.is_none()
            && entry.start_date.is_none()
            && entry.end_date.is_none()
            && entry.progress.is_none()
        {
            continue;
        }
        batch.upsert_stock_shareholder_change_plan(&entry)?;
        outcome.shareholder_change_plans += 1;
    }
    Ok(outcome)
}

fn project_institution_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    for row in rows(payload) {
        let Some(report_date) = date_text(row.get("T002")) else {
            continue;
        };
        let entry = StockInstitutionRow {
            code: code.to_owned(),
            report_date,
            institution_count: number(row.get("T003")),
            total_shares: number(row.get("T005")),
            change_shares: number(row.get("T006")),
            market_value: number(row.get("T007")),
            holding_pct: number(row.get("T008")),
            market_value_pct: number(row.get("T010")),
            avg_shares: number(row.get("T014")),
            source: INSTITUTION_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.institution_count.is_none()
            && entry.total_shares.is_none()
            && entry.change_shares.is_none()
            && entry.market_value.is_none()
            && entry.holding_pct.is_none()
            && entry.market_value_pct.is_none()
            && entry.avg_shares.is_none()
        {
            continue;
        }
        batch.upsert_stock_institution(&entry)?;
        outcome.institution_summaries += 1;
    }
    Ok(outcome)
}

fn project_institution_type_rows(
    batch: &Batch<'_>,
    code: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let Some(report_date) = request_param(payload, 3).and_then(normalized_date) else {
        return Ok(outcome);
    };
    for row in rows(payload) {
        let Some(institution_type) = text(row.get("T003")) else {
            continue;
        };
        let entry = StockInstitutionTypeRow {
            code: code.to_owned(),
            report_date: report_date.clone(),
            institution_type,
            shares: number(row.get("T005")),
            holding_pct: number(row.get("T008")),
            change_value: number(row.get("T012")),
            change_text: text(row.get("sT012")),
            source: INSTITUTION_TYPE_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.shares.is_none()
            && entry.holding_pct.is_none()
            && entry.change_value.is_none()
            && entry.change_text.is_none()
        {
            continue;
        }
        batch.upsert_stock_institution_type(&entry)?;
        outcome.institution_types += 1;
    }
    Ok(outcome)
}

fn project_dividends_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let action = request_param(payload, 1).unwrap_or(section);
    if action != "fh" {
        return Ok(outcome);
    }
    for row in rows(payload) {
        let Some(report_date) = date_text(row.get("rq")) else {
            continue;
        };
        let plan_text = text(row.get("T004"));
        let board_date = date_text(row.get("T003")).unwrap_or_default();
        let record_date = date_text(row.get("T021"));
        let ex_dividend_date = date_text(row.get("T023"));
        let progress = text(row.get("T036"));
        let progress_code = text(row.get("aT036"));
        let payout_ratio = number(row.get("glzfl"));
        let distribution_target = text(row.get("jdcode"));
        let eps = number(row.get("T006"));
        let roe_weighted = number(row.get("T026"));
        if plan_text.is_none()
            && eps.is_none()
            && roe_weighted.is_none()
            && record_date.is_none()
            && ex_dividend_date.is_none()
            && progress.is_none()
            && progress_code.is_none()
            && payout_ratio.is_none()
            && distribution_target.is_none()
        {
            continue;
        }
        let dividend = StockDividendRow {
            code: code.to_owned(),
            report_date,
            board_date,
            plan_text,
            eps,
            roe_weighted,
            record_date,
            ex_dividend_date,
            progress,
            progress_code,
            payout_ratio,
            distribution_target,
            source: DIVIDEND_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        batch.upsert_stock_dividend(&dividend)?;
        outcome.dividends += 1;
    }
    Ok(outcome)
}

fn project_business_composition_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let action = request_param(payload, 1).unwrap_or(section);
    if !matches!(action, "zygc" | "composition") {
        return Ok(outcome);
    }
    let mut report_date = rows(payload).find_map(|row| date_text(row.get("rq")));
    if report_date.is_none() {
        report_date = request_param(payload, 2).and_then(normalized_date);
    }
    let Some(report_date) = report_date else {
        return Ok(outcome);
    };
    for row in rows(payload) {
        let Some(item_name) = text(row.get("N002")) else {
            continue;
        };
        let entry = StockBusinessCompositionRow {
            code: code.to_owned(),
            report_date: report_date.clone(),
            category: text(row.get("N000")).unwrap_or_default(),
            sequence: text(row.get("N001")).unwrap_or_default(),
            item_name,
            revenue: number(row.get("N003")),
            revenue_share_pct: number(row.get("N004")),
            cost: number(row.get("N005")),
            cost_share_pct: number(row.get("N006")),
            gross_profit: number(row.get("N007")),
            profit_share_pct: number(row.get("N008")),
            gross_margin_pct: number(row.get("N009")),
            source: BUSINESS_COMPOSITION_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if entry.revenue.is_none()
            && entry.revenue_share_pct.is_none()
            && entry.cost.is_none()
            && entry.cost_share_pct.is_none()
            && entry.gross_profit.is_none()
            && entry.profit_share_pct.is_none()
            && entry.gross_margin_pct.is_none()
        {
            continue;
        }
        batch.upsert_stock_business_composition(&entry)?;
        outcome.business_compositions += 1;
    }
    Ok(outcome)
}

fn project_statement_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let mut template = None;
    let mut row_report_type: Option<String> = None;
    for row in rows(payload) {
        if template.is_none() {
            template = row.get("nhytype").and_then(integer);
        }
        if row_report_type.is_none() {
            row_report_type = row.get("rtype").and_then(|value| text(Some(value)));
        }
    }
    let Some(template) = template.filter(|value| (0..=3).contains(value)) else {
        return Ok(outcome);
    };
    let requested_type = request_param(payload, 1)
        .map(str::to_owned)
        .or_else(|| (section != "default" && !section.is_empty()).then(|| section.to_owned()))
        .unwrap_or_default();
    if !FINANCIAL_REPORT_TYPES.contains(&requested_type.as_str()) {
        return Ok(outcome);
    }
    if let Some(report_type) = &row_report_type {
        if !FINANCIAL_REPORT_TYPES.contains(&report_type.as_str()) || report_type != &requested_type
        {
            return Ok(outcome);
        }
    }
    let Ok(entry) = EntryName::new("CWServ.tdxf10_gg_cwfx") else {
        return Ok(outcome);
    };
    let Ok(metadata) = FieldMetadata::new()
        .with_industry_template(Some(template))
        .with_report_type(Some(requested_type.clone()))
    else {
        return Ok(outcome);
    };
    let Ok(context) = FieldContext::new(entry, Some(requested_type.clone()), metadata) else {
        return Ok(outcome);
    };
    for row in rows(payload) {
        let Some(report_date) = row
            .get("rq")
            .and_then(|value| text(Some(value)))
            .and_then(|value| normalized_date(&value))
        else {
            continue;
        };
        for (field_key, value) in row {
            if matches!(field_key.as_str(), "rq" | "rtype" | "nhytype" | "zqname") {
                continue;
            }
            let Some((value_num, value_text)) = statement_cell(value) else {
                continue;
            };
            let description = describe_projected_field(&context, field_key);
            let statement = StockFinancialStatementRow {
                code: code.to_owned(),
                report_date: report_date.clone(),
                report_type: requested_type.clone(),
                industry_template: template,
                field_key: field_key.clone(),
                field_label: description.label().map(str::to_owned),
                field_note: description.note().map(str::to_owned),
                value_num,
                value_text,
                unit: None,
                source: STATEMENT_SOURCE.to_owned(),
                normalizer_version: STOCK_NORMALIZER_VERSION.to_owned(),
                fetched_at: fetched_at.to_owned(),
                run_id,
            };
            batch.upsert_stock_financial_statement(&statement)?;
            outcome.statements += 1;
        }
    }
    Ok(outcome)
}

fn blank_profile(
    code: String,
    source: &str,
    fetched_at: &str,
    run_id: Option<i64>,
) -> StockProfileRow {
    StockProfileRow {
        code,
        name: None,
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
        source: source.to_owned(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    }
}

/// Project one stored F10 payload inside the caller's batch transaction.
pub fn project_f10_payload_in_batch(
    batch: &Batch<'_>,
    raw_code: &str,
    entry: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let code = normalized_code(raw_code);
    let effective_section = f10_effective_section(entry, section, payload);
    let query_key = f10_query_key(entry, payload);
    let mut outcome = StockProjectionOutcome::default();
    write_f10_raw_rows(
        batch,
        &code,
        entry,
        &effective_section,
        &query_key,
        payload,
        fetched_at,
        run_id,
        &mut outcome,
    )?;
    match entry {
        "HQServ.hq_nlp_gpsj" => {
            for row in rows(payload) {
                let Some(as_of_date) =
                    text(row.get("DATE")).and_then(|value| normalized_date(&value))
                else {
                    continue;
                };
                let snapshot = StockValuationSnapshotRow {
                    code: code.clone(),
                    as_of_date,
                    pe_ttm: number(row.get("PETTM")),
                    pe_percentile: number(row.get("PEBFW")),
                    pb_mrq: number(row.get("PBMRQ")),
                    pb_percentile: number(row.get("PBBFW")),
                    pcf_ttm: number(row.get("PCFOCFTTM")),
                    ps_ttm: number(row.get("PSTTM")),
                    peg: number(row.get("PEG")),
                    float_market_cap: number(row.get("AVGMVM")),
                    total_market_cap: number(row.get("ALIQMV")),
                    source: VALUATION_SOURCE.to_owned(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                };
                if snapshot.pe_ttm.is_none()
                    && snapshot.pe_percentile.is_none()
                    && snapshot.pb_mrq.is_none()
                    && snapshot.pb_percentile.is_none()
                    && snapshot.pcf_ttm.is_none()
                    && snapshot.ps_ttm.is_none()
                    && snapshot.peg.is_none()
                    && snapshot.float_market_cap.is_none()
                    && snapshot.total_market_cap.is_none()
                {
                    continue;
                }
                batch.upsert_stock_valuation_snapshot(&snapshot)?;
                outcome.valuations += 1;
            }
        }
        "CWServ.tdxf10_gg_comreq" => match request_param(payload, 0) {
            Some("gpquery") => {
                if let Some(row) = first_row(payload) {
                    let mut profile = blank_profile(code, "f10.stock_info", fetched_at, run_id);
                    profile.name = text(row.get("T003"));
                    profile.market = market_name(row.get("sc").and_then(Value::as_i64));
                    if profile.name.is_some() || profile.market.is_some() {
                        batch.upsert_stock_profile(&profile)?;
                        outcome.profiles += 1;
                    }
                }
            }
            Some("rdtcgn") => {
                let topics: Vec<Value> = rows(payload)
                    .filter_map(|row| {
                        let id = text(row.get("t001"))?;
                        let name = text(row.get("t002"))?;
                        Some(serde_json::json!({"topic_id": id, "topic_name": name}))
                    })
                    .collect();
                if !topics.is_empty() {
                    let mut profile = blank_profile(code, "f10.topic_ids", fetched_at, run_id);
                    profile.themes_json = serde_json::to_string(&topics).ok();
                    batch.upsert_stock_profile(&profile)?;
                    outcome.profiles += 1;
                }
            }
            _ => {}
        },
        "CWServ.tdxf10_gg_jyfx" => {
            outcome.add(project_business_composition_payload(
                batch, &code, section, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_gbjg" => {
            outcome.add(project_share_capital_payload(
                batch, &code, section, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_gbjg_xsjjmx" => {
            outcome.add(project_restricted_detail_rows(
                batch, &code, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_gdyj" => {
            outcome.add(project_shareholder_counts_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_gdyj_jgcgmx" => {
            // Institution holding details use N00x native columns with no
            // shared mapping to any typed table; raw rows are already saved.
            outcome.raw_only_sections += 1;
        }
        "CWServ.tdxf10_gg_ggzp" => {
            outcome.add(project_overall_rating_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_fhrz" => {
            outcome.add(project_dividends_payload(
                batch, &code, section, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_cwfx" => {
            outcome.add(project_statement_payload(
                batch, &code, section, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_ybpj" => {
            outcome.add(project_profit_forecast_payload(
                batch, &code, section, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_cwzd" => {
            outcome.add(project_finance_diagnosis_payload(
                batch, &code, section, payload, fetched_at, run_id,
            )?);
        }
        "CWServ.tdxf10_gg_zbyz" => {
            outcome.add(project_governance_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_zlcc" => {
            outcome.add(project_northbound_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_fhrz_zfhpmx" => {
            outcome.add(project_allotment_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_gsgk" => {
            if effective_section == "8" {
                if let Some(row) = first_row(payload) {
                    let mut profile =
                        blank_profile(code, "f10.company_profile:8", fetched_at, run_id);
                    profile.ipo_date =
                        text(row.get("T031")).and_then(|value| normalized_date(&value));
                    profile.stock_type = text(row.get("T035"));
                    if profile.ipo_date.is_some() || profile.stock_type.is_some() {
                        batch.upsert_stock_profile(&profile)?;
                        outcome.profiles += 1;
                    }
                }
            } else if effective_section == "9" {
                outcome.add(project_index_changes_payload(
                    batch, &code, &query_key, payload, fetched_at, run_id,
                )?);
            } else {
                outcome.raw_only_sections += 1;
            }
        }
        "CWServ.tdxf10_gg_gszx" => {
            outcome.add(project_company_news_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_cwfx_cbdp" => {
            outcome.add(project_finance_review_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWSearch.tzx_rcache" => {
            outcome.add(project_news_cache_payload(
                batch,
                &code,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        "CWServ.tdxf10_gg_zxts" | "CWServ.tdxf10_gg_zxtstzzhd" => {
            // The method docs name the digest sections but not their row
            // column meanings, so every row stays in `stock_f10_raw_rows`.
            outcome.raw_only_sections += 1;
        }
        "CWServ.tdxf10_gg_idreq" => {
            outcome.add(project_detail_payload(
                batch,
                &effective_section,
                &query_key,
                payload,
                fetched_at,
                run_id,
            )?);
        }
        _ => {
            outcome.raw_only_sections += 1;
        }
    }
    Ok(outcome)
}

fn row_key_prefer(
    row: &Map<String, Value>,
    fields: &[&str],
    result_set: usize,
    ordinal: usize,
) -> String {
    for field in fields {
        if let Some(value) = text(row.get(*field)) {
            return format!("{field}:{value}");
        }
    }
    format!("rs{result_set}:r{ordinal}")
}

/// Projects `CWServ.tdxf10_gg_gszx` (`gsyj` research reports, `jgcs`
/// supervision measures). Undocumented sections stay in raw rows.
fn project_company_news_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    match section {
        "gsyj" => {
            let source = f10_source("CWServ.tdxf10_gg_gszx", "gsyj");
            batch.clear_stock_research_reports(code, query_key, &source)?;
            for (ordinal, row) in result_set_rows(payload, 0).enumerate() {
                let report = StockResearchReportRow {
                    code: code.to_owned(),
                    row_key: row_key_prefer(row, &["T011", "rec_id", "id"], 0, ordinal),
                    detail_id: text(row.get("T011")),
                    title: text(row.get("T039")),
                    rating: text(row.get("T004")),
                    analyst: text(row.get("T009")),
                    report_date: date_text(row.get("T012")),
                    server_flag: text(row.get("nflag")),
                    attachment: text(row.get("ybdz")),
                    query_key: query_key.to_owned(),
                    source: source.clone(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                    raw_json: row_json(row),
                };
                if report.detail_id.is_none()
                    && report.title.is_none()
                    && report.rating.is_none()
                    && report.analyst.is_none()
                    && report.report_date.is_none()
                    && report.server_flag.is_none()
                    && report.attachment.is_none()
                {
                    continue;
                }
                batch.upsert_stock_research_report(&report)?;
                outcome.research_reports += 1;
            }
        }
        "jgcs" => {
            let source = f10_source("CWServ.tdxf10_gg_gszx", "jgcs");
            batch.clear_stock_supervision_measures(code, query_key, &source)?;
            for (ordinal, row) in result_set_rows(payload, 0).enumerate() {
                let measure = StockSupervisionMeasureRow {
                    code: code.to_owned(),
                    row_key: row_key_prefer(row, &["rec_id", "id"], 0, ordinal),
                    publish_date: date_text(row.get("N001")),
                    target: text(row.get("N002")),
                    measure: text(row.get("N003")),
                    content: text(row.get("N004")),
                    link: text(row.get("N005")),
                    query_key: query_key.to_owned(),
                    source: source.clone(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                    raw_json: row_json(row),
                };
                if measure.publish_date.is_none()
                    && measure.target.is_none()
                    && measure.measure.is_none()
                    && measure.content.is_none()
                    && measure.link.is_none()
                {
                    continue;
                }
                batch.upsert_stock_supervision_measure(&measure)?;
                outcome.supervision_measures += 1;
            }
        }
        _ => outcome.raw_only_sections += 1,
    }
    Ok(outcome)
}

/// Projects `CWServ.tdxf10_gg_cwfx_cbdp` (documented `finance_review` fields
/// `bt`, `jg`, `rq`, `rec_id`).
fn project_finance_review_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    if section != "finance_review" {
        outcome.raw_only_sections += 1;
        return Ok(outcome);
    }
    let source = f10_source("CWServ.tdxf10_gg_cwfx_cbdp", "finance_review");
    batch.clear_stock_finance_reviews(code, query_key, &source)?;
    for (ordinal, row) in result_set_rows(payload, 0).enumerate() {
        let review = StockFinanceReviewRow {
            code: code.to_owned(),
            row_key: row_key_prefer(row, &["rec_id", "id"], 0, ordinal),
            detail_id: text(row.get("rec_id")),
            title: text(row.get("bt")),
            institution: text(row.get("jg")),
            review_date: date_text(row.get("rq")),
            query_key: query_key.to_owned(),
            source: source.clone(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        if review.detail_id.is_none()
            && review.title.is_none()
            && review.institution.is_none()
            && review.review_date.is_none()
        {
            continue;
        }
        batch.upsert_stock_finance_review(&review)?;
        outcome.finance_reviews += 1;
    }
    Ok(outcome)
}

/// Projects `CWSearch.tzx_rcache` rows for `kind` `gg`, `xw` or `ly`. Only
/// fields documented for that kind are mapped; everything else stays in
/// `raw_json`.
fn project_news_cache_payload(
    batch: &Batch<'_>,
    code: &str,
    kind: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    if !matches!(kind, "gg" | "xw" | "ly") {
        outcome.raw_only_sections += 1;
        return Ok(outcome);
    }
    let source = f10_source("CWSearch.tzx_rcache", kind);
    batch.clear_stock_news_cache(code, query_key, &source)?;
    for (ordinal, row) in result_set_rows(payload, 0).enumerate() {
        let mut item = StockNewsCacheRow {
            code: code.to_owned(),
            kind: kind.to_owned(),
            row_key: row_identity(row, 0, ordinal),
            rec_id: None,
            title: text(row.get("title")),
            issue_date: text(row.get("issue_date")),
            redistime: None,
            tableid: None,
            typecode: None,
            typename: None,
            url: None,
            source_name: None,
            relatecolumn: None,
            roadshow_type: None,
            start_date: None,
            start_time: None,
            end_time: None,
            summary: None,
            query_key: query_key.to_owned(),
            source: source.clone(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        match kind {
            "gg" => {
                item.rec_id = text(row.get("rec_id"));
                item.redistime = text(row.get("redistime"));
                item.tableid = text(row.get("tableid"));
                item.typecode = text(row.get("typecode"));
                item.typename = text(row.get("typename"));
                item.url = text(row.get("url"));
                item.source_name = text(row.get("source"));
            }
            "xw" => {
                item.rec_id = text(row.get("rec_id"));
                item.redistime = text(row.get("redistime"));
                item.tableid = text(row.get("tableid"));
                item.source_name = text(row.get("source"));
                item.relatecolumn = text(row.get("relatecolumn"));
            }
            "ly" => {
                item.title = text(row.get("title"));
                item.roadshow_type = text(row.get("roadshow_type"));
                item.start_date = text(row.get("start_date"));
                item.start_time = text(row.get("start_time"));
                item.end_time = text(row.get("end_time"));
                item.summary = text(row.get("summary"));
                item.url = text(row.get("url"));
            }
            _ => unreachable!(),
        }
        let has_any = item.rec_id.is_some()
            || item.title.is_some()
            || item.issue_date.is_some()
            || item.redistime.is_some()
            || item.tableid.is_some()
            || item.typecode.is_some()
            || item.typename.is_some()
            || item.url.is_some()
            || item.source_name.is_some()
            || item.relatecolumn.is_some()
            || item.roadshow_type.is_some()
            || item.start_date.is_some()
            || item.start_time.is_some()
            || item.end_time.is_some()
            || item.summary.is_some();
        if !has_any {
            continue;
        }
        batch.upsert_stock_news_cache(&item)?;
        outcome.news_cache_items += 1;
    }
    Ok(outcome)
}

/// Projects `CWServ.tdxf10_gg_idreq` (`Title` / `Txt`) into a local body keyed
/// by `detail_type` and `record_id`. Rows without either documented field
/// remain raw only.
fn project_detail_payload(
    batch: &Batch<'_>,
    detail_type: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let detail_type = request_param(payload, 0)
        .map(default_section)
        .unwrap_or_else(|| default_section(detail_type));
    let request_record_id = request_param(payload, 1).unwrap_or_default().to_owned();
    let Some(row) = first_row(payload) else {
        return Ok(outcome);
    };
    let title = text(row.get("Title"));
    let content = text(row.get("Txt"));
    if title.is_none() && content.is_none() {
        return Ok(outcome);
    }
    let record_id = if request_record_id.trim().is_empty() {
        row_identity(row, 0, 0)
    } else {
        request_record_id
    };
    let source = f10_source("CWServ.tdxf10_gg_idreq", &detail_type);
    batch.clear_stock_detail_bodies(&detail_type, &record_id, query_key, &source)?;
    let body = StockDetailBodyRow {
        detail_type,
        record_id,
        content_hash: content.as_deref().map(hash_hex),
        title,
        content,
        query_key: query_key.to_owned(),
        source,
        fetched_at: fetched_at.to_owned(),
        run_id,
        raw_json: row_json(row),
    };
    batch.upsert_stock_detail_body(&body)?;
    outcome.detail_bodies += 1;
    Ok(outcome)
}

fn project_governance_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    match section {
        "wgcl" => {
            batch.clear_stock_violations(code, query_key, VIOLATION_SOURCE)?;
            for (ordinal, row) in rows(payload).enumerate() {
                let violation = StockViolationRow {
                    code: code.to_owned(),
                    row_key: row_identity(row, 0, ordinal),
                    detail_id: text(row.get("rec_id")),
                    filing_date: date_text(row.get("T003")),
                    progress: text(row.get("T004")),
                    penalty_decision: text(row.get("T007")),
                    penalty_published_date: date_text(row.get("T008")),
                    case_type: text(row.get("T009")),
                    extension: text(row.get("T006")),
                    query_key: query_key.to_owned(),
                    source: VIOLATION_SOURCE.to_owned(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                    raw_json: row_json(row),
                };
                if violation.detail_id.is_none()
                    && violation.filing_date.is_none()
                    && violation.progress.is_none()
                    && violation.penalty_decision.is_none()
                    && violation.penalty_published_date.is_none()
                    && violation.case_type.is_none()
                    && violation.extension.is_none()
                {
                    continue;
                }
                batch.upsert_stock_violation(&violation)?;
                outcome.violations += 1;
            }
        }
        "dbmx" => {
            batch.clear_stock_guarantees(code, query_key, GUARANTEE_SOURCE)?;
            for (ordinal, row) in rows(payload).enumerate() {
                let guarantee = StockGuaranteeRow {
                    code: code.to_owned(),
                    row_key: row_identity(row, 0, ordinal),
                    report_date: date_text(row.get("N001")),
                    guarantor: text(row.get("N002")),
                    guaranteed_party: text(row.get("N003")),
                    amount: number(row.get("N004")),
                    currency: text(row.get("N005")),
                    guarantee_type: text(row.get("N008")),
                    completed_text: text(row.get("N009")),
                    related_party_text: text(row.get("N010")),
                    actual_date: date_text(row.get("N011")),
                    term: text(row.get("N012")),
                    query_key: query_key.to_owned(),
                    source: GUARANTEE_SOURCE.to_owned(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                    raw_json: row_json(row),
                };
                if guarantee.report_date.is_none()
                    && guarantee.guarantor.is_none()
                    && guarantee.guaranteed_party.is_none()
                    && guarantee.amount.is_none()
                    && guarantee.currency.is_none()
                    && guarantee.guarantee_type.is_none()
                    && guarantee.completed_text.is_none()
                    && guarantee.related_party_text.is_none()
                    && guarantee.actual_date.is_none()
                    && guarantee.term.is_none()
                {
                    continue;
                }
                batch.upsert_stock_guarantee(&guarantee)?;
                outcome.guarantees += 1;
            }
        }
        _ => outcome.raw_only_sections += 1,
    }
    Ok(outcome)
}

fn project_northbound_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    if section != "bszj" {
        outcome.raw_only_sections += 1;
        return Ok(outcome);
    }
    batch.clear_stock_northbound_holdings(code, query_key, NORTHBOUND_SOURCE)?;
    for row in rows(payload) {
        let Some(metric_date) = date_text(row.get("N001")) else {
            continue;
        };
        let holding = StockNorthboundHoldingRow {
            code: code.to_owned(),
            metric_date,
            holding_pct: number(row.get("N002")),
            holding_shares: number(row.get("N003")),
            change_shares: number(row.get("N004")),
            change_pct: number(row.get("N005")),
            close_price: number(row.get("N006")),
            query_key: query_key.to_owned(),
            source: NORTHBOUND_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        batch.upsert_stock_northbound_holding(&holding)?;
        outcome.northbound_holdings += 1;
    }
    Ok(outcome)
}

fn project_allotment_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    match section {
        "zfpg_bgq" => {
            batch.clear_stock_allotment_dates(code, query_key, ALLOTMENT_DATE_SOURCE)?;
            for row in rows(payload) {
                let Some(allotment_date) = date_text(row.get("rq")) else {
                    continue;
                };
                let entry = StockAllotmentDateRow {
                    code: code.to_owned(),
                    allotment_date,
                    query_key: query_key.to_owned(),
                    source: ALLOTMENT_DATE_SOURCE.to_owned(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                    raw_json: row_json(row),
                };
                batch.upsert_stock_allotment_date(&entry)?;
                outcome.allotment_dates += 1;
            }
        }
        "zfpg" => {
            batch.clear_stock_allotment_details(code, query_key, ALLOTMENT_DETAIL_SOURCE)?;
            let request_date = request_param(payload, 2).and_then(normalized_date);
            for (ordinal, row) in rows(payload).enumerate() {
                let Some(allotment_date) =
                    date_text(row.get("rq")).or_else(|| request_date.clone())
                else {
                    continue;
                };
                let detail = StockAllotmentDetailRow {
                    code: code.to_owned(),
                    allotment_date,
                    row_key: row_identity(row, 0, ordinal),
                    institution_name: text(row.get("T004")),
                    shareholder_id: text(row.get("T002")),
                    detail_param: text(row.get("T003")),
                    detail_flag: text(row.get("id")),
                    allotted_shares: number(row.get("T007")),
                    subscribed_shares: number(row.get("T008")),
                    allotted_amount: number(row.get("T012")),
                    lockup_months: row.get("T009").and_then(integer),
                    institution_type: text(row.get("T006")),
                    unlock_date: date_text(row.get("jjrq")),
                    query_key: query_key.to_owned(),
                    source: ALLOTMENT_DETAIL_SOURCE.to_owned(),
                    fetched_at: fetched_at.to_owned(),
                    run_id,
                    raw_json: row_json(row),
                };
                if detail.institution_name.is_none()
                    && detail.shareholder_id.is_none()
                    && detail.detail_param.is_none()
                    && detail.detail_flag.is_none()
                    && detail.allotted_shares.is_none()
                    && detail.subscribed_shares.is_none()
                    && detail.allotted_amount.is_none()
                    && detail.lockup_months.is_none()
                    && detail.institution_type.is_none()
                    && detail.unlock_date.is_none()
                {
                    continue;
                }
                batch.upsert_stock_allotment_detail(&detail)?;
                outcome.allotment_details += 1;
            }
        }
        _ => outcome.raw_only_sections += 1,
    }
    Ok(outcome)
}

fn project_index_changes_payload(
    batch: &Batch<'_>,
    code: &str,
    query_key: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    batch.clear_stock_index_changes(code, query_key, INDEX_CHANGE_SOURCE)?;
    for (ordinal, row) in rows(payload).enumerate() {
        let change = StockIndexChangeRow {
            code: code.to_owned(),
            row_key: row_identity(row, 0, ordinal),
            announce_date: date_text(row.get("N001")),
            direction: text(row.get("N002")),
            index_name: text(row.get("N003")),
            announce_day_pct: number(row.get("N004")),
            adjust_date: date_text(row.get("N005")),
            adjust_day_pct: number(row.get("N006")),
            query_key: query_key.to_owned(),
            source: INDEX_CHANGE_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
            raw_json: row_json(row),
        };
        if change.announce_date.is_none()
            && change.direction.is_none()
            && change.index_name.is_none()
            && change.announce_day_pct.is_none()
            && change.adjust_date.is_none()
            && change.adjust_day_pct.is_none()
        {
            continue;
        }
        batch.upsert_stock_index_change(&change)?;
        outcome.index_changes += 1;
    }
    Ok(outcome)
}

fn project_profit_forecast_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let action = request_param(payload, 1)
        .filter(|value| !value.is_empty())
        .or_else(|| (section != "default" && !section.is_empty()).then_some(section))
        .unwrap_or("");
    if !matches!(action, "ylyctj" | "forecast") {
        if !action.is_empty() {
            outcome.raw_only_sections += 1;
        }
        return Ok(outcome);
    }
    let meta = result_set_rows(payload, 0).next();
    let base_year = meta.and_then(|row| text(row.get("nyear")));
    let alignment_flag = meta.and_then(|row| row.get("flag")).and_then(integer);
    let institution_count = result_set_rows(payload, 4)
        .next()
        .and_then(|row| row.get("t023"))
        .and_then(integer);
    if let Some(base_year) = base_year {
        if let Some(row) = result_set_rows(payload, 1).next() {
            let forecast = StockProfitForecastRow {
                code: code.to_owned(),
                base_year,
                alignment_flag,
                eps_year1: number(row.get("T036")),
                eps_year2: number(row.get("T037")),
                eps_year3: number(row.get("T038")),
                net_profit_year1: number(row.get("T033")),
                net_profit_year2: number(row.get("T034")),
                net_profit_year3: number(row.get("T035")),
                revenue_year1: number(row.get("T021")),
                revenue_year2: number(row.get("T022")),
                revenue_year3: number(row.get("T023")),
                institution_count,
                source: PROFIT_FORECAST_SOURCE.to_owned(),
                fetched_at: fetched_at.to_owned(),
                run_id,
            };
            if forecast.eps_year1.is_some()
                || forecast.eps_year2.is_some()
                || forecast.eps_year3.is_some()
                || forecast.net_profit_year1.is_some()
                || forecast.net_profit_year2.is_some()
                || forecast.net_profit_year3.is_some()
                || forecast.revenue_year1.is_some()
                || forecast.revenue_year2.is_some()
                || forecast.revenue_year3.is_some()
                || forecast.institution_count.is_some()
            {
                batch.upsert_stock_profit_forecast(&forecast)?;
                outcome.profit_forecasts += 1;
            }
        }
    }
    for row in result_set_rows(payload, 2) {
        let Some(year) = text(row.get("T002")) else {
            continue;
        };
        let actual = StockProfitForecastActualRow {
            code: code.to_owned(),
            year,
            eps_actual: number(row.get("T055")),
            net_profit_actual: number(row.get("T018")),
            source: PROFIT_FORECAST_ACTUAL_SOURCE.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        if actual.eps_actual.is_none() && actual.net_profit_actual.is_none() {
            continue;
        }
        batch.upsert_stock_profit_forecast_actual(&actual)?;
        outcome.profit_forecast_actuals += 1;
    }
    Ok(outcome)
}

fn project_finance_diagnosis_payload(
    batch: &Batch<'_>,
    code: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    const CAPABILITY_SECTIONS: [&str; 6] = ["yynl", "ylnl", "cznl", "cznl2", "xjl", "zczl"];
    let mut outcome = StockProjectionOutcome::default();
    let action = request_param(payload, 0)
        .filter(|value| !value.is_empty())
        .or_else(|| (section != "default" && !section.is_empty()).then_some(section))
        .unwrap_or("");
    if CAPABILITY_SECTIONS.contains(&action) {
        let source = format!("f10.finance_diagnosis:{action}");
        for row in rows(payload) {
            let Some(report_date) = date_text(row.get("N002")) else {
                continue;
            };
            let entry = StockFinanceDiagnosisRow {
                code: code.to_owned(),
                section: action.to_owned(),
                report_date,
                stock_name: text(row.get("N000")),
                benchmark: text(row.get("N001")),
                rank: row.get("N003").and_then(integer),
                rank_change: row.get("N004").and_then(integer),
                grade_code: text(row.get("N005")),
                score: number(row.get("N006")),
                percentile: number(row.get("N007")),
                z_value: None,
                source: source.clone(),
                fetched_at: fetched_at.to_owned(),
                run_id,
            };
            if entry.stock_name.is_none()
                && entry.benchmark.is_none()
                && entry.rank.is_none()
                && entry.rank_change.is_none()
                && entry.grade_code.is_none()
                && entry.score.is_none()
                && entry.percentile.is_none()
            {
                continue;
            }
            batch.upsert_stock_finance_diagnosis(&entry)?;
            outcome.finance_diagnoses += 1;
        }
    } else if action == "zzyj" {
        let source = format!("f10.finance_diagnosis:{action}");
        for row in rows(payload) {
            let Some(report_date) = date_text(row.get("N001")) else {
                continue;
            };
            let Some(z_value) = number(row.get("N002")) else {
                continue;
            };
            let entry = StockFinanceDiagnosisRow {
                code: code.to_owned(),
                section: action.to_owned(),
                report_date,
                stock_name: None,
                benchmark: None,
                rank: None,
                rank_change: None,
                grade_code: None,
                score: None,
                percentile: None,
                z_value: Some(z_value),
                source: source.clone(),
                fetched_at: fetched_at.to_owned(),
                run_id,
            };
            batch.upsert_stock_finance_diagnosis(&entry)?;
            outcome.finance_diagnoses += 1;
        }
    } else if !action.is_empty() {
        outcome.raw_only_sections += 1;
    }
    Ok(outcome)
}

/// Project one 7709 corporate finance snapshot (already unit-normalized by
/// `datasets::persist_financials`) into profile and named metric rows.
pub fn project_financial_snapshot_in_batch(
    batch: &Batch<'_>,
    row: &FinancialSnapshotRow,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let code = normalized_code(&row.code);
    let mut outcome = StockProjectionOutcome::default();
    let profile = StockProfileRow {
        code: code.clone(),
        name: None,
        market: matches!(code.get(..2), Some("sh" | "sz" | "bj")).then(|| code[..2].to_owned()),
        industry_code: row.industry_code,
        industry_name: None,
        province_code: row.province_code,
        ipo_date: row.ipo_date.clone(),
        total_shares: row.total_shares,
        float_shares: row.float_shares,
        shareholders: row.shareholders,
        stock_type: None,
        themes_json: None,
        source: FINANCE_SOURCE.to_owned(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    };
    batch.upsert_stock_profile(&profile)?;
    outcome.profiles += 1;

    let period = StockFinancialPeriodRow {
        code: code.clone(),
        report_date: row.updated_date.clone(),
        period_type: "snapshot".to_owned(),
        announced_at: None,
        available_at: None,
        source: FINANCE_SOURCE.to_owned(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    };
    batch.upsert_stock_financial_period(&period)?;
    outcome.periods += 1;

    let metrics: [(&str, Option<f64>, &str); 10] = [
        ("eps", row.eps, "元/股"),
        ("bvps", row.bvps, "元/股"),
        ("total_assets", row.total_assets, "元"),
        ("net_assets", row.net_assets, "元"),
        ("revenue", row.revenue, "元"),
        ("net_profit", row.net_profit, "元"),
        ("operating_profit", row.operating_profit, "元"),
        ("total_shares", row.total_shares, "股"),
        ("float_shares", row.float_shares, "股"),
        (
            "shareholders",
            row.shareholders.map(|value| value as f64),
            "户",
        ),
    ];
    for (metric_key, value, unit) in metrics {
        let Some(value_num) = value else {
            continue;
        };
        let metric = StockFinancialMetricRow {
            code: code.clone(),
            report_date: row.updated_date.clone(),
            period_type: "snapshot".to_owned(),
            metric_key: metric_key.to_owned(),
            value_num: Some(value_num),
            value_text: None,
            unit: Some(unit.to_owned()),
            source: FINANCE_SOURCE.to_owned(),
            source_field: Some(metric_key.to_owned()),
            normalizer_version: STOCK_NORMALIZER_VERSION.to_owned(),
            fetched_at: fetched_at.to_owned(),
            run_id,
        };
        batch.upsert_stock_financial_metric(&metric)?;
        outcome.metrics += 1;
    }
    Ok(outcome)
}

/// Rebuild stock projections from raw local documents/snapshots for one code.
/// Never calls an upstream gateway.
pub fn rebuild_stock_projection(
    store: &Store,
    raw_code: &str,
) -> Result<StockProjectionOutcome, StoreError> {
    let code = normalized_code(raw_code);
    let variants = code_variants(raw_code);
    let mut documents = Vec::new();
    let mut seen_documents = BTreeSet::new();
    for variant in &variants {
        for meta in store.list_f10_range(Some(variant), None, None, None, 2000, 0)? {
            if normalized_code(&meta.code) != code {
                continue;
            }
            let key = (meta.code.clone(), meta.entry.clone(), meta.section.clone());
            if !seen_documents.insert(key) {
                continue;
            }
            if let Some(payload) = store.get_f10_document(&meta.code, &meta.entry, &meta.section)? {
                documents.push((meta, payload));
            }
        }
    }

    let mut snapshots = Vec::new();
    let mut seen_snapshots = BTreeSet::new();
    for variant in &variants {
        for row in store.list_financial_snapshots_range(Some(variant), None, None, 2000, 0)? {
            if normalized_code(&row.code) != code {
                continue;
            }
            if seen_snapshots.insert((normalized_code(&row.code), row.updated_date.clone())) {
                snapshots.push(row);
            }
        }
    }

    let fetched_at = format_iso_utc(now_epoch());
    store.write_batch(|batch| {
        let mut outcome = StockProjectionOutcome::default();
        for (meta, payload) in &documents {
            let projected = project_f10_payload_in_batch(
                batch,
                &meta.code,
                &meta.entry,
                &meta.section,
                payload,
                &meta.fetched_at,
                None,
            )?;
            outcome.add(projected);
        }
        for snapshot in &snapshots {
            let projected =
                project_financial_snapshot_in_batch(batch, snapshot, &fetched_at, None)?;
            outcome.add(projected);
        }
        Ok(outcome)
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use serde_json::json;

    fn projection_store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn projects_profile_topics_and_valuation_from_documented_f10_shapes() {
        let store = projection_store();
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_comreq",
                    "default",
                    &json!({
                        "entry": "CWServ.tdxf10_gg_comreq",
                        "request_body": {"Params": ["gpquery", "000034"]},
                        "result_sets": [{"rows": [{"T003": "神州数码", "T002": "000034", "sc": 0}]}]
                    }),
                    "2026-12-23T01:00:00.000Z",
                    Some(7),
                )?);
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_gsgk",
                    "8",
                    &json!({
                        "entry": "CWServ.tdxf10_gg_gsgk",
                        "request_body": {"Params": ["8", "000034", ""]},
                        "result_sets": [{"rows": [{"T035": "A股", "T031": "1994-05-09"}]}]
                    }),
                    "2026-12-23T01:01:00.000Z",
                    Some(8),
                )?);
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_comreq",
                    "default",
                    &json!({
                        "entry": "CWServ.tdxf10_gg_comreq",
                        "request_body": {"Params": ["rdtcgn", "000034"]},
                        "result_sets": [{"rows": [
                            {"t001": "2945", "t002": "存储芯片"},
                            {"t001": "3001", "t002": "AI手机PC"}
                        ]}]
                    }),
                    "2026-12-23T01:02:00.000Z",
                    Some(9),
                )?);
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "HQServ.hq_nlp_gpsj",
                    "default",
                    &json!({
                        "entry": "HQServ.hq_nlp_gpsj",
                        "result_sets": [
                            {"rows": [{"Total": "1"}]},
                            {"rows": [{
                                "DATE": "20260528",
                                "PETTM": "49.31",
                                "PEBFW": "86.78",
                                "PBMRQ": "2.38",
                                "PBBFW": "56.20",
                                "PCFOCFTTM": "-3.49",
                                "PSTTM": "0.18",
                                "PEG": "0.35",
                                "AVGMVM": "22307115008.00",
                                "ALIQMV": "26709751808.00"
                            }]}
                        ]
                    }),
                    "2026-12-23T01:03:00.000Z",
                    Some(10),
                )?);
                Ok(total)
            })
            .unwrap();

        assert_eq!(outcome.profiles, 3);
        assert_eq!(outcome.valuations, 1);
        let profile = store.get_stock_profile("sz000034").unwrap().unwrap();
        assert_eq!(profile.name.as_deref(), Some("神州数码"));
        assert_eq!(profile.market.as_deref(), Some("sz"));
        assert_eq!(profile.ipo_date.as_deref(), Some("1994-05-09"));
        assert_eq!(profile.stock_type.as_deref(), Some("A股"));
        let themes: Value = serde_json::from_str(profile.themes_json.as_deref().unwrap()).unwrap();
        assert_eq!(themes.as_array().unwrap().len(), 2);
        assert_eq!(themes[0]["topic_name"], "存储芯片");

        let valuations = store
            .list_stock_valuation_snapshots("sz000034", 10, 0)
            .unwrap();
        assert_eq!(valuations.len(), 1);
        assert_eq!(valuations[0].as_of_date, "2026-05-28");
        assert_eq!(valuations[0].pe_ttm, Some(49.31));
        assert_eq!(valuations[0].pb_mrq, Some(2.38));
        assert_eq!(valuations[0].float_market_cap, Some(22_307_115_008.0));
        assert_eq!(valuations[0].total_market_cap, Some(26_709_751_808.0));
        assert_eq!(valuations[0].source, VALUATION_SOURCE);
    }

    #[test]
    fn projects_financial_snapshot_with_units_and_leaves_missing_metrics_out() {
        let store = projection_store();
        let row = FinancialSnapshotRow {
            code: "sz000001".to_owned(),
            updated_date: "2026-09-30".to_owned(),
            ipo_date: Some("1991-04-03".to_owned()),
            eps: Some(1.25),
            bvps: Some(22.5),
            total_assets: Some(6_000_000_000_000.0),
            net_assets: Some(500_000_000_000.0),
            revenue: Some(120_000_000_000.0),
            net_profit: Some(45_000_000_000.0),
            operating_profit: None,
            total_shares: Some(19_405_918_750.0),
            float_shares: Some(19_405_685_000.0),
            shareholders: Some(406_492),
            province_code: Some(18),
            industry_code: Some(1),
        };
        let outcome = store
            .write_batch(|batch| {
                project_financial_snapshot_in_batch(
                    batch,
                    &row,
                    "2026-12-23T02:00:00.000Z",
                    Some(3),
                )
            })
            .unwrap();
        assert_eq!(outcome.profiles, 1);
        assert_eq!(outcome.periods, 1);
        assert_eq!(outcome.metrics, 9);

        let profile = store.get_stock_profile("sz000001").unwrap().unwrap();
        assert_eq!(profile.market.as_deref(), Some("sz"));
        assert_eq!(profile.ipo_date.as_deref(), Some("1991-04-03"));
        assert_eq!(profile.total_shares, Some(19_405_918_750.0));
        assert_eq!(profile.shareholders, Some(406_492));
        assert_eq!(profile.source, FINANCE_SOURCE);

        let periods = store
            .list_stock_financial_periods("sz000001", 10, 0)
            .unwrap();
        assert_eq!(periods.len(), 1);
        assert_eq!(periods[0].report_date, "2026-09-30");
        assert_eq!(periods[0].period_type, "snapshot");
        assert!(periods[0].announced_at.is_none());
        assert!(periods[0].available_at.is_none());

        let metrics = store
            .list_stock_financial_metrics("sz000001", 20, 0)
            .unwrap();
        assert_eq!(metrics.len(), 9);
        let revenue = metrics
            .iter()
            .find(|metric| metric.metric_key == "revenue")
            .unwrap();
        assert_eq!(revenue.value_num, Some(120_000_000_000.0));
        assert_eq!(revenue.unit.as_deref(), Some("元"));
        assert_eq!(revenue.source_field.as_deref(), Some("revenue"));
        assert!(metrics
            .iter()
            .all(|metric| metric.metric_key != "operating_profit"));
    }

    #[test]
    fn rebuild_reads_raw_documents_and_snapshots_from_existing_code_spellings() {
        let store = projection_store();
        store
            .upsert_f10_document(
                "000034",
                "CWServ.tdxf10_gg_comreq",
                "default",
                &json!({
                    "entry": "CWServ.tdxf10_gg_comreq",
                    "request_body": {"Params": ["rdtcgn", "000034"]},
                    "result_sets": [{"rows": [{"t001": "1", "t002": "云计算"}]}]
                }),
                "2026-12-23T03:00:00.000Z",
                None,
            )
            .unwrap();
        store
            .upsert_financial_snapshot(
                &FinancialSnapshotRow {
                    code: "sz000034".to_owned(),
                    updated_date: "2026-09-30".to_owned(),
                    ipo_date: Some("1994-05-09".to_owned()),
                    eps: Some(0.5),
                    bvps: Some(5.0),
                    total_assets: Some(1000.0),
                    net_assets: Some(500.0),
                    revenue: Some(300.0),
                    net_profit: Some(30.0),
                    operating_profit: Some(35.0),
                    total_shares: Some(100.0),
                    float_shares: Some(80.0),
                    shareholders: Some(1000),
                    province_code: None,
                    industry_code: Some(3),
                },
                None,
            )
            .unwrap();
        let outcome = rebuild_stock_projection(&store, "000034").unwrap();
        assert!(outcome.profiles >= 1);
        assert!(outcome.metrics >= 7);
        let profile = store.get_stock_profile("sz000034").unwrap().unwrap();
        assert!(profile.themes_json.unwrap().contains("云计算"));
        assert_eq!(
            store
                .get_stock_profile("sz000034")
                .unwrap()
                .unwrap()
                .ipo_date
                .as_deref(),
            Some("1994-05-09")
        );
        assert_eq!(
            store
                .list_stock_financial_metrics("sz000034", 20, 0)
                .unwrap()
                .len(),
            10
        );
    }
    #[test]
    fn projects_financial_statements_with_validated_template_labels_only() {
        let store = projection_store();
        let payload = json!({
            "entry": "CWServ.tdxf10_gg_cwfx",
            "request_body": {"Params": ["000034", "zcfzb", ""]},
            "result_sets": [{
                "key": "table1",
                "rows": [{
                    "rtype": "zcfzb",
                    "nhytype": 0,
                    "zqname": "神州数码",
                    "rq": "2026-03-31",
                    "T039": 56_061_255_922.07,
                    "T120": 1.0,
                    "T120__2": 2.0,
                    "UNKNOWN_FIELD": "raw-note"
                }]
            }]
        });
        let outcome = store
            .write_batch(|batch| {
                project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_cwfx",
                    "default",
                    &payload,
                    "2026-12-23T04:00:00.000Z",
                    Some(21),
                )
            })
            .unwrap();
        assert_eq!(outcome.statements, 4);
        let rows = store
            .list_stock_financial_statements("sz000034", Some("zcfzb"), 20, 0)
            .unwrap();
        assert_eq!(rows.len(), 4);
        let assets = rows.iter().find(|row| row.field_key == "T039").unwrap();
        assert_eq!(assets.report_date, "2026-03-31");
        assert_eq!(assets.report_type, "zcfzb");
        assert_eq!(assets.industry_template, 0);
        assert_eq!(assets.field_label.as_deref(), Some("资产总计"));
        assert_eq!(assets.value_num, Some(56_061_255_922.07));
        assert!(assets.unit.is_none());
        let duplicate = rows.iter().find(|row| row.field_key == "T120__2").unwrap();
        assert_eq!(
            duplicate.field_label.as_deref(),
            Some("应收票据及应收账款（2）")
        );
        let unmapped = rows
            .iter()
            .find(|row| row.field_key == "UNKNOWN_FIELD")
            .unwrap();
        assert!(unmapped.field_label.is_none());
        assert_eq!(unmapped.value_text.as_deref(), Some("raw-note"));
        assert_eq!(rows[0].normalizer_version, STOCK_NORMALIZER_VERSION);

        // Unknown industry templates must not reuse the general-company map.
        let unknown_template = json!({
            "entry": "CWServ.tdxf10_gg_cwfx",
            "request_body": {"Params": ["000034", "zcfzb", ""]},
            "result_sets": [{"rows": [{"rtype": "zcfzb", "nhytype": 9, "rq": "2026-03-31", "T039": 1.0}]}]
        });
        let skipped = store
            .write_batch(|batch| {
                project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_cwfx",
                    "default",
                    &unknown_template,
                    "2026-12-23T04:01:00.000Z",
                    Some(22),
                )
            })
            .unwrap();
        assert_eq!(skipped.statements, 0);

        // Request/report type mismatch is rejected rather than mislabeled.
        let mismatch = json!({
            "entry": "CWServ.tdxf10_gg_cwfx",
            "request_body": {"Params": ["000034", "zcfzb", ""]},
            "result_sets": [{"rows": [{"rtype": "lyb", "nhytype": 0, "rq": "2026-03-31", "T039": 1.0}]}]
        });
        let skipped = store
            .write_batch(|batch| {
                project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_cwfx",
                    "default",
                    &mismatch,
                    "2026-12-23T04:02:00.000Z",
                    Some(23),
                )
            })
            .unwrap();
        assert_eq!(skipped.statements, 0);
    }
    #[test]
    fn projects_capital_shareholder_count_and_dividend_payloads() {
        let store = projection_store();
        let capital = json!({
            "entry": "CWServ.tdxf10_gg_gbjg",
            "request_body": {"Params": ["688004", "gbjg"]},
            "result_sets": [{"rows": [{
                "T002": "2026-06-30",
                "T003": 80_088_000,
                "T004": 80_088_000,
                "T010": 80_088_000,
                "T011": 80_088_000,
                "T019": 80_088_000,
                "N010": 49_585_216
            }]}]
        });
        let shareholder = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "gdrs", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{
                "T002": "2026-06-30",
                "T003": 5465,
                "T004": 14654.7118,
                "T005": -9.1136,
                "T006": 10.0274,
                "T007": 18.2,
                "T012": -548
            }]}]
        });
        let dividends = json!({
            "entry": "CWServ.tdxf10_gg_fhrz",
            "request_body": {"Params": ["000034", "fh"]},
            "result_sets": [{"rows": [{
                "rq": "2025-12-31",
                "T003": "2026-03-31",
                "T004": "10转4派0.73元(含税)",
                "T006": 0.7711,
                "T026": 5.05,
                "T021": "2026-05-18",
                "T023": "2026-05-19",
                "T036": "实施分配",
                "aT036": "036003",
                "glzfl": 10.14,
                "jdcode": "全体股东"
            }]}]
        });
        let ignored = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "other"]},
            "result_sets": [{"rows": [{"T002": "2026-06-30", "T003": 1}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, section, payload) in [
                    ("CWServ.tdxf10_gg_gbjg", "default", &capital),
                    ("CWServ.tdxf10_gg_gdyj", "default", &shareholder),
                    ("CWServ.tdxf10_gg_fhrz", "default", &dividends),
                    ("CWServ.tdxf10_gg_gdyj", "default", &ignored),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "688004",
                        entry,
                        section,
                        payload,
                        "2026-12-23T05:00:00.000Z",
                        Some(31),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.capital_snapshots, 1);
        assert_eq!(outcome.shareholder_counts, 1);
        assert_eq!(outcome.dividends, 1);

        let code = normalize_code("688004").unwrap();
        let capital = store.list_stock_share_capital(&code, 10, 0).unwrap();
        assert_eq!(capital.len(), 1);
        assert_eq!(capital[0].as_of_date, "2026-06-30");
        assert_eq!(capital[0].total_shares, Some(80_088_000.0));
        assert_eq!(capital[0].unrestricted_circulating, Some(80_088_000.0));
        assert_eq!(capital[0].source, SHARE_CAPITAL_SOURCE);

        let counts = store.list_stock_shareholder_counts(&code, 10, 0).unwrap();
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].shareholder_count, Some(5465.0));
        assert_eq!(counts[0].shareholders_change_pct, Some(-9.1136));
        assert_eq!(counts[0].shareholders_change, Some(-548.0));

        let dividends = store.list_stock_dividends(&code, 10, 0).unwrap();
        assert_eq!(dividends.len(), 1);
        assert_eq!(dividends[0].report_date, "2025-12-31");
        assert_eq!(dividends[0].board_date, "2026-03-31");
        assert_eq!(
            dividends[0].plan_text.as_deref(),
            Some("10转4派0.73元(含税)")
        );
        assert_eq!(dividends[0].record_date.as_deref(), Some("2026-05-18"));
        assert_eq!(dividends[0].ex_dividend_date.as_deref(), Some("2026-05-19"));
        assert_eq!(dividends[0].payout_ratio, Some(10.14));
        assert_eq!(dividends[0].progress_code.as_deref(), Some("036003"));
    }
    #[test]
    fn projects_business_composition_rows_with_report_metadata_and_skips_other_sections() {
        let store = projection_store();
        let payload = json!({
            "entry": "CWServ.tdxf10_gg_jyfx",
            "request_body": {"Params": ["000034", "zygc", "20251231"]},
            "result_sets": [
                {"rows": [{"rq": "2025-12-31", "nhytype": 0, "ct_acp": "1"}]},
                {"rows": [
                    {
                        "N000": "按行业",
                        "N001": 1,
                        "N002": "IT分销及增值服务",
                        "N003": 135_519_017_296.02,
                        "N004": 94.273414,
                        "N005": 131_903_747_358.28,
                        "N006": 94.985694,
                        "N007": 3_615_269_937.74,
                        "N008": 74.021466,
                        "N009": 2.667721
                    },
                    {
                        "N000": "按产品",
                        "N001": 2,
                        "N002": "云服务",
                        "N003": 8_000_000_000.0,
                        "N004": 5.726586,
                        "N009": 12.5
                    }
                ]}
            ]
        });
        let ignored = json!({
            "entry": "CWServ.tdxf10_gg_jyfx",
            "request_body": {"Params": ["000034", "qwm", "20251231"]},
            "result_sets": [{"rows": [{"rq": "2025-12-31", "N002": "客户A", "N003": 1.0}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_jyfx",
                    "default",
                    &payload,
                    "2026-12-23T06:00:00.000Z",
                    Some(41),
                )?);
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_jyfx",
                    "default",
                    &ignored,
                    "2026-12-23T06:01:00.000Z",
                    Some(42),
                )?);
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.business_compositions, 2);
        let code = normalize_code("000034").unwrap();
        let rows = store
            .list_stock_business_compositions(&code, Some("2025-12-31"), 20, 0)
            .unwrap();
        assert_eq!(rows.len(), 2);
        let distribution = rows
            .iter()
            .find(|row| row.item_name == "IT分销及增值服务")
            .unwrap();
        assert_eq!(distribution.category, "按行业");
        assert_eq!(distribution.revenue, Some(135_519_017_296.02));
        assert_eq!(distribution.revenue_share_pct, Some(94.273414));
        assert_eq!(distribution.gross_margin_pct, Some(2.667721));
        assert_eq!(distribution.source, BUSINESS_COMPOSITION_SOURCE);
        let cloud = rows.iter().find(|row| row.item_name == "云服务").unwrap();
        assert_eq!(cloud.category, "按产品");
        assert!(cloud.cost.is_none());
    }

    #[test]
    fn projects_extended_capital_structure_sections_without_guessing() {
        let store = projection_store();
        let changes = json!({
            "entry": "CWServ.tdxf10_gg_gbjg",
            "request_body": {"Params": ["000034", "gbbd"]},
            "result_sets": [{"rows": [
                {"T002": "2026-03-31", "T003": 500_000_000.0, "T004": 480_000_000.0,
                 "T006": 20_000_000.0, "T007": 4.1667, "T008": 1},
                {"T002": "2026-01-01", "T008": "reason-only"}
            ]}]
        });
        let buyback = json!({
            "entry": "CWServ.tdxf10_gg_gbjg",
            "request_body": {"Params": ["000034", "gphg"]},
            "result_sets": [{"rows": [{
                "N001": "2025-10-10", "N002": "回购完成", "N004": "2024-10-09",
                "N005": 1_332_623, "N006": 1.6639, "N007": 37.52, "N008": 50_000_000,
                "N009": "2024-10-07", "N010": "2025-10-06",
                "N021": "将股份用于员工持股计划或者股权激励", "closep": 42.73
            }]}]
        });
        let restricted = json!({
            "entry": "CWServ.tdxf10_gg_gbjg",
            "request_body": {"Params": ["000034", "xslt"]},
            "result_sets": [{"rows": [{
                "T011": 20230605, "T013": 20200612, "T003": 20230612,
                "T014": 28.77, "T004": 1695.668, "T010": 5680, "cur": "20261013",
                "T012": "实施", "T006": "首发、公开增发网下配售股份", "price": 39.1
            }]}]
        });
        let details = json!({
            "entry": "CWServ.tdxf10_gg_gbjg_xsjjmx",
            "request_body": {"Params": ["000034", "20260630"]},
            "result_sets": [{"rows": [
                {"T004": 123_456.0, "T007": "股东A", "T011": 20260101,
                 "xsyy": "首发限售", "cur": "20260630"},
                {"T003": "20260701", "T004": 200_000.0, "T007": "股东B"}
            ]}]
        });
        let unknown_action = json!({
            "entry": "CWServ.tdxf10_gg_gbjg",
            "request_body": {"Params": ["000034", "other"]},
            "result_sets": [{"rows": [{"T002": "2026-01-01", "T003": 1.0}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, payload) in [
                    ("CWServ.tdxf10_gg_gbjg", &changes),
                    ("CWServ.tdxf10_gg_gbjg", &buyback),
                    ("CWServ.tdxf10_gg_gbjg", &restricted),
                    ("CWServ.tdxf10_gg_gbjg_xsjjmx", &details),
                    ("CWServ.tdxf10_gg_gbjg", &unknown_action),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "000034",
                        entry,
                        "default",
                        payload,
                        "2026-12-23T07:00:00.000Z",
                        Some(51),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.capital_changes, 1);
        assert_eq!(outcome.buybacks, 1);
        assert_eq!(outcome.restricted_listings, 1);
        assert_eq!(outcome.restricted_details, 2);

        let code = normalize_code("000034").unwrap();
        let change_rows = store.list_stock_capital_changes(&code, 10, 0).unwrap();
        assert_eq!(change_rows.len(), 1);
        assert_eq!(change_rows[0].change_date, "2026-03-31");
        assert_eq!(change_rows[0].change_shares, Some(20_000_000.0));
        assert_eq!(change_rows[0].reason_code, "1");
        assert_eq!(change_rows[0].source, CAPITAL_CHANGE_SOURCE);

        let buyback_rows = store.list_stock_buybacks(&code, 10, 0).unwrap();
        assert_eq!(buyback_rows.len(), 1);
        assert_eq!(buyback_rows[0].latest_announcement_date, "2025-10-10");
        assert_eq!(buyback_rows[0].first_announcement_date, "2024-10-09");
        assert_eq!(buyback_rows[0].avg_price, Some(37.52));
        assert_eq!(buyback_rows[0].latest_close_price, Some(42.73));
        assert_eq!(buyback_rows[0].source, BUYBACK_SOURCE);

        let listing_rows = store.list_stock_restricted_listings(&code, 10, 0).unwrap();
        assert_eq!(listing_rows.len(), 1);
        assert_eq!(listing_rows[0].unlock_date, "2023-06-12");
        assert_eq!(
            listing_rows[0].announcement_date.as_deref(),
            Some("2023-06-05")
        );
        assert_eq!(listing_rows[0].unlock_shares, Some(5680.0));
        assert_eq!(listing_rows[0].unlock_shares_wan, Some(28.77));
        assert_eq!(listing_rows[0].unlock_market_value_wan, Some(1695.668));
        assert_eq!(listing_rows[0].source, RESTRICTED_LISTING_SOURCE);

        let detail_rows = store.list_stock_restricted_details(&code, 10, 0).unwrap();
        assert_eq!(detail_rows.len(), 2);
        let first = detail_rows
            .iter()
            .find(|row| row.shareholder_name == "股东A")
            .unwrap();
        assert_eq!(first.unlock_date, "2026-06-30");
        assert_eq!(first.unlock_quantity, Some(123_456.0));
        assert_eq!(first.reason.as_deref(), Some("首发限售"));
        assert_eq!(first.source, RESTRICTED_DETAIL_SOURCE);
    }

    #[test]
    fn projects_controller_top_shareholders_changes_and_plans() {
        let store = projection_store();
        let controller = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "kggd", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {
                    "T001": "2025-12-31",
                    "T004": 17.61,
                    "T006": 17.61,
                    "t005": 112_146,
                    "kggd": "股东甲",
                    "sjkzr": "股东甲",
                    "zzkzr": "股东甲",
                    "T008": "控制链A",
                    "T009": "控制链B",
                    "N005": "股东甲(17.61%)",
                    "N006": "示例股份有限公司",
                    "ifdidgd": 0
                },
                {"T002": "2025-12-31", "kggd": "无报告期"}
            ]}]
        });
        let top = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "sdgdbgq", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {
                    "rq": "2026-06-30",
                    "gd": "股东甲",
                    "cgs": 112_146,
                    "bl": 17.61,
                    "xz": "流通A股",
                    "lb": "境内非国有法人",
                    "stp": 1
                },
                {"rq": "2026-06-30", "bl": 1.0}
            ]}]
        });
        let changes = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "cgbd", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {
                    "qs": "2026-01-01",
                    "jz": "2026-03-31",
                    "T005": "股东乙",
                    "T006": 12.5,
                    "T007": 200_000,
                    "T008": 1_200_000,
                    "T009": "集中竞价",
                    "T011": "董事"
                },
                {"T005": "无起始日", "T007": 1.0}
            ]}]
        });
        let plan = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "gdzjcjh", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {
                    "N001": "2026-03-13",
                    "N002": "减持",
                    "N003": "股东乙",
                    "N004": "董事",
                    "N005": 220_937,
                    "N006": 0.0305,
                    "N008": 3_000_000,
                    "N009": "2026-04-07",
                    "N010": "2026-07-06",
                    "N011": "进行中",
                    "N012": 1_078_327
                },
                {"N001": "2026-03-13", "N002": "减持"}
            ]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for payload in [&controller, &top, &changes, &plan] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "688004",
                        "CWServ.tdxf10_gg_gdyj",
                        "default",
                        payload,
                        "2026-12-23T08:00:00.000Z",
                        Some(61),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.controllers, 1);
        assert_eq!(outcome.top_shareholders, 1);
        assert_eq!(outcome.shareholder_changes, 1);
        assert_eq!(outcome.shareholder_change_plans, 1);

        let code = normalize_code("688004").unwrap();
        let controllers = store.list_stock_controllers(&code, 10, 0).unwrap();
        assert_eq!(controllers.len(), 1);
        assert_eq!(controllers[0].report_date, "2025-12-31");
        assert_eq!(
            controllers[0].controlling_shareholder.as_deref(),
            Some("股东甲")
        );
        assert_eq!(controllers[0].controlling_share_pct, Some(17.61));
        assert_eq!(controllers[0].controlling_shares, Some(112_146.0));
        assert_eq!(controllers[0].control_chain.as_deref(), Some("控制链A"));
        assert_eq!(
            controllers[0].company_full_name.as_deref(),
            Some("示例股份有限公司")
        );
        assert_eq!(controllers[0].source, CONTROLLER_SOURCE);

        let top_rows = store.list_stock_top_shareholders(&code, 10, 0).unwrap();
        assert_eq!(top_rows.len(), 1);
        assert_eq!(top_rows[0].shareholder_name, "股东甲");
        assert_eq!(top_rows[0].rank, "1");
        assert_eq!(top_rows[0].shares, Some(112_146.0));
        assert_eq!(top_rows[0].holding_pct, Some(17.61));
        assert_eq!(
            top_rows[0].shareholder_type.as_deref(),
            Some("境内非国有法人")
        );
        assert_eq!(top_rows[0].source, TOP_SHAREHOLDER_SOURCE);

        let change_rows = store.list_stock_shareholder_changes(&code, 10, 0).unwrap();
        assert_eq!(change_rows.len(), 1);
        assert_eq!(change_rows[0].shareholder_name, "股东乙");
        assert_eq!(change_rows[0].start_date, "2026-01-01");
        assert_eq!(change_rows[0].end_date, "2026-03-31");
        assert_eq!(change_rows[0].change_shares, Some(200_000.0));
        assert_eq!(change_rows[0].change_method, "集中竞价");
        assert_eq!(change_rows[0].identity.as_deref(), Some("董事"));
        assert_eq!(change_rows[0].source, SHAREHOLDER_CHANGE_SOURCE);

        let plan_rows = store
            .list_stock_shareholder_change_plans(&code, 10, 0)
            .unwrap();
        assert_eq!(plan_rows.len(), 1);
        assert_eq!(plan_rows[0].shareholder_name, "股东乙");
        assert_eq!(plan_rows[0].latest_announcement_date, "2026-03-13");
        assert_eq!(plan_rows[0].detail_record_id, "1078327");
        assert_eq!(plan_rows[0].direction.as_deref(), Some("减持"));
        assert_eq!(plan_rows[0].planned_max_shares, Some(220_937.0));
        assert_eq!(plan_rows[0].planned_max_amount, Some(3_000_000.0));
        assert_eq!(plan_rows[0].progress.as_deref(), Some("进行中"));
        assert_eq!(plan_rows[0].source, SHAREHOLDER_CHANGE_PLAN_SOURCE);
    }

    #[test]
    fn projects_institution_summaries_and_type_breakdowns() {
        let store = projection_store();
        let summary = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "jgcg", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {
                    "T002": "2026-06-30",
                    "T003": 42,
                    "T005": 12_345_678,
                    "T006": 234_567,
                    "T007": 987_654_321,
                    "T008": 15.25,
                    "T010": 14.75,
                    "T014": 293_944.7
                },
                {"T002": "2026-03-31"}
            ]}]
        });
        let types = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "jgcgz", "", "20260630", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {"T003": "基金", "T005": 8_000_000, "T008": 9.88, "T012": 120_000, "sT012": "增持"},
                {"T003": "QFII", "T005": 500_000, "T008": 0.62, "sT012": "新进"},
                {"T003": "社保"},
                {"T005": 100.0}
            ]}]
        });
        let missing_date = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "jgcgz", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{"T003": "基金", "T005": 1.0}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for payload in [&summary, &types, &missing_date] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "688004",
                        "CWServ.tdxf10_gg_gdyj",
                        "default",
                        payload,
                        "2026-12-23T08:30:00.000Z",
                        Some(71),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.institution_summaries, 1);
        assert_eq!(outcome.institution_types, 2);

        let code = normalize_code("688004").unwrap();
        let summaries = store.list_stock_institutions(&code, 10, 0).unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].report_date, "2026-06-30");
        assert_eq!(summaries[0].institution_count, Some(42.0));
        assert_eq!(summaries[0].total_shares, Some(12_345_678.0));
        assert_eq!(summaries[0].holding_pct, Some(15.25));
        assert_eq!(summaries[0].avg_shares, Some(293_944.7));
        assert_eq!(summaries[0].source, INSTITUTION_SOURCE);

        let type_rows = store.list_stock_institution_types(&code, 10, 0).unwrap();
        assert_eq!(type_rows.len(), 2);
        let fund = type_rows
            .iter()
            .find(|row| row.institution_type == "基金")
            .unwrap();
        assert_eq!(fund.report_date, "2026-06-30");
        assert_eq!(fund.shares, Some(8_000_000.0));
        assert_eq!(fund.holding_pct, Some(9.88));
        assert_eq!(fund.change_value, Some(120_000.0));
        assert_eq!(fund.change_text.as_deref(), Some("增持"));
        assert_eq!(fund.source, INSTITUTION_TYPE_SOURCE);
        let qfii = type_rows
            .iter()
            .find(|row| row.institution_type == "QFII")
            .unwrap();
        assert_eq!(qfii.change_text.as_deref(), Some("新进"));
    }

    #[test]
    fn projects_profit_forecasts_actuals_and_finance_diagnoses() {
        let store = projection_store();
        let forecast = json!({
            "entry": "CWServ.tdxf10_gg_ybpj",
            "request_body": {"Params": ["688004", "ylyctj"]},
            "result_sets": [
                {"key": "table0", "rows": [{"nyear": "2026", "flag": 0}]},
                {"key": "table1", "rows": [{
                    "T036": 1.183,
                    "T037": 1.513,
                    "T038": 2.0,
                    "T033": 85_636.75,
                    "T034": 109_685.5,
                    "T035": 145_129.25,
                    "T021": 16_179_042.5,
                    "T022": 18_074_898.75,
                    "T023": 20_479_405.0
                }]},
                {"key": "table2", "rows": [
                    {"T002": "2025", "T055": 1.05, "T018": 70_000.0},
                    {"T002": "2024"}
                ]},
                {"key": "table3", "rows": []},
                {"key": "table4", "rows": [{"t023": 18}]}
            ]
        });
        let wrong_section = json!({
            "entry": "CWServ.tdxf10_gg_ybpj",
            "request_body": {"Params": ["688004", "yzyq"]},
            "result_sets": [
                {"rows": [{"nyear": "2026"}]},
                {"rows": [{"T036": 1.0}]}
            ]
        });
        let capability = json!({
            "entry": "CWServ.tdxf10_gg_cwzd",
            "request_body": {"Params": ["yynl", "688004", ""]},
            "result_sets": [{"rows": [
                {
                    "N000": "神州数码",
                    "N001": "软件服务",
                    "N002": "2025-12-31",
                    "N003": 12,
                    "N004": 3,
                    "N005": "A",
                    "N006": 78,
                    "N007": 85.5
                },
                {"N002": "bad"}
            ]}]
        });
        let z_warning = json!({
            "entry": "CWServ.tdxf10_gg_cwzd",
            "request_body": {"Params": ["zzyj", "688004", ""]},
            "result_sets": [{"rows": [{"N001": "20251231", "N002": 2.35}]}]
        });
        let other_section = json!({
            "entry": "CWServ.tdxf10_gg_cwzd",
            "request_body": {"Params": ["cwzpf_zx", "688004", ""]},
            "result_sets": [{"rows": [{"N002": "2025-12-31", "N006": 90}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, payload) in [
                    ("CWServ.tdxf10_gg_ybpj", &forecast),
                    ("CWServ.tdxf10_gg_ybpj", &wrong_section),
                    ("CWServ.tdxf10_gg_cwzd", &capability),
                    ("CWServ.tdxf10_gg_cwzd", &z_warning),
                    ("CWServ.tdxf10_gg_cwzd", &other_section),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "688004",
                        entry,
                        "default",
                        payload,
                        "2026-12-23T08:30:00.000Z",
                        Some(72),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.profit_forecasts, 1);
        assert_eq!(outcome.profit_forecast_actuals, 1);
        assert_eq!(outcome.finance_diagnoses, 2);

        let code = normalize_code("688004").unwrap();
        let forecasts = store.list_stock_profit_forecasts(&code, 10, 0).unwrap();
        assert_eq!(forecasts.len(), 1);
        assert_eq!(forecasts[0].base_year, "2026");
        assert_eq!(forecasts[0].alignment_flag, Some(0));
        assert_eq!(forecasts[0].eps_year1, Some(1.183));
        assert_eq!(forecasts[0].net_profit_year3, Some(145_129.25));
        assert_eq!(forecasts[0].revenue_year2, Some(18_074_898.75));
        assert_eq!(forecasts[0].institution_count, Some(18));
        assert_eq!(forecasts[0].source, PROFIT_FORECAST_SOURCE);

        let actuals = store
            .list_stock_profit_forecast_actuals(&code, 10, 0)
            .unwrap();
        assert_eq!(actuals.len(), 1);
        assert_eq!(actuals[0].year, "2025");
        assert_eq!(actuals[0].eps_actual, Some(1.05));
        assert_eq!(actuals[0].net_profit_actual, Some(70_000.0));
        assert_eq!(actuals[0].source, PROFIT_FORECAST_ACTUAL_SOURCE);

        let diagnoses = store.list_stock_finance_diagnoses(&code, 10, 0).unwrap();
        assert_eq!(diagnoses.len(), 2);
        let capability = diagnoses.iter().find(|row| row.section == "yynl").unwrap();
        assert_eq!(capability.report_date, "2025-12-31");
        assert_eq!(capability.stock_name.as_deref(), Some("神州数码"));
        assert_eq!(capability.benchmark.as_deref(), Some("软件服务"));
        assert_eq!(capability.rank, Some(12));
        assert_eq!(capability.rank_change, Some(3));
        assert_eq!(capability.grade_code.as_deref(), Some("A"));
        assert_eq!(capability.score, Some(78.0));
        assert_eq!(capability.percentile, Some(85.5));
        assert_eq!(capability.z_value, None);
        assert_eq!(capability.source, "f10.finance_diagnosis:yynl");
        let warning = diagnoses.iter().find(|row| row.section == "zzyj").unwrap();
        assert_eq!(warning.report_date, "2025-12-31");
        assert_eq!(warning.z_value, Some(2.35));
        assert_eq!(warning.source, "f10.finance_diagnosis:zzyj");
    }

    #[test]
    fn projects_governance_violations_guarantees_and_keeps_unknown_sections_raw() {
        let store = projection_store();
        let wgcl = json!({
            "entry": "CWServ.tdxf10_gg_zbyz",
            "request_body": {"Params": ["wgcl", "000034", ""]},
            "result_sets": [{
                "columns": ["T003", "T004", "T007", "T008", "rec_id", "T006", "T009"],
                "rows": [
                    {
                        "T003": "2025-07-03",
                        "T004": "案情进展",
                        "T007": "处罚决定",
                        "T008": "2025-07-10",
                        "rec_id": 1002115,
                        "T006": null,
                        "T009": "立案类型"
                    },
                    {"T003": "2024-01-02", "rec_id": 1002116}
                ]
            }]
        });
        let dbmx = json!({
            "entry": "CWServ.tdxf10_gg_zbyz",
            "request_body": {"Params": ["dbmx", "000034", ""]},
            "result_sets": [{"rows": [{
                "N001": "2025-12-31",
                "N002": "担保方",
                "N003": "被担保方",
                "N004": 1234.5,
                "N005": "人民币",
                "N008": "连带责任",
                "N009": "否",
                "N010": "是",
                "N011": "2025-06-01",
                "N012": "3年",
                "N099": "未文档化字段"
            }]}]
        });
        let gqzr = json!({
            "entry": "CWServ.tdxf10_gg_zbyz",
            "request_body": {"Params": ["gqzr", "000034", ""]},
            "result_sets": [{
                "columns": ["A", "B"],
                "rows": [{"A": "原值1", "B": 2}, {"A": "原值1", "B": 2}]
            }]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for payload in [&wgcl, &wgcl, &dbmx, &gqzr] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "000034",
                        "CWServ.tdxf10_gg_zbyz",
                        "default",
                        payload,
                        "2026-12-23T09:00:00.000Z",
                        Some(81),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.violations, 4);
        assert_eq!(outcome.guarantees, 1);
        assert_eq!(outcome.raw_only_sections, 1);
        // Re-projecting wgcl replaces its variant instead of duplicating it.
        assert_eq!(
            store
                .list_stock_violations("sz000034", 10, 0)
                .unwrap()
                .len(),
            2
        );
        let violations = store.list_stock_violations("sz000034", 10, 0).unwrap();
        let first = violations
            .iter()
            .find(|row| row.detail_id.as_deref() == Some("1002115"))
            .unwrap();
        assert_eq!(first.filing_date.as_deref(), Some("2025-07-03"));
        assert_eq!(first.progress.as_deref(), Some("案情进展"));
        assert_eq!(first.penalty_decision.as_deref(), Some("处罚决定"));
        assert_eq!(first.penalty_published_date.as_deref(), Some("2025-07-10"));
        assert_eq!(first.case_type.as_deref(), Some("立案类型"));
        assert_eq!(first.extension, None);
        assert_eq!(first.source, VIOLATION_SOURCE);
        let guarantees = store.list_stock_guarantees("sz000034", 10, 0).unwrap();
        assert_eq!(guarantees.len(), 1);
        assert_eq!(guarantees[0].report_date.as_deref(), Some("2025-12-31"));
        assert_eq!(guarantees[0].amount, Some(1234.5));
        assert_eq!(guarantees[0].guarantee_type.as_deref(), Some("连带责任"));
        assert_eq!(guarantees[0].completed_text.as_deref(), Some("否"));
        assert_eq!(guarantees[0].related_party_text.as_deref(), Some("是"));
        assert_eq!(guarantees[0].actual_date.as_deref(), Some("2025-06-01"));
        assert_eq!(guarantees[0].term.as_deref(), Some("3年"));
        assert!(guarantees[0].raw_json.contains("N099"));
        let raw = store
            .list_stock_f10_raw_rows(
                "sz000034",
                Some("CWServ.tdxf10_gg_zbyz"),
                Some("gqzr"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw.len(), 2);
        assert_eq!(raw[0].columns_json, r#"["A","B"]"#);
        assert_eq!(raw[0].row_json, r#"{"A":"原值1","B":2}"#);
    }

    #[test]
    fn projects_northbound_bszj_and_keeps_other_sections_raw() {
        let store = projection_store();
        let bszj = json!({
            "entry": "CWServ.tdxf10_gg_zlcc",
            "request_body": {"Params": ["000034", "bszj", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{
                "N001": "2026-03-31",
                "N002": 0.63,
                "N003": 4604186,
                "N004": -1960712,
                "N005": -29.8666,
                "N006": 33.37
            }]}]
        });
        let sdzj = json!({
            "entry": "CWServ.tdxf10_gg_zlcc",
            "request_body": {"Params": ["000034", "sdzj", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{"N001": "2026-03-31", "X": "raw"}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_zlcc",
                    "bszj",
                    &bszj,
                    "2026-12-23T09:10:00.000Z",
                    Some(82),
                )?);
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_zlcc",
                    "sdzj",
                    &sdzj,
                    "2026-12-23T09:10:00.000Z",
                    Some(82),
                )?);
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.northbound_holdings, 1);
        assert_eq!(outcome.raw_only_sections, 1);
        let holdings = store
            .list_stock_northbound_holdings("sz000034", 10, 0)
            .unwrap();
        assert_eq!(holdings.len(), 1);
        assert_eq!(holdings[0].metric_date, "2026-03-31");
        assert_eq!(holdings[0].holding_pct, Some(0.63));
        assert_eq!(holdings[0].holding_shares, Some(4_604_186.0));
        assert_eq!(holdings[0].change_shares, Some(-1_960_712.0));
        assert_eq!(holdings[0].change_pct, Some(-29.8666));
        assert_eq!(holdings[0].close_price, Some(33.37));
        let raw = store
            .list_stock_f10_raw_rows(
                "sz000034",
                Some("CWServ.tdxf10_gg_zlcc"),
                Some("sdzj"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].row_json, r#"{"N001":"2026-03-31","X":"raw"}"#);
    }

    #[test]
    fn projects_allotment_details_dates_and_separates_request_variants() {
        let store = projection_store();
        let dates = json!({
            "entry": "CWServ.tdxf10_gg_fhrz_zfhpmx",
            "request_body": {"Params": ["zfpg_bgq", "000034", ""]},
            "result_sets": [{"rows": [{"rq": "2016-03-01"}, {"rq": "20150101"}]}]
        });
        let first = json!({
            "entry": "CWServ.tdxf10_gg_fhrz_zfhpmx",
            "request_body": {"Params": ["zfpg", "000034", "20250101"]},
            "result_sets": [{"rows": [{
                "rq": "2016-03-01",
                "T004": "获配机构",
                "T007": 1000000,
                "T008": 1200000,
                "T012": 12345678.0,
                "T009": 6,
                "T006": "机构类型",
                "jjrq": "2016-09-01",
                "T002": "股东ID",
                "T003": "详情参数",
                "id": "7"
            }]}]
        });
        let second = json!({
            "entry": "CWServ.tdxf10_gg_fhrz_zfhpmx",
            "request_body": {"Params": ["zfpg", "000034", "20260101"]},
            "result_sets": [{"rows": [{
                "T004": "2026获配机构",
                "T007": 200,
                "T009": 12,
                "T006": "机构类型2",
                "jjrq": "20260701"
            }]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for payload in [&dates, &first, &second] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "000034",
                        "CWServ.tdxf10_gg_fhrz_zfhpmx",
                        "default",
                        payload,
                        "2026-12-23T09:20:00.000Z",
                        Some(83),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.allotment_dates, 2);
        assert_eq!(outcome.allotment_details, 2);
        let dates = store.list_stock_allotment_dates("sz000034", 10, 0).unwrap();
        assert_eq!(dates.len(), 2);
        assert_eq!(dates[0].allotment_date, "2016-03-01");
        assert_eq!(dates[1].allotment_date, "2015-01-01");
        let details = store
            .list_stock_allotment_details("sz000034", 10, 0)
            .unwrap();
        assert_eq!(details.len(), 2);
        let first_detail = details
            .iter()
            .find(|row| row.allotment_date == "2016-03-01")
            .unwrap();
        assert_eq!(first_detail.institution_name.as_deref(), Some("获配机构"));
        assert_eq!(first_detail.shareholder_id.as_deref(), Some("股东ID"));
        assert_eq!(first_detail.detail_param.as_deref(), Some("详情参数"));
        assert_eq!(first_detail.detail_flag.as_deref(), Some("7"));
        assert_eq!(first_detail.allotted_shares, Some(1_000_000.0));
        assert_eq!(first_detail.subscribed_shares, Some(1_200_000.0));
        assert_eq!(first_detail.allotted_amount, Some(12_345_678.0));
        assert_eq!(first_detail.lockup_months, Some(6));
        assert_eq!(first_detail.institution_type.as_deref(), Some("机构类型"));
        assert_eq!(first_detail.unlock_date.as_deref(), Some("2016-09-01"));
        let fallback = details
            .iter()
            .find(|row| row.allotment_date == "2026-01-01")
            .unwrap();
        assert_eq!(fallback.unlock_date.as_deref(), Some("2026-07-01"));
        let raw = store
            .list_stock_f10_raw_rows(
                "sz000034",
                Some("CWServ.tdxf10_gg_fhrz_zfhpmx"),
                Some("zfpg"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw.len(), 2);
        assert_ne!(raw[0].query_key, raw[1].query_key);
    }

    #[test]
    fn projects_company_profile_index_changes_and_raw_only_sections() {
        let store = projection_store();
        let index_changes = json!({
            "entry": "CWServ.tdxf10_gg_gsgk",
            "request_body": {"Params": ["9", "000034", ""]},
            "result_sets": [{"rows": [{
                "N001": "2026-05-01",
                "N002": "调入",
                "N003": "沪深300",
                "N004": 1.2,
                "N005": "2026-06-15",
                "N006": -0.5
            }]}]
        });
        let business = json!({
            "entry": "CWServ.tdxf10_gg_gsgk",
            "request_body": {"Params": ["0", "000034", ""]},
            "result_sets": [{"rows": [{"UNKNOWN": "保留原值"}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_gsgk",
                    "9",
                    &index_changes,
                    "2026-12-23T09:30:00.000Z",
                    Some(84),
                )?);
                total.add(project_f10_payload_in_batch(
                    batch,
                    "000034",
                    "CWServ.tdxf10_gg_gsgk",
                    "0",
                    &business,
                    "2026-12-23T09:30:00.000Z",
                    Some(84),
                )?);
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.index_changes, 1);
        assert_eq!(outcome.raw_only_sections, 1);
        let changes = store.list_stock_index_changes("sz000034", 10, 0).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].announce_date.as_deref(), Some("2026-05-01"));
        assert_eq!(changes[0].direction.as_deref(), Some("调入"));
        assert_eq!(changes[0].index_name.as_deref(), Some("沪深300"));
        assert_eq!(changes[0].announce_day_pct, Some(1.2));
        assert_eq!(changes[0].adjust_date.as_deref(), Some("2026-06-15"));
        assert_eq!(changes[0].adjust_day_pct, Some(-0.5));
        assert_eq!(changes[0].source, INDEX_CHANGE_SOURCE);
        let raw = store
            .list_stock_f10_raw_rows(
                "sz000034",
                Some("CWServ.tdxf10_gg_gsgk"),
                Some("0"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].row_json, r#"{"UNKNOWN":"保留原值"}"#);
    }

    #[test]
    fn rebuild_reprojects_governance_index_and_allotment_documents_idempotently() {
        let store = projection_store();
        for (entry, section, payload) in [
            (
                "CWServ.tdxf10_gg_zbyz",
                "wgcl",
                json!({
                    "entry": "CWServ.tdxf10_gg_zbyz",
                    "request_body": {"Params": ["wgcl", "000034", ""]},
                    "result_sets": [{"rows": [{"T003": "2025-07-03", "rec_id": 1}]}]
                }),
            ),
            (
                "CWServ.tdxf10_gg_gsgk",
                "9",
                json!({
                    "entry": "CWServ.tdxf10_gg_gsgk",
                    "request_body": {"Params": ["9", "000034", ""]},
                    "result_sets": [{"rows": [{"N001": "2026-05-01", "N002": "调入"}]}]
                }),
            ),
            (
                "CWServ.tdxf10_gg_fhrz_zfhpmx",
                "default",
                json!({
                    "entry": "CWServ.tdxf10_gg_fhrz_zfhpmx",
                    "request_body": {"Params": ["zfpg", "000034", "20250101"]},
                    "result_sets": [{"rows": [{"rq": "2025-01-01", "T004": "机构"}]}]
                }),
            ),
        ] {
            store
                .upsert_f10_document(
                    "000034",
                    entry,
                    section,
                    &payload,
                    "2026-12-23T09:40:00.000Z",
                    None,
                )
                .unwrap();
        }
        let first = rebuild_stock_projection(&store, "000034").unwrap();
        let second = rebuild_stock_projection(&store, "000034").unwrap();
        assert_eq!(first.violations, 1);
        assert_eq!(first.index_changes, 1);
        assert_eq!(first.allotment_details, 1);
        assert_eq!(second.violations, 1);
        assert_eq!(second.index_changes, 1);
        assert_eq!(second.allotment_details, 1);
        assert_eq!(second.raw_rows, first.raw_rows);
        assert_eq!(
            store
                .list_stock_violations("sz000034", 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_index_changes("sz000034", 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_allotment_details("sz000034", 10, 0)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn projects_shareholder_rankings_top_circulating_bonds_and_raw_holdings() {
        let store = projection_store();
        let code = "688004";
        let ranking = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "thygdrs", "", "", "1", "1", "20"]},
            "result_sets": [
                {"rows": [
                    {"zqdm": "000001", "zqjc": "平安银行", "sc": 0, "T003": 5450, "T005": -9.1, "N099": "保留"},
                    {"zqdm": "600000", "zqjc": "浦发银行", "sc": 1, "T003": 3000, "T005": 1.2}
                ]},
                {"rows": [{"meta": "第二结果集不投影"}]}
            ]
        });
        let top_circulating = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "ltgd", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{
                "rq": "2026-06-30",
                "T004": 80_088_000,
                "T019": 60_000_000,
                "gd": "未映射股东"
            }]}]
        });
        let bonds = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "sdzqcyr", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{
                "zqcode": "123001",
                "zqname": "转债",
                "T004": 1000,
                "T005": 2.5,
                "rec_id": 88
            }]}]
        });
        let institution_holdings = json!({
            "entry": "CWServ.tdxf10_gg_gdyj_jgcgmx",
            "request_body": {"Params": ["688004", "000", "20260630", "99", "1", "1", "20"]},
            "result_sets": [{"rows": [{"N001": "未映射一", "N002": 12}]}]
        });
        let unknown_section = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "other", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [{"UNKNOWN": "保留原值"}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, section, payload) in [
                    ("CWServ.tdxf10_gg_gdyj", "default", &ranking),
                    ("CWServ.tdxf10_gg_gdyj", "default", &top_circulating),
                    ("CWServ.tdxf10_gg_gdyj", "default", &bonds),
                    (
                        "CWServ.tdxf10_gg_gdyj_jgcgmx",
                        "default",
                        &institution_holdings,
                    ),
                    ("CWServ.tdxf10_gg_gdyj", "default", &unknown_section),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        code,
                        entry,
                        section,
                        payload,
                        "2026-12-24T01:00:00.000Z",
                        Some(90),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.shareholder_rankings, 2);
        assert_eq!(outcome.top_circulating_snapshots, 1);
        assert_eq!(outcome.bond_holders, 1);
        assert_eq!(outcome.raw_only_sections, 2);

        let normalized = normalize_code(code).unwrap();
        let rankings = store
            .list_stock_shareholder_rankings(&normalized, 10, 0)
            .unwrap();
        assert_eq!(rankings.len(), 2);
        assert_eq!(rankings[0].peer_code, "000001");
        assert_eq!(rankings[0].peer_name.as_deref(), Some("平安银行"));
        assert_eq!(rankings[0].market.as_deref(), Some("0"));
        assert_eq!(rankings[0].shareholder_count, Some(5450));
        assert_eq!(rankings[0].change_pct, Some(-9.1));
        assert_eq!(rankings[0].row_order, 0);
        assert_eq!(rankings[0].source, SHAREHOLDER_RANKING_SOURCE);
        assert!(rankings[0].raw_json.contains("N099"));
        assert_eq!(rankings[1].peer_code, "600000");
        assert_eq!(rankings[1].row_order, 1);

        let top = store
            .list_stock_top_circulating_snapshots(&normalized, 10, 0)
            .unwrap();
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].report_date, "2026-06-30");
        assert_eq!(top[0].total_shares, Some(80_088_000.0));
        assert_eq!(top[0].circulating_shares, Some(60_000_000.0));
        assert_eq!(top[0].source, TOP_CIRCULATING_SOURCE);
        assert!(top[0].raw_json.contains("未映射股东"));

        let bonds = store.list_stock_bond_holders(&normalized, 10, 0).unwrap();
        assert_eq!(bonds.len(), 1);
        assert_eq!(bonds[0].row_key, "rec_id:88");
        assert_eq!(bonds[0].bond_code.as_deref(), Some("123001"));
        assert_eq!(bonds[0].bond_name.as_deref(), Some("转债"));
        assert_eq!(bonds[0].holding_count, Some(1000.0));
        assert_eq!(bonds[0].holding_pct, Some(2.5));
        assert_eq!(bonds[0].source, BOND_HOLDER_SOURCE);

        let raw_rankings = store
            .list_stock_f10_raw_rows(
                &normalized,
                Some("CWServ.tdxf10_gg_gdyj"),
                Some("ranking"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw_rankings.len(), 3);
        assert_eq!(raw_rankings[0].source, SHAREHOLDER_RANKING_SOURCE);
        let raw_holdings = store
            .list_stock_f10_raw_rows(
                &normalized,
                Some("CWServ.tdxf10_gg_gdyj_jgcgmx"),
                Some("institution_holdings"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw_holdings.len(), 1);
        assert_eq!(
            raw_holdings[0].source,
            "f10.shareholders:institution_holdings"
        );
        assert!(raw_holdings[0].row_json.contains("未映射一"));

        // Re-projecting the same variant replaces its rows; a different
        // request_body variant stays intact.
        let quick_reproject = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "thygdrs", "", "", "1", "1", "20"]},
            "result_sets": [{"rows": [
                {"zqdm": "000001", "zqjc": "平安银行", "sc": 0, "T003": 5450, "T005": -9.1}
            ]}]
        });
        let other_variant = json!({
            "entry": "CWServ.tdxf10_gg_gdyj",
            "request_body": {"Params": ["688004", "thygdrs", "", "", "2", "1", "20"]},
            "result_sets": [{"rows": [
                {"zqdm": "300750", "zqjc": "宁德时代", "sc": 0, "T003": 1200, "T005": 3.4}
            ]}]
        });
        store
            .write_batch(|batch| {
                project_f10_payload_in_batch(
                    batch,
                    code,
                    "CWServ.tdxf10_gg_gdyj",
                    "default",
                    &quick_reproject,
                    "2026-12-24T01:05:00.000Z",
                    Some(91),
                )?;
                project_f10_payload_in_batch(
                    batch,
                    code,
                    "CWServ.tdxf10_gg_gdyj",
                    "default",
                    &other_variant,
                    "2026-12-24T01:05:00.000Z",
                    Some(91),
                )?;
                Ok(())
            })
            .unwrap();
        let rankings = store
            .list_stock_shareholder_rankings(&normalized, 10, 0)
            .unwrap();
        assert_eq!(rankings.len(), 2);
        let peers: std::collections::BTreeSet<&str> =
            rankings.iter().map(|row| row.peer_code.as_str()).collect();
        assert!(peers.contains("000001"));
        assert!(peers.contains("300750"));
        assert!(!peers.contains("600000"));
    }

    #[test]
    fn projects_overall_rating_and_keeps_unmapped_score_forecast_diagnosis_sections_raw() {
        let store = projection_store();
        let code = "688004";
        let rating = json!({
            "entry": "CWServ.tdxf10_gg_ggzp",
            "request_body": {"Params": ["pf", "688004", "", ""]},
            "result_sets": [{"rows": [
                {
                    "N001": 3.26,
                    "N002": 2,
                    "N003": 40,
                    "N004": 714,
                    "N005": 5523,
                    "N006": 87.09,
                    "N007": "2026-05-28",
                    "N008": 1,
                    "N009": 2.9,
                    "N010": 4.5,
                    "N011": 5,
                    "N012": "行业名",
                    "N018": "股票名",
                    "N099": "未映射"
                },
                {"N001": 9.9, "N002": 1}
            ]}]
        });
        let other_score = json!({
            "entry": "CWServ.tdxf10_gg_ggzp",
            "request_body": {"Params": ["wwdfx", "688004", "", ""]},
            "result_sets": [{"rows": [{"N001": "五维"}]}]
        });
        let unmapped_forecast = json!({
            "entry": "CWServ.tdxf10_gg_ybpj",
            "request_body": {"Params": ["688004", "ylycmx"]},
            "result_sets": [
                {"rows": [{"T001": "明细", "T002": 1}]},
                {"rows": [{"T003": 2}]}
            ]
        });
        let unmapped_sections = [
            (
                "cwzpf_zx",
                json!({"entry": "CWServ.tdxf10_gg_cwzd", "request_body": {"Params": ["cwzpf_zx", "688004", ""]}, "result_sets": [{"rows": [{"N002": "2025-12-31", "N006": 90}]}]}),
            ),
            (
                "cwzpf_ls",
                json!({"entry": "CWServ.tdxf10_gg_cwzd", "request_body": {"Params": ["cwzpf_ls", "688004", ""]}, "result_sets": [{"rows": [{"N002": "2024-12-31", "N006": 80}]}]}),
            ),
            (
                "cwldjfx",
                json!({"entry": "CWServ.tdxf10_gg_cwzd", "request_body": {"Params": ["cwldjfx", "688004", ""]}, "result_sets": [{"rows": [{"N001": "雷达"}]}]}),
            ),
            (
                "ifcwzd",
                json!({"entry": "CWServ.tdxf10_gg_cwzd", "request_body": {"Params": ["ifcwzd", "688004", ""]}, "result_sets": [{"rows": [{"N001": 1}]}]}),
            ),
        ];
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, payload) in [
                    ("CWServ.tdxf10_gg_ggzp", &rating),
                    ("CWServ.tdxf10_gg_ggzp", &other_score),
                    ("CWServ.tdxf10_gg_ybpj", &unmapped_forecast),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        code,
                        entry,
                        "default",
                        payload,
                        "2026-12-24T02:00:00.000Z",
                        Some(92),
                    )?);
                }
                for (_, payload) in &unmapped_sections {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        code,
                        "CWServ.tdxf10_gg_cwzd",
                        "default",
                        payload,
                        "2026-12-24T02:00:00.000Z",
                        Some(92),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.overall_ratings, 1);
        assert_eq!(outcome.raw_only_sections, 1 + 1 + 4);
        assert_eq!(outcome.profit_forecasts, 0);
        assert_eq!(outcome.finance_diagnoses, 0);

        let normalized = normalize_code(code).unwrap();
        let ratings = store
            .list_stock_overall_ratings(&normalized, 10, 0)
            .unwrap();
        assert_eq!(ratings.len(), 1);
        assert_eq!(ratings[0].as_of_date, "2026-05-28");
        assert_eq!(ratings[0].total_score, Some(3.26));
        assert_eq!(ratings[0].industry_rank, Some(2));
        assert_eq!(ratings[0].industry_total, Some(40));
        assert_eq!(ratings[0].market_rank, Some(714));
        assert_eq!(ratings[0].market_total, Some(5523));
        assert_eq!(ratings[0].beat_market_pct, Some(87.09));
        assert_eq!(ratings[0].capital_score, Some(1.0));
        assert_eq!(ratings[0].fundamental_score, Some(2.9));
        assert_eq!(ratings[0].news_score, Some(4.5));
        assert_eq!(ratings[0].theme_score, Some(5.0));
        assert_eq!(ratings[0].industry_name.as_deref(), Some("行业名"));
        assert_eq!(ratings[0].stock_name.as_deref(), Some("股票名"));
        assert_eq!(ratings[0].source, OVERALL_RATING_SOURCE);
        assert!(ratings[0].raw_json.contains("N099"));

        let raw_score = store
            .list_stock_f10_raw_rows(
                &normalized,
                Some("CWServ.tdxf10_gg_ggzp"),
                Some("wwdfx"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw_score.len(), 1);
        assert_eq!(raw_score[0].row_json, r#"{"N001":"五维"}"#);

        let raw_forecast = store
            .list_stock_f10_raw_rows(
                &normalized,
                Some("CWServ.tdxf10_gg_ybpj"),
                Some("ylycmx"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw_forecast.len(), 2);
        assert_eq!(raw_forecast[0].result_set, 0);
        assert_eq!(raw_forecast[1].result_set, 1);
        assert_eq!(raw_forecast[0].source, "f10.profit_forecast:ylycmx");

        for (section, _) in &unmapped_sections {
            let raw = store
                .list_stock_f10_raw_rows(
                    &normalized,
                    Some("CWServ.tdxf10_gg_cwzd"),
                    Some(section),
                    None,
                    10,
                    0,
                )
                .unwrap();
            assert_eq!(raw.len(), 1, "section {section}");
            assert_eq!(raw[0].source, format!("f10.finance_diagnosis:{section}"));
        }
    }

    #[test]
    fn rebuild_reprojects_shareholder_and_score_documents_idempotently() {
        let store = projection_store();
        for (entry, section, payload) in [
            (
                "CWServ.tdxf10_gg_gdyj",
                "default",
                json!({
                    "entry": "CWServ.tdxf10_gg_gdyj",
                    "request_body": {"Params": ["000034", "thygdrs", "", "", "1", "1", "20"]},
                    "result_sets": [{"rows": [{"zqdm": "000001", "zqjc": "平安银行", "T003": 10}]}]
                }),
            ),
            (
                "CWServ.tdxf10_gg_ggzp",
                "default",
                json!({
                    "entry": "CWServ.tdxf10_gg_ggzp",
                    "request_body": {"Params": ["pf", "000034", "", ""]},
                    "result_sets": [{"rows": [{"N001": 3.2, "N007": "2026-05-28"}]}]
                }),
            ),
        ] {
            store
                .upsert_f10_document(
                    "000034",
                    entry,
                    section,
                    &payload,
                    "2026-12-24T03:00:00.000Z",
                    None,
                )
                .unwrap();
        }
        let first = rebuild_stock_projection(&store, "000034").unwrap();
        let second = rebuild_stock_projection(&store, "000034").unwrap();
        assert_eq!(first.shareholder_rankings, 1);
        assert_eq!(first.overall_ratings, 1);
        assert_eq!(second.shareholder_rankings, 1);
        assert_eq!(second.overall_ratings, 1);
        assert_eq!(first.raw_rows, second.raw_rows);
        let normalized = normalize_code("000034").unwrap();
        assert_eq!(
            store
                .list_stock_shareholder_rankings(&normalized, 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_overall_ratings(&normalized, 10, 0)
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn projects_company_news_research_supervision_and_finance_reviews() {
        let store = projection_store();
        let gsyj = json!({
            "entry": "CWServ.tdxf10_gg_gszx",
            "request_body": {"Params": ["000034", "gsyj", "", "0", "1", "20"]},
            "result_sets": [{"rows": [
                {
                    "T004": "买入",
                    "T009": "研究员姓名",
                    "T012": "20260505",
                    "T011": 1629068,
                    "T039": "研报标题",
                    "nflag": "0",
                    "ybdz": "研报地址或附件标识"
                },
                {"T012": "2026-05-06", "T039": "缺详情ID的研报"}
            ]}]
        });
        let jgcs = json!({
            "entry": "CWServ.tdxf10_gg_gszx",
            "request_body": {"Params": ["000034", "jgcs", "", "0", "1", "20"]},
            "result_sets": [{"rows": [{
                "N001": "2026-05-01",
                "N002": "处罚对象",
                "N003": "监管措施",
                "N004": "函件内容",
                "N005": "https://example.test/letter"
            }]}]
        });
        let other = json!({
            "entry": "CWServ.tdxf10_gg_gszx",
            "request_body": {"Params": ["000034", "unknown_section", "", "0", "1", "20"]},
            "result_sets": [{"rows": [{"X": "raw only"}]}]
        });
        let finance_review = json!({
            "entry": "CWServ.tdxf10_gg_cwfx_cbdp",
            "request_body": {"Params": ["000034", "1"]},
            "result_sets": [{"rows": [{
                "bt": "点评标题",
                "jg": "点评机构",
                "rq": "2026-05-05",
                "rec_id": "9001",
                "extra": "未文档化列"
            }]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, payload) in [
                    ("CWServ.tdxf10_gg_gszx", &gsyj),
                    ("CWServ.tdxf10_gg_gszx", &jgcs),
                    ("CWServ.tdxf10_gg_gszx", &other),
                    ("CWServ.tdxf10_gg_cwfx_cbdp", &finance_review),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "000034",
                        entry,
                        "default",
                        payload,
                        "2026-12-24T09:00:00.000Z",
                        Some(91),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.research_reports, 2);
        assert_eq!(outcome.supervision_measures, 1);
        assert_eq!(outcome.finance_reviews, 1);
        assert_eq!(outcome.raw_only_sections, 1);

        let code = normalize_code("000034").unwrap();
        let reports = store.list_stock_research_reports(&code, 10, 0).unwrap();
        assert_eq!(reports.len(), 2);
        let first = reports
            .iter()
            .find(|row| row.detail_id.as_deref() == Some("1629068"))
            .unwrap();
        assert_eq!(first.title.as_deref(), Some("研报标题"));
        assert_eq!(first.rating.as_deref(), Some("买入"));
        assert_eq!(first.analyst.as_deref(), Some("研究员姓名"));
        assert_eq!(first.report_date.as_deref(), Some("2026-05-05"));
        assert_eq!(first.server_flag.as_deref(), Some("0"));
        assert_eq!(first.attachment.as_deref(), Some("研报地址或附件标识"));
        assert_eq!(first.source, "f10.company_news:gsyj");
        let fallback = reports
            .iter()
            .find(|row| row.title.as_deref() == Some("缺详情ID的研报"))
            .unwrap();
        assert_eq!(fallback.detail_id, None);
        assert_eq!(fallback.rating, None);
        assert_eq!(fallback.analyst, None);
        assert_eq!(fallback.row_key, "rs0:r1");

        let measures = store.list_stock_supervision_measures(&code, 10, 0).unwrap();
        assert_eq!(measures.len(), 1);
        assert_eq!(measures[0].publish_date.as_deref(), Some("2026-05-01"));
        assert_eq!(measures[0].target.as_deref(), Some("处罚对象"));
        assert_eq!(measures[0].measure.as_deref(), Some("监管措施"));
        assert_eq!(measures[0].content.as_deref(), Some("函件内容"));
        assert_eq!(
            measures[0].link.as_deref(),
            Some("https://example.test/letter")
        );

        let reviews = store.list_stock_finance_reviews(&code, 10, 0).unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].detail_id.as_deref(), Some("9001"));
        assert_eq!(reviews[0].title.as_deref(), Some("点评标题"));
        assert_eq!(reviews[0].institution.as_deref(), Some("点评机构"));
        assert_eq!(reviews[0].review_date.as_deref(), Some("2026-05-05"));
        assert!(reviews[0].raw_json.contains("未文档化列"));

        let raw_other = store
            .list_stock_f10_raw_rows(
                &code,
                Some("CWServ.tdxf10_gg_gszx"),
                Some("unknown_section"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw_other.len(), 1);
        assert!(raw_other[0].row_json.contains("raw only"));
    }

    #[test]
    fn projects_news_cache_kinds_and_keeps_unknown_kind_raw() {
        let store = projection_store();
        let gg = json!({
            "entry": "CWSearch.tzx_rcache",
            "request_body": {"action": "get", "key": "gg:0_000034", "bin": "1", "qsid": "tdx"},
            "result_sets": [{"rows": [{
                "issue_date": "2026-05-26 00:00:00",
                "title": "公告标题",
                "tableid": "tb_gg_abg",
                "rec_id": "1225329064",
                "typecode": "0117",
                "typename": "公告类型",
                "url": "http://data.tdx.com.cn/tdxfiles/pdf_abg_sz/202605/1225329064.pdf",
                "redistime": "2026-05-25 18:27:27",
                "source": "交易所"
            }]}]
        });
        let xw = json!({
            "entry": "CWSearch.tzx_rcache",
            "request_body": {"action": "get", "key": "xw:0_000034", "bin": "1", "qsid": "tdx"},
            "result_sets": [{"rows": [{
                "issue_date": "2026-05-26 00:00:00",
                "title": "新闻标题",
                "tableid": "tb_xw",
                "rec_id": "1225329065",
                "redistime": "2026-05-25 18:00:00",
                "source": "通达信",
                "relatecolumn": "000034",
                "url": "not documented for xw"
            }]}]
        });
        let ly = json!({
            "entry": "CWSearch.tzx_rcache",
            "request_body": {"action": "get", "key": "ly:0_000034", "bin": "1", "qsid": "tdx"},
            "result_sets": [{"rows": [{
                "title": "路演标题",
                "roadshow_type": "业绩说明会",
                "start_date": "2026-05-26",
                "start_time": "15:00",
                "end_time": "16:00",
                "summary": "路演摘要",
                "url": "http://example.test/live"
            }]}]
        });
        let unknown = json!({
            "entry": "CWSearch.tzx_rcache",
            "request_body": {"action": "get", "key": "zz:0_000034", "bin": "1", "qsid": "tdx"},
            "result_sets": [{"rows": [{"title": "未知类型", "rec_id": "1"}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for payload in [&gg, &xw, &ly, &unknown] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "000034",
                        "CWSearch.tzx_rcache",
                        "default",
                        payload,
                        "2026-12-24T10:00:00.000Z",
                        Some(92),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.news_cache_items, 3);
        assert_eq!(outcome.raw_only_sections, 1);

        let code = normalize_code("000034").unwrap();
        let notices = store
            .list_stock_news_cache(&code, Some("gg"), None, None, 10, 0)
            .unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].rec_id.as_deref(), Some("1225329064"));
        assert_eq!(notices[0].title.as_deref(), Some("公告标题"));
        assert_eq!(
            notices[0].issue_date.as_deref(),
            Some("2026-05-26 00:00:00")
        );
        assert_eq!(notices[0].redistime.as_deref(), Some("2026-05-25 18:27:27"));
        assert_eq!(notices[0].tableid.as_deref(), Some("tb_gg_abg"));
        assert_eq!(notices[0].typecode.as_deref(), Some("0117"));
        assert_eq!(notices[0].typename.as_deref(), Some("公告类型"));
        assert_eq!(
            notices[0].url.as_deref(),
            Some("http://data.tdx.com.cn/tdxfiles/pdf_abg_sz/202605/1225329064.pdf")
        );
        assert_eq!(notices[0].source_name.as_deref(), Some("交易所"));
        assert_eq!(notices[0].source, "f10.cache_list:gg");

        let news = store
            .list_stock_news_cache(&code, Some("xw"), None, None, 10, 0)
            .unwrap();
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].rec_id.as_deref(), Some("1225329065"));
        assert_eq!(news[0].relatecolumn.as_deref(), Some("000034"));
        assert_eq!(news[0].source_name.as_deref(), Some("通达信"));
        assert_eq!(news[0].url, None, "xw has no documented url column");
        assert_eq!(news[0].typecode, None);

        let roadshows = store
            .list_stock_news_cache(&code, Some("ly"), None, None, 10, 0)
            .unwrap();
        assert_eq!(roadshows.len(), 1);
        assert_eq!(roadshows[0].title.as_deref(), Some("路演标题"));
        assert_eq!(roadshows[0].roadshow_type.as_deref(), Some("业绩说明会"));
        assert_eq!(roadshows[0].start_date.as_deref(), Some("2026-05-26"));
        assert_eq!(roadshows[0].start_time.as_deref(), Some("15:00"));
        assert_eq!(roadshows[0].end_time.as_deref(), Some("16:00"));
        assert_eq!(roadshows[0].summary.as_deref(), Some("路演摘要"));
        assert_eq!(
            roadshows[0].url.as_deref(),
            Some("http://example.test/live")
        );
        assert_eq!(roadshows[0].rec_id, None);
        assert_eq!(roadshows[0].source_name, None);

        let filtered = store
            .list_stock_news_cache(&code, None, Some("2026-05-26"), Some("2026-05-26"), 10, 0)
            .unwrap();
        assert_eq!(filtered.len(), 3);

        let unknown_raw = store
            .list_stock_f10_raw_rows(&code, Some("CWSearch.tzx_rcache"), Some("zz"), None, 10, 0)
            .unwrap();
        assert_eq!(unknown_raw.len(), 1);
    }

    #[test]
    fn keeps_digest_rows_raw_and_projects_detail_bodies() {
        let store = projection_store();
        let tips = json!({
            "entry": "CWServ.tdxf10_gg_zxts",
            "request_body": {"Params": ["688004", "zxts", ""]},
            "result_sets": [{"rows": [{"gsdw": "未文档化结构"}]}]
        });
        let events = json!({
            "entry": "CWServ.tdxf10_gg_zxts",
            "request_body": {"Params": ["688004", "gsds", ""]},
            "result_sets": [{"rows": [{"anything": "raw event"}]}]
        });
        let interaction = json!({
            "entry": "CWServ.tdxf10_gg_zxtstzzhd",
            "request_body": {"Params": ["688004", "1", "1", "20"]},
            "result_sets": [{"rows": [{"question": "raw interaction"}]}]
        });
        let detail = json!({
            "entry": "CWServ.tdxf10_gg_idreq",
            "request_body": {"Params": ["cwfx", "9001"]},
            "result_sets": [{"rows": [{"Title": "标题 / 栏目名", "Txt": "详情正文"}]}]
        });
        let empty_detail = json!({
            "entry": "CWServ.tdxf10_gg_idreq",
            "request_body": {"Params": ["sjqd", "9002"]},
            "result_sets": [{"rows": [{"Other": "no documented field"}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                let mut total = StockProjectionOutcome::default();
                for (entry, payload) in [
                    ("CWServ.tdxf10_gg_zxts", &tips),
                    ("CWServ.tdxf10_gg_zxts", &events),
                    ("CWServ.tdxf10_gg_zxtstzzhd", &interaction),
                    ("CWServ.tdxf10_gg_idreq", &detail),
                    ("CWServ.tdxf10_gg_idreq", &empty_detail),
                ] {
                    total.add(project_f10_payload_in_batch(
                        batch,
                        "688004",
                        entry,
                        "default",
                        payload,
                        "2026-12-24T11:00:00.000Z",
                        Some(93),
                    )?);
                }
                Ok(total)
            })
            .unwrap();
        assert_eq!(outcome.detail_bodies, 1);
        assert_eq!(outcome.raw_only_sections, 3);
        assert_eq!(outcome.raw_rows, 5);

        let code = normalize_code("688004").unwrap();
        let digest = store.list_stock_digest_rows(&code, None, 20, 0).unwrap();
        assert_eq!(digest.len(), 3);
        let sections: Vec<&str> = digest.iter().map(|row| row.section.as_str()).collect();
        assert!(sections.contains(&"tips"));
        assert!(sections.contains(&"events"));
        assert!(sections.contains(&"interaction"));
        let tips_rows = store
            .list_stock_digest_rows(&code, Some("tips"), 20, 0)
            .unwrap();
        assert_eq!(tips_rows.len(), 1);
        assert!(tips_rows[0].row_json.contains("未文档化结构"));
        assert_eq!(tips_rows[0].source, "f10.digest:tips");

        let body = store
            .get_stock_detail_body("cwfx", "9001")
            .unwrap()
            .expect("detail body");
        assert_eq!(body.title.as_deref(), Some("标题 / 栏目名"));
        assert_eq!(body.content.as_deref(), Some("详情正文"));
        assert_eq!(body.source, "f10.detail:cwfx");
        assert!(body.content_hash.is_some());
        assert!(store
            .get_stock_detail_body("sjqd", "9002")
            .unwrap()
            .is_none());
        let raw_detail = store
            .list_stock_f10_raw_rows(
                &code,
                Some("CWServ.tdxf10_gg_idreq"),
                Some("sjqd"),
                None,
                10,
                0,
            )
            .unwrap();
        assert_eq!(raw_detail.len(), 1);

        // Re-projecting the same detail request replaces the variant instead of duplicating it.
        store
            .write_batch(|batch| {
                project_f10_payload_in_batch(
                    batch,
                    "688004",
                    "CWServ.tdxf10_gg_idreq",
                    "default",
                    &detail,
                    "2026-12-24T11:05:00.000Z",
                    Some(94),
                )
                .map(|_| ())
            })
            .unwrap();
        assert_eq!(
            store
                .list_stock_detail_bodies(Some("cwfx"), Some("9001"), 10, 0)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn numeric_detail_placeholder_stays_raw_only() {
        let store = projection_store();
        let payload = json!({
            "entry": "CWServ.tdxf10_gg_idreq",
            "error_code": 0,
            "request_body": {"Params": ["xw", "9003"]},
            "result_sets": [{"columns": ["0"], "rows": [{"0": 0}]}]
        });
        let outcome = store
            .write_batch(|batch| {
                project_f10_payload_in_batch(
                    batch,
                    "",
                    "CWServ.tdxf10_gg_idreq",
                    "default",
                    &payload,
                    "2026-12-24T12:00:00.000Z",
                    Some(95),
                )
            })
            .unwrap();
        assert_eq!(outcome.detail_bodies, 0);
        assert_eq!(outcome.raw_rows, 1);
        assert!(store.get_stock_detail_body("xw", "9003").unwrap().is_none());
        let raw = store
            .list_stock_f10_raw_rows("", Some("CWServ.tdxf10_gg_idreq"), Some("xw"), None, 10, 0)
            .unwrap();
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].row_json, r#"{"0":0}"#);
    }

    #[test]
    fn rebuild_reprojects_company_news_cache_and_detail_documents_idempotently() {
        let store = projection_store();
        for (entry, section, payload) in [
            (
                "CWServ.tdxf10_gg_gszx",
                "gsyj",
                json!({
                    "entry": "CWServ.tdxf10_gg_gszx",
                    "request_body": {"Params": ["000034", "gsyj", "", "0", "1", "20"]},
                    "result_sets": [{"rows": [{"T039": "研报标题", "T011": "1629068"}]}]
                }),
            ),
            (
                "CWServ.tdxf10_gg_cwfx_cbdp",
                "finance_review",
                json!({
                    "entry": "CWServ.tdxf10_gg_cwfx_cbdp",
                    "request_body": {"Params": ["000034", "1"]},
                    "result_sets": [{"rows": [{"bt": "点评", "rec_id": "9001"}]}]
                }),
            ),
            (
                "CWSearch.tzx_rcache",
                "gg",
                json!({
                    "entry": "CWSearch.tzx_rcache",
                    "request_body": {"action": "get", "key": "gg:0_000034", "bin": "1", "qsid": "tdx"},
                    "result_sets": [{"rows": [{"title": "公告", "rec_id": "1225329064"}]}]
                }),
            ),
            (
                "CWServ.tdxf10_gg_zxts",
                "events",
                json!({
                    "entry": "CWServ.tdxf10_gg_zxts",
                    "request_body": {"Params": ["000034", "gsds", ""]},
                    "result_sets": [{"rows": [{"any": "raw"}]}]
                }),
            ),
            (
                "CWServ.tdxf10_gg_idreq",
                "cwfx",
                json!({
                    "entry": "CWServ.tdxf10_gg_idreq",
                    "request_body": {"Params": ["cwfx", "9001"]},
                    "result_sets": [{"rows": [{"Title": "标题", "Txt": "正文"}]}]
                }),
            ),
        ] {
            store
                .upsert_f10_document(
                    "000034",
                    entry,
                    section,
                    &payload,
                    "2026-12-24T12:00:00.000Z",
                    None,
                )
                .unwrap();
        }
        let first = rebuild_stock_projection(&store, "000034").unwrap();
        let second = rebuild_stock_projection(&store, "000034").unwrap();
        assert_eq!(first.research_reports, 1);
        assert_eq!(first.finance_reviews, 1);
        assert_eq!(first.news_cache_items, 1);
        assert_eq!(first.detail_bodies, 1);
        assert_eq!(second.research_reports, 1);
        assert_eq!(second.finance_reviews, 1);
        assert_eq!(second.news_cache_items, 1);
        assert_eq!(second.detail_bodies, 1);
        assert_eq!(first.raw_rows, second.raw_rows);
        let code = normalize_code("000034").unwrap();
        assert_eq!(
            store
                .list_stock_research_reports(&code, 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_finance_reviews(&code, 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_news_cache(&code, Some("gg"), None, None, 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_digest_rows(&code, Some("events"), 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            store
                .list_stock_detail_bodies(Some("cwfx"), Some("9001"), 10, 0)
                .unwrap()
                .len(),
            1
        );
    }
}
