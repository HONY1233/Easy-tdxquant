//! Explicit local JSON import and read-only listing for formal v1 T2–T4
//! layer facts (theme, stock-limit and new-high leader daily facts).
//!
//! This module only stores explicitly supplied facts and audits the write. It
//! never derives missing values, computes rule states, edits rules/parameters,
//! calls an external model or places orders. The T2–T4 column sets are frozen
//! as formal v1 (schema v22 with optional stock `theme_code`); changing them
//! requires a new schema/version.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use etdx_store::{NewHighLeaderDailyFact, StockLimitDailyFact, Store, ThemeDailyFact};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api_decision::{store_error, valid_date};
use crate::api_stocks::normalize_code;
use crate::clock::{format_iso_utc, now_epoch, parse_iso_utc};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub const LAYER_FACTS_BOUNDARY: &str = "T2–T4 分层事实 v1 本地导入：仅把显式提供的题材日事实、个股涨停日事实与百日新高板块日事实写入本地库并写审计；正式 v1 列集（schema v22，可选 theme_code），不推导/不补造缺失字段，不生成阶段/角色等规则状态，不改规则/参数/门控，不调用外部模型，不下单。";
pub const LAYER_FACTS_DISCLAIMER: &str =
    "分层事实仅用于确定性规则计算与研究，不代表投资建议或交易指令；数据真实性与口径由导入方负责。";

const MAX_THEMES: usize = 1000;
const MAX_STOCK_LIMITS: usize = 6000;
const MAX_NEW_HIGH_LEADERS: usize = 1000;
const DEFAULT_DATA_VERSION: &str = "manual-import-v1";
const DEFAULT_SOURCE: &str = "manual-json";

const LIMIT_STATUSES: [&str; 4] = ["sealed", "touched", "none", "unknown"];
const ALIGNMENTS: [&str; 4] = [
    "same_day",
    "previous_trading_day",
    "stats_row_missing",
    "stats_date_unaligned",
];

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/layers", get(list))
        .route("/api/decision/layers/import", post(import))
}

#[derive(Debug, Deserialize)]
struct LayerQuery {
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerImportRequest {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    themes: Vec<ThemeInput>,
    #[serde(default)]
    stock_limits: Vec<StockLimitInput>,
    #[serde(default)]
    new_high_leaders: Vec<NewHighLeaderInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeInput {
    trade_date: String,
    theme_code: String,
    theme_name: String,
    #[serde(default)]
    member_count: Option<i64>,
    #[serde(default)]
    limit_up_count: Option<i64>,
    #[serde(default)]
    lianban_count: Option<i64>,
    #[serde(default)]
    highest_ladder_level: Option<i64>,
    #[serde(default)]
    total_seal_amount: Option<f64>,
    #[serde(default)]
    turnover_wan_yi: Option<f64>,
    #[serde(default)]
    limit_up_reason: Option<String>,
    #[serde(default)]
    data_version: Option<String>,
    #[serde(default)]
    source_run_ids: Option<String>,
    #[serde(default)]
    available_at: Option<String>,
    #[serde(default)]
    captured_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StockLimitInput {
    trade_date: String,
    code: String,
    #[serde(default)]
    theme_code: Option<String>,
    #[serde(default)]
    limit_status: Option<String>,
    #[serde(default)]
    limit_streak: Option<i64>,
    #[serde(default)]
    ladder_level: Option<i64>,
    #[serde(default)]
    limit_up_count: Option<i64>,
    #[serde(default)]
    seal_amount: Option<f64>,
    #[serde(default)]
    seal_to_float: Option<f64>,
    #[serde(default)]
    year_limit_up_days: Option<i64>,
    #[serde(default)]
    alignment: Option<String>,
    #[serde(default)]
    data_version: Option<String>,
    #[serde(default)]
    source_run_ids: Option<String>,
    #[serde(default)]
    available_at: Option<String>,
    #[serde(default)]
    captured_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewHighLeaderInput {
    trade_date: String,
    board_code: String,
    board_name: String,
    #[serde(default)]
    new_high_member_count: Option<i64>,
    #[serde(default)]
    turnover_wan_yi: Option<f64>,
    #[serde(default)]
    leader_code: Option<String>,
    #[serde(default)]
    leader_name: Option<String>,
    #[serde(default)]
    data_version: Option<String>,
    #[serde(default)]
    source_run_ids: Option<String>,
    #[serde(default)]
    available_at: Option<String>,
    #[serde(default)]
    captured_at: Option<String>,
}

struct Provenance {
    data_version: String,
    source_run_ids: Option<String>,
    available_at: String,
    captured_at: String,
}

fn bad_request(message: impl Into<String>) -> ApiError {
    ApiError::bad_request(message)
}

fn non_negative_count(field: &str, value: Option<i64>) -> Result<(), ApiError> {
    if value.is_some_and(|value| value < 0) {
        return Err(bad_request(format!("{field} 必须为非负整数")));
    }
    Ok(())
}

fn non_negative_number(field: &str, value: Option<f64>) -> Result<(), ApiError> {
    if let Some(value) = value {
        if !value.is_finite() || value < 0.0 {
            return Err(bad_request(format!("{field} 必须为非负有限数值")));
        }
    }
    Ok(())
}

fn bounded_text(
    field: &str,
    value: Option<&str>,
    default: Option<&str>,
    max_chars: usize,
) -> Result<Option<String>, ApiError> {
    let text = value.map(str::trim).filter(|text| !text.is_empty());
    match text {
        Some(text) if text.chars().count() > max_chars => {
            Err(bad_request(format!("{field} 不能超过 {max_chars} 个字符")))
        }
        Some(text) => Ok(Some(text.to_owned())),
        None => Ok(default.map(str::to_owned)),
    }
}

fn required_text(field: &str, value: &str, max_chars: usize) -> Result<String, ApiError> {
    bounded_text(field, Some(value), None, max_chars)?
        .ok_or_else(|| bad_request(format!("{field} 不能为空")))
}

fn optional_code(field: &str, value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(raw) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    normalize_code(raw).map(Some).ok_or_else(|| {
        bad_request(format!(
            "{field} 必须是合法证券代码（如 sh600000 或 600000）"
        ))
    })
}

fn parse_provenance(
    trade_date: &str,
    data_version: Option<&str>,
    source_run_ids: Option<&str>,
    available_at: Option<&str>,
    captured_at: Option<&str>,
    source: &str,
    now: i64,
) -> Result<Provenance, ApiError> {
    let version = bounded_text("data_version", data_version, Some(DEFAULT_DATA_VERSION), 64)?
        .unwrap_or_else(|| DEFAULT_DATA_VERSION.to_owned());
    let run_ids = bounded_text("source_run_ids", source_run_ids, None, 256)?;
    let cutoff = format!("{trade_date}T07:00:00.000Z");
    let available_at = bounded_text("available_at", available_at, Some(&cutoff), 64)?
        .unwrap_or_else(|| cutoff.clone());
    let available_epoch = parse_iso_utc(&available_at).ok_or_else(|| {
        bad_request("available_at 必须为 UTC ISO 时间，例如 2026-04-02T07:00:00.000Z")
    })?;
    let captured_at =
        bounded_text("captured_at", captured_at, None, 64)?.unwrap_or_else(|| format_iso_utc(now));
    let captured_epoch = parse_iso_utc(&captured_at)
        .ok_or_else(|| bad_request("captured_at 必须为 UTC ISO 时间"))?;
    if captured_epoch < available_epoch {
        return Err(bad_request("captured_at 不能早于 available_at"));
    }
    Ok(Provenance {
        data_version: format!("{version};import={source}"),
        source_run_ids: run_ids,
        available_at,
        captured_at,
    })
}

fn validate_theme(input: ThemeInput, source: &str, now: i64) -> Result<ThemeDailyFact, ApiError> {
    let trade_date = valid_date(&input.trade_date)?;
    let theme_code = required_text("themes.theme_code", &input.theme_code, 64)?;
    let theme_name = required_text("themes.theme_name", &input.theme_name, 128)?;
    for (field, value) in [
        ("themes.member_count", input.member_count),
        ("themes.limit_up_count", input.limit_up_count),
        ("themes.lianban_count", input.lianban_count),
        ("themes.highest_ladder_level", input.highest_ladder_level),
    ] {
        non_negative_count(field, value)?;
    }
    non_negative_number("themes.total_seal_amount", input.total_seal_amount)?;
    non_negative_number("themes.turnover_wan_yi", input.turnover_wan_yi)?;
    let limit_up_reason = bounded_text(
        "themes.limit_up_reason",
        input.limit_up_reason.as_deref(),
        None,
        200,
    )?;
    let provenance = parse_provenance(
        &trade_date,
        input.data_version.as_deref(),
        input.source_run_ids.as_deref(),
        input.available_at.as_deref(),
        input.captured_at.as_deref(),
        source,
        now,
    )?;
    Ok(ThemeDailyFact {
        trade_date,
        theme_code,
        theme_name,
        member_count: input.member_count,
        limit_up_count: input.limit_up_count,
        lianban_count: input.lianban_count,
        highest_ladder_level: input.highest_ladder_level,
        total_seal_amount: input.total_seal_amount,
        turnover_wan_yi: input.turnover_wan_yi,
        limit_up_reason,
        data_version: provenance.data_version,
        source_run_ids: provenance.source_run_ids,
        available_at: provenance.available_at,
        captured_at: provenance.captured_at,
    })
}

fn validate_stock_limit(
    input: StockLimitInput,
    source: &str,
    now: i64,
) -> Result<StockLimitDailyFact, ApiError> {
    let trade_date = valid_date(&input.trade_date)?;
    let code = optional_code("stock_limits.code", Some(&input.code))?
        .ok_or_else(|| bad_request("stock_limits.code 不能为空"))?;
    let theme_code = bounded_text(
        "stock_limits.theme_code",
        input.theme_code.as_deref(),
        None,
        64,
    )?;
    let limit_status = bounded_text(
        "stock_limits.limit_status",
        input.limit_status.as_deref(),
        Some("unknown"),
        16,
    )?
    .unwrap_or_else(|| "unknown".to_owned());
    if !LIMIT_STATUSES.contains(&limit_status.as_str()) {
        return Err(bad_request(format!(
            "stock_limits.limit_status 只能是 {}",
            LIMIT_STATUSES.join(" / ")
        )));
    }
    for (field, value) in [
        ("stock_limits.limit_streak", input.limit_streak),
        ("stock_limits.ladder_level", input.ladder_level),
        ("stock_limits.limit_up_count", input.limit_up_count),
        ("stock_limits.year_limit_up_days", input.year_limit_up_days),
    ] {
        non_negative_count(field, value)?;
    }
    non_negative_number("stock_limits.seal_amount", input.seal_amount)?;
    non_negative_number("stock_limits.seal_to_float", input.seal_to_float)?;
    let alignment = bounded_text(
        "stock_limits.alignment",
        input.alignment.as_deref(),
        None,
        32,
    )?;
    if let Some(value) = alignment.as_deref() {
        if !ALIGNMENTS.contains(&value) {
            return Err(bad_request(format!(
                "stock_limits.alignment 只能是 {}",
                ALIGNMENTS.join(" / ")
            )));
        }
    }
    let provenance = parse_provenance(
        &trade_date,
        input.data_version.as_deref(),
        input.source_run_ids.as_deref(),
        input.available_at.as_deref(),
        input.captured_at.as_deref(),
        source,
        now,
    )?;
    Ok(StockLimitDailyFact {
        trade_date,
        code,
        theme_code,
        limit_status,
        limit_streak: input.limit_streak,
        ladder_level: input.ladder_level,
        limit_up_count: input.limit_up_count,
        seal_amount: input.seal_amount,
        seal_to_float: input.seal_to_float,
        year_limit_up_days: input.year_limit_up_days,
        alignment,
        data_version: provenance.data_version,
        source_run_ids: provenance.source_run_ids,
        available_at: provenance.available_at,
        captured_at: provenance.captured_at,
    })
}

fn validate_new_high_leader(
    input: NewHighLeaderInput,
    source: &str,
    now: i64,
) -> Result<NewHighLeaderDailyFact, ApiError> {
    let trade_date = valid_date(&input.trade_date)?;
    let board_code = required_text("new_high_leaders.board_code", &input.board_code, 64)?;
    let board_name = required_text("new_high_leaders.board_name", &input.board_name, 128)?;
    non_negative_count(
        "new_high_leaders.new_high_member_count",
        input.new_high_member_count,
    )?;
    non_negative_number("new_high_leaders.turnover_wan_yi", input.turnover_wan_yi)?;
    let leader_code = optional_code("new_high_leaders.leader_code", input.leader_code.as_deref())?;
    let leader_name = bounded_text(
        "new_high_leaders.leader_name",
        input.leader_name.as_deref(),
        None,
        128,
    )?;
    if leader_name.is_some() && leader_code.is_none() {
        return Err(bad_request(
            "new_high_leaders.leader_name 提供时必须同时提供 leader_code",
        ));
    }
    let provenance = parse_provenance(
        &trade_date,
        input.data_version.as_deref(),
        input.source_run_ids.as_deref(),
        input.available_at.as_deref(),
        input.captured_at.as_deref(),
        source,
        now,
    )?;
    Ok(NewHighLeaderDailyFact {
        trade_date,
        board_code,
        board_name,
        new_high_member_count: input.new_high_member_count,
        turnover_wan_yi: input.turnover_wan_yi,
        leader_code,
        leader_name,
        data_version: provenance.data_version,
        source_run_ids: provenance.source_run_ids,
        available_at: provenance.available_at,
        captured_at: provenance.captured_at,
    })
}

#[derive(Default)]
struct MissingSummary {
    counts: BTreeMap<&'static str, usize>,
}

impl MissingSummary {
    fn observe(&mut self, fields: Vec<&'static str>) {
        for field in fields {
            *self.counts.entry(field).or_default() += 1;
        }
    }

    fn into_json(self) -> Value {
        Value::Object(
            self.counts
                .into_iter()
                .map(|(field, count)| (field.to_owned(), json!(count)))
                .collect(),
        )
    }
}

struct ValidatedLayers {
    source: String,
    themes: Vec<ThemeDailyFact>,
    stock_limits: Vec<StockLimitDailyFact>,
    new_high_leaders: Vec<NewHighLeaderDailyFact>,
    missing_themes: MissingSummary,
    missing_stock_limits: MissingSummary,
    missing_new_high_leaders: MissingSummary,
}

fn validate_import(request: LayerImportRequest, now: i64) -> Result<ValidatedLayers, ApiError> {
    if request.themes.len() > MAX_THEMES {
        return Err(bad_request(format!("themes 一次最多导入 {MAX_THEMES} 条")));
    }
    if request.stock_limits.len() > MAX_STOCK_LIMITS {
        return Err(bad_request(format!(
            "stock_limits 一次最多导入 {MAX_STOCK_LIMITS} 条"
        )));
    }
    if request.new_high_leaders.len() > MAX_NEW_HIGH_LEADERS {
        return Err(bad_request(format!(
            "new_high_leaders 一次最多导入 {MAX_NEW_HIGH_LEADERS} 条"
        )));
    }
    if request.themes.is_empty()
        && request.stock_limits.is_empty()
        && request.new_high_leaders.is_empty()
    {
        return Err(bad_request(
            "themes、stock_limits、new_high_leaders 不能同时为空",
        ));
    }
    let source = bounded_text(
        "source",
        request.source.as_deref(),
        Some(DEFAULT_SOURCE),
        64,
    )?
    .unwrap_or_else(|| DEFAULT_SOURCE.to_owned());

    let mut themes = Vec::with_capacity(request.themes.len());
    let mut theme_keys = HashSet::new();
    let mut missing_themes = MissingSummary::default();
    for input in request.themes {
        let fact = validate_theme(input, &source, now)?;
        let key = (fact.trade_date.clone(), fact.theme_code.clone());
        if !theme_keys.insert(key) {
            return Err(bad_request(format!(
                "themes 中存在重复键 ({}, {})",
                fact.trade_date, fact.theme_code
            )));
        }
        missing_themes.observe(fact.missing_fields());
        themes.push(fact);
    }
    themes.sort_by(|left, right| {
        left.trade_date
            .cmp(&right.trade_date)
            .then_with(|| left.theme_code.cmp(&right.theme_code))
    });

    let mut stock_limits = Vec::with_capacity(request.stock_limits.len());
    let mut stock_keys = HashSet::new();
    let mut missing_stock_limits = MissingSummary::default();
    for input in request.stock_limits {
        let fact = validate_stock_limit(input, &source, now)?;
        let key = (fact.trade_date.clone(), fact.code.clone());
        if !stock_keys.insert(key) {
            return Err(bad_request(format!(
                "stock_limits 中存在重复键 ({}, {})",
                fact.trade_date, fact.code
            )));
        }
        missing_stock_limits.observe(fact.missing_fields());
        stock_limits.push(fact);
    }
    stock_limits.sort_by(|left, right| {
        left.trade_date
            .cmp(&right.trade_date)
            .then_with(|| left.code.cmp(&right.code))
    });

    let mut new_high_leaders = Vec::with_capacity(request.new_high_leaders.len());
    let mut leader_keys = HashSet::new();
    let mut missing_new_high_leaders = MissingSummary::default();
    for input in request.new_high_leaders {
        let fact = validate_new_high_leader(input, &source, now)?;
        let key = (fact.trade_date.clone(), fact.board_code.clone());
        if !leader_keys.insert(key) {
            return Err(bad_request(format!(
                "new_high_leaders 中存在重复键 ({}, {})",
                fact.trade_date, fact.board_code
            )));
        }
        missing_new_high_leaders.observe(fact.missing_fields());
        new_high_leaders.push(fact);
    }
    new_high_leaders.sort_by(|left, right| {
        left.trade_date
            .cmp(&right.trade_date)
            .then_with(|| left.board_code.cmp(&right.board_code))
    });

    Ok(ValidatedLayers {
        source,
        themes,
        stock_limits,
        new_high_leaders,
        missing_themes,
        missing_stock_limits,
        missing_new_high_leaders,
    })
}

fn missing_summary_json(
    themes: &[ThemeDailyFact],
    stock_limits: &[StockLimitDailyFact],
    new_high_leaders: &[NewHighLeaderDailyFact],
) -> Value {
    let mut theme_missing = MissingSummary::default();
    for fact in themes {
        theme_missing.observe(fact.missing_fields());
    }
    let mut stock_missing = MissingSummary::default();
    for fact in stock_limits {
        stock_missing.observe(fact.missing_fields());
    }
    let mut leader_missing = MissingSummary::default();
    for fact in new_high_leaders {
        leader_missing.observe(fact.missing_fields());
    }
    json!({
        "themes": theme_missing.into_json(),
        "stock_limits": stock_missing.into_json(),
        "new_high_leaders": leader_missing.into_json(),
    })
}

struct ExistingKeys {
    themes: HashSet<(String, String)>,
    stock_limits: HashSet<(String, String)>,
    new_high_leaders: HashSet<(String, String)>,
}

fn existing_keys(store: &Store, validated: &ValidatedLayers) -> Result<ExistingKeys, ApiError> {
    let mut themes = HashSet::new();
    let theme_dates: BTreeSet<&str> = validated
        .themes
        .iter()
        .map(|fact| fact.trade_date.as_str())
        .collect();
    for date in theme_dates {
        for fact in store.list_theme_daily_facts(date).map_err(store_error)? {
            themes.insert((fact.trade_date, fact.theme_code));
        }
    }
    let mut stock_limits = HashSet::new();
    let stock_dates: BTreeSet<&str> = validated
        .stock_limits
        .iter()
        .map(|fact| fact.trade_date.as_str())
        .collect();
    for date in stock_dates {
        for fact in store
            .list_stock_limit_daily_facts(date)
            .map_err(store_error)?
        {
            stock_limits.insert((fact.trade_date, fact.code));
        }
    }
    let mut new_high_leaders = HashSet::new();
    let leader_dates: BTreeSet<&str> = validated
        .new_high_leaders
        .iter()
        .map(|fact| fact.trade_date.as_str())
        .collect();
    for date in leader_dates {
        for fact in store
            .list_new_high_leader_daily_facts(date)
            .map_err(store_error)?
        {
            new_high_leaders.insert((fact.trade_date, fact.board_code));
        }
    }
    Ok(ExistingKeys {
        themes,
        stock_limits,
        new_high_leaders,
    })
}

fn import_payload(store: &Store, request: LayerImportRequest, now: i64) -> Result<Value, ApiError> {
    let validated = validate_import(request, now)?;
    let existing = existing_keys(store, &validated)?;
    let themes_created = validated
        .themes
        .iter()
        .filter(|fact| {
            !existing
                .themes
                .contains(&(fact.trade_date.clone(), fact.theme_code.clone()))
        })
        .count();
    let stock_limits_created = validated
        .stock_limits
        .iter()
        .filter(|fact| {
            !existing
                .stock_limits
                .contains(&(fact.trade_date.clone(), fact.code.clone()))
        })
        .count();
    let new_high_leaders_created = validated
        .new_high_leaders
        .iter()
        .filter(|fact| {
            !existing
                .new_high_leaders
                .contains(&(fact.trade_date.clone(), fact.board_code.clone()))
        })
        .count();

    store
        .write_batch(|batch| {
            for fact in &validated.themes {
                batch.upsert_theme_daily_fact(fact)?;
            }
            for fact in &validated.stock_limits {
                batch.upsert_stock_limit_daily_fact(fact)?;
            }
            for fact in &validated.new_high_leaders {
                batch.upsert_new_high_leader_daily_fact(fact)?;
            }
            Ok(())
        })
        .map_err(store_error)?;

    let mut trade_dates: BTreeSet<String> = BTreeSet::new();
    for fact in validated
        .themes
        .iter()
        .map(|fact| &fact.trade_date)
        .chain(validated.stock_limits.iter().map(|fact| &fact.trade_date))
        .chain(
            validated
                .new_high_leaders
                .iter()
                .map(|fact| &fact.trade_date),
        )
    {
        trade_dates.insert(fact.clone());
    }
    let themes_imported = validated.themes.len();
    let stock_limits_imported = validated.stock_limits.len();
    let new_high_leaders_imported = validated.new_high_leaders.len();
    let missing_fields = json!({
        "themes": validated.missing_themes.into_json(),
        "stock_limits": validated.missing_stock_limits.into_json(),
        "new_high_leaders": validated.missing_new_high_leaders.into_json(),
    });
    let source = validated.source;
    Ok(json!({
        "source": source,
        "themes_imported": themes_imported,
        "themes_created": themes_created,
        "themes_updated": themes_imported - themes_created,
        "stock_limits_imported": stock_limits_imported,
        "stock_limits_created": stock_limits_created,
        "stock_limits_updated": stock_limits_imported - stock_limits_created,
        "new_high_leaders_imported": new_high_leaders_imported,
        "new_high_leaders_created": new_high_leaders_created,
        "new_high_leaders_updated": new_high_leaders_imported - new_high_leaders_created,
        "trade_dates": trade_dates.into_iter().collect::<Vec<_>>(),
        "missing_fields": missing_fields,
        "policy": {
            "local_file_import": true,
            "affects_rules": false,
            "external_model": false,
            "orders": false,
            "writes": ["theme_daily_fact", "stock_limit_daily", "new_high_leader_daily"],
            "boundary": LAYER_FACTS_BOUNDARY,
        },
        "disclaimer": LAYER_FACTS_DISCLAIMER,
    }))
}

async fn import(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<LayerImportRequest>,
) -> Response {
    let store = state.store_handle();
    let now = now_epoch();
    match tokio::task::spawn_blocking(move || import_payload(&store, request, now)).await {
        Ok(Ok(payload)) => {
            let actor = require_actor();
            audit(
                &state,
                &actor,
                "decision.layer_facts.import",
                "theme_daily_fact,stock_limit_daily,new_high_leader_daily",
                json!({
                    "themes": payload["themes_imported"],
                    "stock_limits": payload["stock_limits_imported"],
                    "new_high_leaders": payload["new_high_leaders_imported"],
                    "source": payload["source"],
                    "trade_dates": payload["trade_dates"],
                }),
                None,
            );
            Json(payload).into_response()
        }
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

fn list_payload(store: &Store, date: Option<String>) -> Result<Value, ApiError> {
    let trade_date = match date {
        Some(raw) => Some(valid_date(&raw)?),
        None => store.latest_layer_fact_date().map_err(store_error)?,
    };
    let (themes, stock_limits, new_high_leaders) = match trade_date.as_deref() {
        Some(date) => (
            store.list_theme_daily_facts(date).map_err(store_error)?,
            store
                .list_stock_limit_daily_facts(date)
                .map_err(store_error)?,
            store
                .list_new_high_leader_daily_facts(date)
                .map_err(store_error)?,
        ),
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    let missing_fields = missing_summary_json(&themes, &stock_limits, &new_high_leaders);
    Ok(json!({
        "source": "local",
        "trade_date": trade_date,
        "themes": themes,
        "stock_limits": stock_limits,
        "new_high_leaders": new_high_leaders,
        "counts": {
            "themes": themes.len(),
            "stock_limits": stock_limits.len(),
            "new_high_leaders": new_high_leaders.len(),
        },
        "missing_fields": missing_fields,
        "policy": {
            "local_facts": true,
            "affects_rules": false,
            "external_model": false,
            "orders": false,
            "writes": [],
            "boundary": LAYER_FACTS_BOUNDARY,
        },
        "disclaimer": LAYER_FACTS_DISCLAIMER,
    }))
}

async fn list(State(state): State<Arc<ConsoleState>>, Query(query): Query<LayerQuery>) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || list_payload(&store, query.date)).await {
        Ok(Ok(payload)) => Json(payload).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx_store::Store;
    use tower::ServiceExt;

    use super::*;

    fn theme(date: &str, code: &str) -> Value {
        json!({
            "trade_date": date,
            "theme_code": code,
            "theme_name": format!("题材{code}"),
            "member_count": 18,
            "limit_up_count": 4,
            "lianban_count": 2,
            "highest_ladder_level": 3,
            "total_seal_amount": 58000000.0,
            "turnover_wan_yi": 0.42,
            "limit_up_reason": "政策催化"
        })
    }

    fn stock(date: &str, code: &str) -> Value {
        json!({
            "trade_date": date,
            "code": code,
            "theme_code": "2817",
            "limit_status": "sealed",
            "limit_streak": 3,
            "ladder_level": 3,
            "limit_up_count": 4,
            "seal_amount": 12000000.0,
            "seal_to_float": 2.4,
            "year_limit_up_days": 9,
            "alignment": "same_day"
        })
    }

    fn leader(date: &str, board: &str) -> Value {
        json!({
            "trade_date": date,
            "board_code": board,
            "board_name": format!("板块{board}"),
            "new_high_member_count": 7,
            "turnover_wan_yi": 1.25,
            "leader_code": "600001",
            "leader_name": "示例股"
        })
    }

    async fn post_json(state: Arc<ConsoleState>, body: Value) -> (StatusCode, Value) {
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/decision/layers/import")
                    .header("host", "127.0.0.1:8787")
                    .header("origin", "http://127.0.0.1:8787")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    async fn get_layer(state: Arc<ConsoleState>, query: &str) -> (StatusCode, Value) {
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/decision/layers{query}"))
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn imports_layers_and_lists_latest_without_deriving_missing_fields() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let body = json!({
            "source": "fixture-json",
            "themes": [theme("2026-04-01", "2817")],
            "stock_limits": [stock("2026-04-01", "600001")],
            "new_high_leaders": [leader("2026-04-01", "880001")]
        });
        let (status, response) = post_json(Arc::clone(&state), body).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["themes_imported"], 1);
        assert_eq!(response["themes_created"], 1);
        assert_eq!(response["themes_updated"], 0);
        assert_eq!(response["stock_limits_created"], 1);
        assert_eq!(response["new_high_leaders_created"], 1);
        assert_eq!(response["missing_fields"]["themes"], json!({}));
        assert_eq!(response["trade_dates"], json!(["2026-04-01"]));
        assert_eq!(response["policy"]["affects_rules"], false);
        assert_eq!(response["policy"]["external_model"], false);
        assert_eq!(response["policy"]["orders"], false);

        let (status, listing) = get_layer(Arc::clone(&state), "").await;
        assert_eq!(status, StatusCode::OK, "{listing}");
        assert_eq!(listing["trade_date"], "2026-04-01");
        assert_eq!(listing["counts"]["themes"], 1);
        assert_eq!(listing["counts"]["stock_limits"], 1);
        assert_eq!(listing["counts"]["new_high_leaders"], 1);
        assert_eq!(listing["themes"][0]["theme_code"], "2817");
        assert_eq!(listing["themes"][0]["total_seal_amount"], 58000000.0);
        assert_eq!(listing["stock_limits"][0]["code"], "sh600001");
        assert_eq!(listing["stock_limits"][0]["theme_code"], "2817");
        assert_eq!(
            listing["stock_limits"][0]["data_version"],
            "manual-import-v1;import=fixture-json"
        );
        assert_eq!(listing["new_high_leaders"][0]["leader_code"], "sh600001");

        let (status, updated) = post_json(
            Arc::clone(&state),
            json!({
                "themes": [{
                    "trade_date": "2026-04-01",
                    "theme_code": "2817",
                    "theme_name": "题材2817",
                    "limit_up_count": 5
                }]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["themes_created"], 0);
        assert_eq!(updated["themes_updated"], 1);
        assert_eq!(updated["missing_fields"]["themes"]["turnover_wan_yi"], 1);
        let stored = store.list_theme_daily_facts("2026-04-01").unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].limit_up_count, Some(5));
        assert_eq!(stored[0].turnover_wan_yi, None);

        let mut entries = Vec::new();
        for _ in 0..80 {
            let audit = store.recent_audit(20).unwrap();
            entries = audit
                .into_iter()
                .filter(|entry| entry.action == "decision.layer_facts.import")
                .collect();
            if entries.len() >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].detail["themes"], 1);
        assert_eq!(entries[0].detail["source"], "manual-json");
    }

    #[tokio::test]
    async fn rejects_invalid_layer_batches_atomically() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let invalid_bodies = vec![
            json!({}),
            json!({"themes": [theme("2026-02-30", "2817")]}),
            json!({"themes": [theme("2026-04-01", "2817"), theme("2026-04-01", "2817")]}),
            json!({"themes": [{"trade_date": "2026-04-01", "theme_code": "", "theme_name": "x"}]}),
            json!({"themes": [{"trade_date": "2026-04-01", "theme_code": "a", "theme_name": "x", "member_count": -1}]}),
            json!({"themes": [{"trade_date": "2026-04-01", "theme_code": "a", "theme_name": "x", "turnover_wan_yi": -1}]}),
            json!({"themes": [{"trade_date": "2026-04-01", "theme_code": "a", "theme_name": "x", "available_at": "bad"}]}),
            json!({"stock_limits": [{"trade_date": "2026-04-01", "code": "not-a-code"}]}),
            json!({"stock_limits": [{"trade_date": "2026-04-01", "code": "600001", "limit_status": "limit"}]}),
            json!({"stock_limits": [{"trade_date": "2026-04-01", "code": "600001", "alignment": "bad"}]}),
            json!({"stock_limits": [stock("2026-04-01", "600001"), stock("2026-04-01", "sh600001")]}),
            json!({"new_high_leaders": [{"trade_date": "2026-04-01", "board_code": "b", "board_name": "x", "leader_name": "无代码"}]}),
            json!({"new_high_leaders": [leader("2026-04-01", "b"), leader("2026-04-01", "b")]}),
            json!({"themes": [theme("2026-04-01", "a")], "unknown": true}),
            json!({"themes": [theme("2026-04-01", "a")], "stock_limits": [{
                "trade_date": "2026-04-01", "code": "600001",
                "available_at": "2026-04-01T07:00:00Z",
                "captured_at": "2026-04-01T06:00:00Z"
            }]}),
        ];
        for body in invalid_bodies {
            let (status, response) = post_json(Arc::clone(&state), body.clone()).await;
            assert!(
                status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY,
                "body={body} status={status} response={response}"
            );
            if status == StatusCode::BAD_REQUEST {
                assert_eq!(response["error"]["code"], "invalid_request", "{response}");
            }
        }
        assert!(store
            .list_theme_daily_facts("2026-04-01")
            .unwrap()
            .is_empty());
        assert!(store
            .list_stock_limit_daily_facts("2026-04-01")
            .unwrap()
            .is_empty());
        assert!(store
            .list_new_high_leader_daily_facts("2026-04-01")
            .unwrap()
            .is_empty());

        let (status, response) = get_layer(Arc::clone(&state), "?date=2026-02-30").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    }
}
