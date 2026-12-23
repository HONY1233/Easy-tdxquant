//! Normalized stock-data projections rebuilt from stored raw F10 documents and
//! corporate finance snapshots. Raw payloads remain the source of truth; this
//! module only writes provenance-carrying rows when a known field mapping is
//! available. Unknown fields stay NULL and are never guessed.

use std::collections::BTreeSet;

use etdx::f10::fields::{describe_projected_field, FieldContext, FieldMetadata};
use etdx::f10::EntryName;
use etdx_store::{
    Batch, FinancialSnapshotRow, StockBusinessCompositionRow, StockBuybackRow,
    StockCapitalChangeRow, StockDividendRow, StockFinancialMetricRow, StockFinancialPeriodRow,
    StockFinancialStatementRow, StockProfileRow, StockRestrictedDetailRow,
    StockRestrictedListingRow, StockShareCapitalRow, StockShareholderCountRow,
    StockValuationSnapshotRow, Store, StoreError,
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
pub const DIVIDEND_SOURCE: &str = "f10.dividends:fh";
pub const BUSINESS_COMPOSITION_SOURCE: &str = "f10.business_composition:zygc";
pub const CAPITAL_CHANGE_SOURCE: &str = "f10.capital_structure:changes";
pub const BUYBACK_SOURCE: &str = "f10.capital_structure:buyback";
pub const RESTRICTED_LISTING_SOURCE: &str = "f10.capital_structure:restricted";
pub const RESTRICTED_DETAIL_SOURCE: &str = "f10.capital_structure:restricted_detail";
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
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<StockProjectionOutcome, StoreError> {
    let mut outcome = StockProjectionOutcome::default();
    let action = request_param(payload, 1).unwrap_or(section);
    if !matches!(action, "gdrs" | "count") {
        return Ok(outcome);
    }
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
    let mut outcome = StockProjectionOutcome::default();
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
                batch, &code, section, payload, fetched_at, run_id,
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
        "CWServ.tdxf10_gg_gsgk" => {
            let effective_section = if section == "default" {
                request_param(payload, 0).unwrap_or(section)
            } else {
                section
            };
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
            }
        }
        _ => {}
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
            "request_body": {"Params": ["688004", "kggd"]},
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
}
