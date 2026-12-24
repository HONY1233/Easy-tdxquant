//! Sector Center data sources, parsing, pacing and collection helpers.
//!
//! This module owns the pure data-source contracts used by the console's
//! Sector Center collection tasks:
//!
//! * frozen trade-date acceptance rules (F10 `N001`, Eastmoney/KPH response
//!   dates, `money_flow.daily` dates) that never substitute the request or
//!   collection date;
//! * projections for TDX F10 `board_flow` / `board_trading`, Eastmoney sector
//!   ranking/fund-flow/daily K-line, Kaipanhong ranking/members and
//!   `money_flow.daily` member flows;
//! * the shared [`gate::SectorRateGate`] and the independent
//!   [`gate::F10HistoryLimiter`] (serial, >=300ms, configurable daily cap);
//! * a small TTL + single-flight [`cache::SectorTtlCache`].
//!
//! Parsers are pure functions over already-fetched JSON; they never perform
//! network work and never fabricate missing rows, units or trade dates.

pub mod cache;
pub mod client;
pub mod gate;
pub mod parse;

pub use cache::{
    SectorCacheLookup, SectorCacheStats, SectorTtlCache, SECTOR_CACHE_TTL,
    SECTOR_STOCK_BELONGS_CACHE_TTL,
};
pub use client::{
    f10_board_flow_value, f10_board_trading_value, fetch_f10_board_flow, fetch_f10_board_trading,
    fetch_member_money_flow_payload,
};
pub use gate::{
    F10HistoryDiagnostics, F10HistoryLimiter, F10HistoryPolicy, GateClock, ManualGateClock,
    SectorGateDiagnostics, SectorRateGate, SectorRatePolicy, SystemGateClock,
    F10_HISTORY_DEFAULT_DAILY_CALL_LIMIT, F10_HISTORY_MIN_INTERVAL_MS,
};
pub use parse::{
    parse_em_sector_flow, parse_em_sector_kline, parse_em_sector_stocks, parse_em_sectors,
    parse_f10_board_flow, parse_f10_board_trading, parse_kph_sector_ranking,
    parse_kph_sector_stocks, parse_money_flow_daily,
};

use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, Utc};
use serde_json::Value;

/// F10 `market_report` argument for `board_trading`.
pub const F10_BOARD_TRADING_ARG: &str = "004";
/// Default F10 `market_report` argument for `board_flow`.
pub const F10_BOARD_FLOW_DEFAULT_ARG: &str = "001_1";

pub const SECTOR_SOURCE_F10: &str = "f10";
pub const SECTOR_SOURCE_EM: &str = "em";
pub const SECTOR_SOURCE_KPH: &str = "kph";
pub const SECTOR_SOURCE_MONEY_FLOW: &str = "money_flow.daily";

/// Default per-run sector ceiling (mirrors `sector.max_sectors_per_run`).
pub const SECTOR_DEFAULT_MAX_SECTORS_PER_RUN: usize = 20;
/// Maximum explicit codes accepted by a member-flow task.
pub const SECTOR_MAX_MEMBER_FLOW_CODES: usize = 20;
/// Maximum `(sector_id, stock_code)` flow pairs written by one member-flow run.
pub const SECTOR_MAX_MEMBER_FLOW_PAIRS: usize = 200;
/// Maximum explicit stock codes accepted by snapshot/flow tasks.
pub const SECTOR_MAX_CODES: usize = 200;

/// TTL for optional sector refresh cache entries.
pub const SECTOR_CACHE_DEFAULT_TTL: Duration = Duration::from_secs(60);
/// TTL for the local `stock_belongs` lookup cache.
pub const SECTOR_STOCK_BELONGS_TTL: Duration = Duration::from_secs(300);

// ---------------------------------------------------------------------------
// Identifiers and dates
// ---------------------------------------------------------------------------

/// Validate and split `"{namespace}:{code}"`. Only documented namespaces are
/// accepted; `cninfo` stays unverified and is not produced by this module.
pub fn parse_sector_id(raw: &str) -> Option<(&str, &str)> {
    let raw = raw.trim();
    let (namespace, code) = raw.split_once(':')?;
    if !(2..=16).contains(&namespace.len())
        || !namespace
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    if !matches!(namespace, "tdx" | "em" | "kph") {
        return None;
    }
    if code.is_empty()
        || code.len() > 64
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    {
        return None;
    }
    Some((namespace, code))
}

pub fn make_sector_id(namespace: &str, code: &str) -> Option<String> {
    let code = code.trim();
    let candidate = format!("{namespace}:{code}");
    parse_sector_id(&candidate)?;
    Some(candidate)
}

pub fn sector_namespace(sector_id: &str) -> Option<&str> {
    parse_sector_id(sector_id).map(|(namespace, _)| namespace)
}

pub fn sector_code(sector_id: &str) -> Option<&str> {
    parse_sector_id(sector_id).map(|(_, code)| code)
}

/// Normalize a stock code to six digits, stripping an optional `sh`/`sz`/`bj`
/// prefix or suffix. Returns `None` for anything else.
pub fn normalize_stock_digits(raw: &str) -> Option<String> {
    let mut value = raw.trim().to_ascii_lowercase();
    if let Some(rest) = value
        .strip_prefix("sh")
        .or_else(|| value.strip_prefix("sz"))
        .or_else(|| value.strip_prefix("bj"))
    {
        value = rest.to_owned();
    } else if let Some((code, market)) = value.rsplit_once('.') {
        if matches!(market, "sh" | "sz" | "bj") {
            value = code.to_owned();
        }
    }
    if value.len() != 6 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(value)
}

/// Exchange inferred from a six-digit stock code.
pub fn exchange_for_stock(code: &str) -> Option<&'static str> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if code.starts_with("920") || code.starts_with('4') || code.starts_with('8') {
        return Some("bj");
    }
    match code.as_bytes().first().copied()? {
        b'6' | b'5' | b'9' => Some("sh"),
        b'0' | b'2' | b'3' | b'1' => Some("sz"),
        _ => None,
    }
}

/// Current Shanghai calendar date (`YYYY-MM-DD`).
pub fn shanghai_today() -> String {
    shanghai_today_date().format("%Y-%m-%d").to_string()
}

pub fn shanghai_today_date() -> NaiveDate {
    // UTC+8 is always representable; fall back to UTC only if the clock cannot
    // be expressed, never panicking on startup.
    match FixedOffset::east_opt(8 * 3600) {
        Some(offset) => Utc::now().with_timezone(&offset).date_naive(),
        None => Utc::now().date_naive(),
    }
}

/// Parse `YYYYMMDD` or `YYYY-MM-DD` into a valid calendar date. Does not judge
/// weekends or holidays; F10 `N001` is authoritative for its own window.
pub fn parse_calendar_date(text: &str) -> Option<NaiveDate> {
    let text = text.trim();
    let compact = if text.len() == 8 && text.bytes().all(|byte| byte.is_ascii_digit()) {
        Some(text)
    } else {
        None
    };
    if let Some(compact) = compact {
        return NaiveDate::parse_from_str(compact, "%Y%m%d").ok();
    }
    if text.len() == 10 {
        return NaiveDate::parse_from_str(text, "%Y-%m-%d").ok();
    }
    None
}

/// Extract a valid `YYYY-MM-DD` date from a JSON scalar (string or integer).
pub fn trade_date_from_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            parse_calendar_date(text).map(|date| date.format("%Y-%m-%d").to_string())
        }
        Value::Number(number) => {
            let text = number.as_i64()?.to_string();
            parse_calendar_date(&text).map(|date| date.format("%Y-%m-%d").to_string())
        }
        _ => None,
    }
}

/// Frozen upstream trade-date rule: a valid calendar date that is not later
/// than Shanghai today. Weekends and holidays are accepted when upstream says
/// they are the trade date.
pub fn accept_upstream_trade_date(value: &Value) -> Option<String> {
    let value = match value {
        Value::Number(number) => {
            let text = number.as_i64()?.to_string();
            parse_calendar_date(&text)?
        }
        Value::String(text) => {
            // F10 sometimes returns "YYYY-MM-DD" or a compact integer string.
            parse_calendar_date(text)?
        }
        _ => return None,
    };
    if value > shanghai_today_date() {
        return None;
    }
    Some(value.format("%Y-%m-%d").to_string())
}

/// True when the string is a valid `YYYY-MM-DD` date not after Shanghai today.
pub fn valid_past_or_today_date(text: &str) -> bool {
    parse_calendar_date(text).is_some_and(|date| date <= shanghai_today_date())
}

// ---------------------------------------------------------------------------
// Parsed row records
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct SectorCatalogRecord {
    pub sector_id: String,
    pub source: String,
    pub sector_code: String,
    pub sector_name: String,
    pub category: String,
    pub level: Option<i64>,
    pub parent_id: Option<String>,
    pub member_count: Option<i64>,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectorMemberRecord {
    pub sector_id: String,
    pub stock_code: String,
    pub stock_name: Option<String>,
    pub exchange: Option<String>,
    pub weight: Option<f64>,
    pub in_date: Option<String>,
    pub source: String,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectorSnapshotRecord {
    pub sector_id: String,
    pub trade_date: String,
    pub source: String,
    pub index_value: Option<f64>,
    pub change_pct: Option<f64>,
    pub change_pct_unit: String,
    pub turnover_amount: Option<f64>,
    pub amount_unit: String,
    pub turnover_rate: Option<f64>,
    pub amplitude: Option<f64>,
    pub up_count: Option<i64>,
    pub down_count: Option<i64>,
    pub member_count: Option<i64>,
    pub lead_stock_code: Option<String>,
    pub lead_stock_name: Option<String>,
    pub lead_stock_change_pct: Option<f64>,
    pub raw_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectorFlowRecord {
    pub sector_id: String,
    pub trade_date: String,
    pub source: String,
    pub stock_code: String,
    pub main_net: Option<f64>,
    pub main_net_ratio: Option<f64>,
    pub super_large_net: Option<f64>,
    pub large_net: Option<f64>,
    pub medium_net: Option<f64>,
    pub small_net: Option<f64>,
    pub main_buy_net: Option<f64>,
    pub amount_unit: String,
    pub ratio_unit: String,
    pub extra_json: Option<String>,
    pub raw_json: Option<String>,
}

/// Result of projecting one upstream payload. Empty rows are valid when the
/// upstream had no usable rows; `skipped_reason` is set only for structural
/// problems that callers should audit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedSectorData {
    pub catalog_rows: Vec<SectorCatalogRecord>,
    pub member_rows: Vec<SectorMemberRecord>,
    pub snapshot_rows: Vec<SectorSnapshotRecord>,
    pub flow_rows: Vec<SectorFlowRecord>,
    pub warnings: Vec<String>,
    pub skipped_reason: Option<String>,
}

impl ParsedSectorData {
    pub fn is_empty(&self) -> bool {
        self.catalog_rows.is_empty()
            && self.member_rows.is_empty()
            && self.snapshot_rows.is_empty()
            && self.flow_rows.is_empty()
    }

    pub fn typed_rows(&self) -> usize {
        self.catalog_rows.len()
            + self.member_rows.len()
            + self.snapshot_rows.len()
            + self.flow_rows.len()
    }
}

// ---------------------------------------------------------------------------
// Task validation shared by API create/update and execution
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorKind {
    Catalog,
    Members,
    Snapshot,
    Flow,
    MemberFlow,
}

impl SectorKind {
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().trim_start_matches("sector.");
        match value {
            "catalog" => Some(Self::Catalog),
            "members" => Some(Self::Members),
            "snapshot" => Some(Self::Snapshot),
            "flow" => Some(Self::Flow),
            "member_flow" => Some(Self::MemberFlow),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Catalog => "catalog",
            Self::Members => "members",
            Self::Snapshot => "snapshot",
            Self::Flow => "flow",
            Self::MemberFlow => "member_flow",
        }
    }

    pub const fn dataset(self) -> &'static str {
        match self {
            Self::Catalog => "sector.catalog",
            Self::Members => "sector.members",
            Self::Snapshot => "sector.snapshot",
            Self::Flow => "sector.flow",
            Self::MemberFlow => "sector.member_flow",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectorValidationError {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
}

impl SectorValidationError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
        }
    }

    fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl std::fmt::Display for SectorValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

/// Default upstream source for a `(kind, namespace)` pair.
pub fn default_sector_source(kind: SectorKind, namespace: &str) -> Option<&'static str> {
    match (kind, namespace) {
        (SectorKind::Catalog, "em") => Some(SECTOR_SOURCE_EM),
        (SectorKind::Catalog, "kph") => Some(SECTOR_SOURCE_KPH),
        (SectorKind::Catalog, "tdx") => Some("tdx"),
        (SectorKind::Snapshot | SectorKind::Flow, "tdx") => Some(SECTOR_SOURCE_F10),
        (SectorKind::Snapshot | SectorKind::Flow, "em") => Some(SECTOR_SOURCE_EM),
        (SectorKind::Snapshot | SectorKind::Flow, "kph") => Some(SECTOR_SOURCE_KPH),
        (SectorKind::Members, "tdx") => Some("tdx"),
        (SectorKind::Members, "em") => Some(SECTOR_SOURCE_EM),
        (SectorKind::Members, "kph") => Some(SECTOR_SOURCE_KPH),
        (SectorKind::MemberFlow, _) => Some(SECTOR_SOURCE_MONEY_FLOW),
        _ => None,
    }
}

/// Allowed upstream sources for a `(kind, namespace)` pair.
pub fn allowed_sector_sources(kind: SectorKind, namespace: &str) -> &'static [&'static str] {
    match (kind, namespace) {
        (SectorKind::Catalog, "em") => &[SECTOR_SOURCE_EM],
        (SectorKind::Catalog, "kph") => &[SECTOR_SOURCE_KPH],
        (SectorKind::Catalog, "tdx") => &["tdx"],
        (SectorKind::Snapshot | SectorKind::Flow, "tdx") => &[SECTOR_SOURCE_F10],
        (SectorKind::Snapshot | SectorKind::Flow, "em") => &[SECTOR_SOURCE_EM],
        (SectorKind::Snapshot | SectorKind::Flow, "kph") => &[SECTOR_SOURCE_KPH],
        (SectorKind::Members, "tdx") => &["tdx"],
        (SectorKind::Members, "em") => &[SECTOR_SOURCE_EM],
        (SectorKind::Members, "kph") => &[SECTOR_SOURCE_KPH],
        (SectorKind::MemberFlow, _) => &[SECTOR_SOURCE_MONEY_FLOW],
        _ => &[],
    }
}

/// Validate a sector task's fields. Shared by API create/update and the
/// collection executor so a tampered task is rejected before any request.
pub fn validate_sector_task_fields(
    dataset: &str,
    method: &str,
    params: &Value,
    concurrency: i64,
    mode: &str,
) -> Result<(), Vec<SectorValidationError>> {
    let mut errors = Vec::new();
    let kind = SectorKind::parse(dataset).or_else(|| SectorKind::parse(method));
    let Some(kind) = kind else {
        errors.push(SectorValidationError::new(
            "sector_kind_invalid",
            format!("unknown sector dataset or method: {dataset} / {method}"),
        ));
        return Err(errors);
    };
    if concurrency != 1 {
        errors.push(SectorValidationError::new(
            "sector_concurrency_invalid",
            "sector tasks require concurrency=1",
        ));
    }
    let Some(map) = params.as_object() else {
        errors.push(SectorValidationError::new(
            "invalid_request",
            "sector task params must be an object",
        ));
        return Err(errors);
    };
    let allowed: &[&str] = match kind {
        SectorKind::Catalog => &[
            "source",
            "categories",
            "sector_ids",
            "codes",
            "date",
            "from",
            "to",
            "sector_type",
            "zs_type",
        ],
        SectorKind::Members => &[
            "source",
            "sector_ids",
            "date",
            "from",
            "to",
            "sector_type",
            "zs_type",
        ],
        SectorKind::Snapshot => &[
            "source",
            "sector_ids",
            "codes",
            "date",
            "from",
            "to",
            "sector_type",
            "zs_type",
        ],
        SectorKind::Flow => &[
            "source",
            "sector_ids",
            "codes",
            "date",
            "from",
            "to",
            "arg",
            "sector_type",
            "zs_type",
        ],
        SectorKind::MemberFlow => &["source", "codes", "sector_ids", "date", "from", "to"],
    };
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            errors.push(SectorValidationError::new(
                "sector_params_invalid",
                format!("unknown sector task parameter: {key}"),
            ));
        }
    }

    let source_value = map.get("source").and_then(Value::as_str).map(str::trim);
    let source = source_value.filter(|value| !value.is_empty());
    let sectors = map
        .get("sector_ids")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let codes_raw = map
        .get("codes")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();

    if sectors.len() > SECTOR_DEFAULT_MAX_SECTORS_PER_RUN.max(20) {
        errors.push(SectorValidationError::new("sector_limit_exceeded", {
            let limit = SECTOR_DEFAULT_MAX_SECTORS_PER_RUN.max(20);
            format!("at most {limit} sector_ids per task")
        }));
    }
    for raw in &sectors {
        if parse_sector_id(raw).is_none() {
            errors.push(SectorValidationError::new(
                "invalid_sector_id",
                format!("invalid sector_id: {raw}"),
            ));
        }
    }

    match kind {
        SectorKind::Catalog => {
            if source == Some(SECTOR_SOURCE_F10) {
                errors.push(
                    SectorValidationError::new(
                        "sector_catalog_f10_unsupported",
                        "F10 has no full catalog interface",
                    )
                    .with_hint("use em/kph catalog or explicit sector_ids on snapshot/flow tasks"),
                );
            }
            if let Some(source) = source {
                for raw in &sectors {
                    if let Some((namespace, _)) = parse_sector_id(raw) {
                        if !allowed_sector_sources(kind, namespace).contains(&source) {
                            errors.push(SectorValidationError::new(
                                "sector_source_mismatch",
                                format!(
                                    "catalog source {source} is not valid for namespace {namespace}"
                                ),
                            ));
                        }
                    }
                }
                if source == "tdx" {
                    let categories = map
                        .get("categories")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len);
                    if categories == 0 {
                        errors.push(SectorValidationError::new(
                            "sector_categories_required",
                            "tdx catalog requires non-empty categories",
                        ));
                    }
                }
                if source == SECTOR_SOURCE_EM {
                    let has_type = map
                        .get("sector_type")
                        .and_then(Value::as_str)
                        .is_some_and(|value| !value.trim().is_empty());
                    if !has_type {
                        errors.push(SectorValidationError::new(
                            "sector_type_required",
                            "em_sectors catalog requires sector_type (industry/concept/region)",
                        ));
                    }
                }
            }
        }
        SectorKind::Members => {
            if sectors.is_empty() {
                errors.push(SectorValidationError::new(
                    "sector_ids_required",
                    "members task requires sector_ids",
                ));
            }
            for raw in &sectors {
                if let Some((namespace, _)) = parse_sector_id(raw) {
                    let allowed = allowed_sector_sources(kind, namespace);
                    if let Some(source) = source {
                        if !allowed.contains(&source) {
                            errors.push(SectorValidationError::new(
                                "sector_source_mismatch",
                                format!(
                                    "members source {source} is not valid for namespace {namespace}; allowed: {}",
                                    allowed.join(",")
                                ),
                            ));
                        }
                    }
                }
            }
        }
        SectorKind::Snapshot | SectorKind::Flow => {
            if source == Some(SECTOR_SOURCE_F10) || source.is_none() {
                // F10 only has the current window.
                if mode == "backfill" {
                    errors.push(
                        SectorValidationError::new(
                            "sector_backfill_unsupported",
                            "F10 board_flow/board_trading have no date parameter",
                        )
                        .with_hint("use em/kph for dated history"),
                    );
                }
            }
            let has_date = map.get("date").is_some_and(|value| {
                !value.is_null() && !value.as_str().is_some_and(str::is_empty)
            });
            let has_range = map.get("from").is_some_and(|v| !v.is_null())
                || map.get("to").is_some_and(|v| !v.is_null());
            if has_date || has_range {
                for raw in &sectors {
                    if let Some((namespace, _)) = parse_sector_id(raw) {
                        let resolved = source.or_else(|| default_sector_source(kind, namespace));
                        if resolved == Some(SECTOR_SOURCE_F10) {
                            errors.push(
                                SectorValidationError::new(
                                    "sector_backfill_unsupported",
                                    "F10 board_flow/board_trading have no date parameter",
                                )
                                .with_hint("use em/kph for dated history"),
                            );
                        }
                    }
                }
            }
            if sectors.is_empty() && codes_raw.is_empty() {
                errors.push(SectorValidationError::new(
                    "sector_ids_required",
                    "snapshot/flow task requires sector_ids or codes",
                ));
            }
            for raw in &sectors {
                if let Some((namespace, _)) = parse_sector_id(raw) {
                    let allowed = allowed_sector_sources(kind, namespace);
                    let resolved = source.or_else(|| default_sector_source(kind, namespace));
                    if let Some(resolved) = resolved {
                        if !allowed.contains(&resolved) {
                            errors.push(SectorValidationError::new(
                                "sector_source_mismatch",
                                format!(
                                    "source {resolved} is not valid for namespace {namespace}; allowed: {}",
                                    allowed.join(",")
                                ),
                            ));
                        }
                    }
                }
            }
            if codes_raw.len() > SECTOR_MAX_CODES {
                errors.push(SectorValidationError::new(
                    "sector_limit_exceeded",
                    format!("at most {SECTOR_MAX_CODES} codes per task"),
                ));
            }
            for raw in &codes_raw {
                if normalize_stock_digits(raw).is_none() {
                    errors.push(SectorValidationError::new(
                        "invalid_code",
                        format!("invalid stock code: {raw}"),
                    ));
                }
            }
            if kind == SectorKind::Snapshot || kind == SectorKind::Flow {
                for key in ["date", "from", "to"] {
                    if let Some(value) = map.get(key).and_then(Value::as_str) {
                        if !value.trim().is_empty() && parse_calendar_date(value).is_none() {
                            errors.push(SectorValidationError::new(
                                "invalid_date",
                                format!("{key} must be YYYY-MM-DD"),
                            ));
                        }
                    }
                }
            }
        }
        SectorKind::MemberFlow => {
            if let Some(source) = source {
                if source != SECTOR_SOURCE_MONEY_FLOW {
                    errors.push(SectorValidationError::new(
                        "sector_source_mismatch",
                        "member_flow source must be money_flow.daily",
                    ));
                }
            }
            if codes_raw.is_empty() {
                errors.push(SectorValidationError::new(
                    "codes_required",
                    "member_flow task requires at least one code",
                ));
            }
            if codes_raw.len() > SECTOR_MAX_MEMBER_FLOW_CODES {
                errors.push(SectorValidationError::new(
                    "sector_limit_exceeded",
                    format!("member_flow accepts at most {SECTOR_MAX_MEMBER_FLOW_CODES} codes"),
                ));
            }
            for raw in &codes_raw {
                if normalize_stock_digits(raw).is_none() {
                    errors.push(SectorValidationError::new(
                        "invalid_code",
                        format!("invalid stock code: {raw}"),
                    ));
                }
            }
            if sectors.len() > SECTOR_DEFAULT_MAX_SECTORS_PER_RUN {
                errors.push(SectorValidationError::new(
                    "sector_limit_exceeded",
                    format!(
                        "member_flow accepts at most {SECTOR_DEFAULT_MAX_SECTORS_PER_RUN} sector_ids"
                    ),
                ));
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_ids_codes_and_dates() {
        assert_eq!(parse_sector_id("tdx:880472"), Some(("tdx", "880472")));
        assert_eq!(parse_sector_id("em:BK0475"), Some(("em", "BK0475")));
        assert!(parse_sector_id("cninfo:123").is_none());
        assert!(parse_sector_id("tdx:").is_none());
        assert_eq!(
            normalize_stock_digits("sh600030"),
            Some("600030".to_owned())
        );
        assert_eq!(
            normalize_stock_digits("000001.sz"),
            Some("000001".to_owned())
        );
        assert!(normalize_stock_digits("60003").is_none());
        assert_eq!(exchange_for_stock("920001"), Some("bj"));
        assert_eq!(exchange_for_stock("600030"), Some("sh"));
        assert_eq!(exchange_for_stock("000001"), Some("sz"));
    }

    #[test]
    fn frozen_trade_date_rule_accepts_weekends_but_rejects_future() {
        let future = (shanghai_today_date() + chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        assert!(accept_upstream_trade_date(&json!(future)).is_none());
        // A weekend holiday is accepted when upstream N001 names it.
        assert_eq!(
            accept_upstream_trade_date(&json!("2026-12-20")),
            Some("2026-12-20".to_owned())
        );
        assert_eq!(
            accept_upstream_trade_date(&json!(20261223)),
            Some("2026-12-23".to_owned())
        );
        assert!(accept_upstream_trade_date(&json!("2026-02-30")).is_none());
        assert!(accept_upstream_trade_date(&json!("bad")).is_none());
    }

    #[test]
    fn validates_task_mappings() {
        let ok = validate_sector_task_fields(
            "sector.snapshot",
            "sector.snapshot",
            &json!({"source": "f10", "sector_ids": ["tdx:880472"]}),
            1,
            "full",
        );
        assert!(ok.is_ok());

        let mismatch = validate_sector_task_fields(
            "sector.snapshot",
            "sector.snapshot",
            &json!({"source": "em", "sector_ids": ["tdx:880472"]}),
            1,
            "full",
        )
        .unwrap_err();
        assert!(mismatch
            .iter()
            .any(|error| error.code == "sector_source_mismatch"));

        let catalog_f10 = validate_sector_task_fields(
            "sector.catalog",
            "sector.catalog",
            &json!({"source": "f10"}),
            1,
            "full",
        )
        .unwrap_err();
        assert!(catalog_f10
            .iter()
            .any(|error| error.code == "sector_catalog_f10_unsupported"));

        let backfill = validate_sector_task_fields(
            "sector.flow",
            "sector.flow",
            &json!({"source": "f10", "sector_ids": ["tdx:880472"], "date": "2026-12-20"}),
            1,
            "backfill",
        )
        .unwrap_err();
        assert!(backfill
            .iter()
            .any(|error| error.code == "sector_backfill_unsupported"));

        let member_flow = validate_sector_task_fields(
            "sector.member_flow",
            "sector.member_flow",
            &json!({"source": "money_flow.daily", "codes": ["600030"]}),
            1,
            "full",
        );
        assert!(member_flow.is_ok());

        let bad_concurrency = validate_sector_task_fields(
            "sector.snapshot",
            "sector.snapshot",
            &json!({"sector_ids": ["tdx:880472"]}),
            2,
            "full",
        )
        .unwrap_err();
        assert!(bad_concurrency
            .iter()
            .any(|error| error.code == "sector_concurrency_invalid"));
    }
    fn read_http_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read as _;
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..read]);
            if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn spawn_json_server(
        body: &'static str,
        accepts: usize,
        requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) -> std::net::SocketAddr {
        use std::io::Write as _;
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for _ in 0..accepts {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                requests
                    .lock()
                    .unwrap()
                    .push(read_http_request(&mut stream));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        address
    }

    #[test]
    fn eastmoney_sector_flow_and_kline_use_shared_market_queue() {
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        use crate::market::MarketClient;

        let flow_body = r#"{"rc":0,"data":{"klines":["2026-12-23,-100,1,2,3,4,-5.5,0.1,0.2,0.3,0.4,10.5,-1.2"]}}"#;
        let flow_requests = Arc::new(Mutex::new(Vec::new()));
        let flow_address = spawn_json_server(flow_body, 1, Arc::clone(&flow_requests));
        let flow_client = MarketClient::builder()
            .with_eastmoney_push2_base_url(format!("http://{flow_address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .build()
            .unwrap();
        let flow = flow_client
            .em_sector_flow("bk0475", 5, &crate::OperationOptions::default())
            .unwrap();
        assert_eq!(flow["sector_code"], "BK0475");
        assert_eq!(flow["amount_unit"], "unknown");
        let item = &flow["items"][0];
        assert_eq!(item["trade_date"], "2026-12-23");
        assert_eq!(item["main_net"], -100.0);
        assert_eq!(item["small_net"], 1.0);
        assert_eq!(item["medium_net"], 2.0);
        assert_eq!(item["large_net"], 3.0);
        assert_eq!(item["super_large_net"], 4.0);
        assert_eq!(item["main_net_ratio"], -5.5);
        assert_eq!(item["close"], 10.5);
        assert_eq!(item["change_pct"], -1.2);
        let request = &flow_requests.lock().unwrap()[0];
        assert!(request.contains("/api/qt/stock/fflow/kline/get"));
        assert!(request.contains("secid=90.BK0475"));
        flow_client.close().unwrap();

        let kline_body = r#"{"rc":0,"data":{"klines":["2026-12-23,10.0,10.5,10.8,9.9,1000,20000,8.1,1.2,0.5,3.3"]}}"#;
        let kline_requests = Arc::new(Mutex::new(Vec::new()));
        let kline_address = spawn_json_server(kline_body, 2, Arc::clone(&kline_requests));
        let clock = Arc::new(gate::ManualGateClock::new(Instant::now()));
        let rate_gate = Arc::new(SectorRateGate::with_clock(
            SectorRatePolicy {
                min_interval_ms: 5_000,
                jitter_percent: 0,
                ..SectorRatePolicy::for_test()
            },
            clock.clone(),
        ));
        let kline_client = MarketClient::builder()
            .with_eastmoney_his_base_url(format!("http://{kline_address}/"))
            .with_request_pacer(rate_gate.clone())
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .build()
            .unwrap();
        let start = clock.current();
        let first = kline_client
            .em_sector_kline("BK0475", 5, &crate::OperationOptions::default())
            .unwrap();
        let second = kline_client
            .em_sector_kline("BK0475", 5, &crate::OperationOptions::default())
            .unwrap();
        assert!(clock.current().duration_since(start) >= Duration::from_millis(5_000));
        assert_eq!(rate_gate.diagnostics().requests_started, 2);
        for response in [first, second] {
            let item = &response["items"][0];
            assert_eq!(item["trade_date"], "2026-12-23");
            assert_eq!(item["open"], 10.0);
            assert_eq!(item["close"], 10.5);
            assert_eq!(item["high"], 10.8);
            assert_eq!(item["low"], 9.9);
            assert_eq!(item["volume"], 1000.0);
            assert_eq!(item["amount"], 20000.0);
            assert_eq!(item["amplitude"], 8.1);
            assert_eq!(item["change_pct"], 1.2);
            assert_eq!(item["change"], 0.5);
            assert_eq!(item["turnover_rate"], 3.3);
        }
        let requests = kline_requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("/api/qt/stock/kline/get"));
        assert!(requests[0].contains("secid=90.BK0475"));
        kline_client.close().unwrap();
    }
}
