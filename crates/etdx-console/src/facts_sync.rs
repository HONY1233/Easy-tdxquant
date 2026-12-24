//! Gateway-backed aggregation of T1 market facts.
//!
//! After the session has settled, this reads the gateway's limit-board list,
//! index daily bars, A-share universe, snapshots and yesterday's daily bars
//! for one-word-board detection, then computes the T1 fact row under the
//! documented D27/D36 definitions. It writes only `market_daily_fact` and
//! Shanghai Composite daily bars; missing or incomplete inputs stay `NULL`
//! and are reported as diagnostics instead of being filled by guesswork.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use etdx_store::{KlineRow, MarketDailyFact, Store};
use serde_json::{json, Value};

use crate::api_decision::store_error;
use crate::clock::{
    civil_from_days, format_iso_utc, now_epoch, parse_iso_utc, shanghai_date,
    shanghai_seconds_of_day,
};
use crate::collect::Rpc;
use crate::decision::INDEX_CODE;
use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub const FACTS_SYNC_SOURCE: &str = "gateway";
pub const FACTS_SYNC_DATA_VERSION: &str = "gateway-sync-v1";
pub const FACTS_BACKFILL_DATA_VERSION: &str = "gateway-backfill-v1";
pub const FACTS_SYNC_INDEX_SOURCE: &str = "tdx";
pub const FACTS_SYNC_BOUNDARY: &str = "T1 事实网关汇总：收盘后从本地数据网关读取涨跌停明细、指数日线、A 股列表与快照，按 D27/D36 口径计算市场日事实并原子写入 market_daily_fact/sh000001 指数日线及审计；缺失或不完整字段留空并报告诊断，不使用外部模型，不改规则/参数/门控，不下单。";
pub const FACTS_SYNC_DISCLAIMER: &str = "网关汇总数据仅用于确定性规则计算，不代表投资建议或交易指令；口径依据 D27/D36 与数据源字段约定，正式使用前请人工复核。";

const SESSION_OPEN_SECONDS: i64 = 9 * 3600 + 15 * 60;
const SESSION_SETTLE_SECONDS: i64 = 15 * 3600 + 5 * 60;
const SNAPSHOT_CHUNK: usize = 500;
const SUSPENDED_CHUNK: usize = 80;
const YIZI_CHUNK: usize = 50;
const BIG_LOSS_DRAWDOWN_PCT: f64 = 10.0;
const YIZI_EPSILON: f64 = 1e-6;

#[derive(Debug, Clone)]
pub(crate) struct SummaryRow {
    pub(crate) up_count: Option<i64>,
    pub(crate) down_count: Option<i64>,
    pub(crate) today_amount: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct LadderRow {
    pub(crate) trade_date: String,
    pub(crate) full_code: String,
    pub(crate) name: String,
    pub(crate) limit_type: i64,
    pub(crate) board_level: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LadderData {
    pub(crate) rows_by_date: BTreeMap<String, BTreeMap<String, LadderRow>>,
    pub(crate) summaries: BTreeMap<String, SummaryRow>,
    pub(crate) max_date: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct StockInfo {
    pub(crate) full_code: String,
    pub(crate) name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct QuoteRow {
    pub(crate) last_price: Option<f64>,
    pub(crate) high_price: Option<f64>,
    pub(crate) pre_close_price: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct SyncInputs {
    pub(crate) previous_date: String,
    pub(crate) target_date: String,
    pub(crate) index_previous: KlineRow,
    pub(crate) index_target: KlineRow,
    pub(crate) ladder: LadderData,
    pub(crate) stocks: Vec<StockInfo>,
    pub(crate) suspended: BTreeSet<String>,
    pub(crate) snapshots: BTreeMap<String, QuoteRow>,
    pub(crate) yizi: BTreeMap<String, Option<bool>>,
    pub(crate) summary_source: &'static str,
    pub(crate) diagnostics: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ComputedSync {
    pub(crate) fact: MarketDailyFact,
    pub(crate) index_bars: Vec<KlineRow>,
    pub(crate) diagnostics: Vec<String>,
    pub(crate) inputs: Value,
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "gateway_data_invalid",
        format!("网关汇总数据无效：{}", message.into()),
    )
    .with_hint("稍后重试；若持续出现请核对本地网关与数据源字段是否变化")
}

pub(crate) fn gateway_error(method: &str, message: &str) -> ApiError {
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "gateway_error",
        format!("网关调用 {method} 失败：{}", clip(message, 240)),
    )
    .with_hint("检查本地数据网关连接、7615/7709 数据源与当前交易时段后重试")
}

pub(crate) fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// Rejects automatic aggregation while the A-share session is open. The
/// upper bound leaves five minutes after the close for source data to settle.
pub fn session_gate(now: i64) -> Result<(), ApiError> {
    let days = (now + 8 * 3600).div_euclid(86_400);
    let weekday = (days + 4).rem_euclid(7); // 0 = Sunday; 1970-01-01 was Thursday
    let seconds = shanghai_seconds_of_day(now);
    if (1..=5).contains(&weekday)
        && (SESSION_OPEN_SECONDS..SESSION_SETTLE_SECONDS).contains(&seconds)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "market_session_open",
            "交易时段内不自动汇总 T1 事实",
        )
        .with_hint(
            "请等待收盘数据稳定后（交易日 15:05 Asia/Shanghai 之后）再重试；本次未写入任何数据",
        ));
    }
    Ok(())
}

fn i64_field(value: Option<&Value>, field: &str) -> Result<Option<i64>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let parsed = match value {
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Some(value)
            } else if let Some(value) = number.as_u64() {
                i64::try_from(value).ok()
            } else if let Some(value) = number.as_f64() {
                (value.is_finite()
                    && value.fract() == 0.0
                    && value >= i64::MIN as f64
                    && value <= i64::MAX as f64)
                    .then_some(value as i64)
            } else {
                None
            }
        }
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    };
    parsed
        .map(Some)
        .ok_or_else(|| invalid(format!("{field} 不是整数")))
}

fn i64_required(value: Option<&Value>, field: &str) -> Result<i64, ApiError> {
    i64_field(value, field)?.ok_or_else(|| invalid(format!("缺少 {field}")))
}

fn f64_field(value: Option<&Value>, field: &str) -> Result<Option<f64>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let parsed = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    };
    match parsed {
        Some(number) if number.is_finite() => Ok(Some(number)),
        Some(_) => Err(invalid(format!("{field} 不是有限数值"))),
        None => Err(invalid(format!("{field} 不是数值"))),
    }
}

fn positive_field(value: Option<&Value>, field: &str) -> Result<Option<f64>, ApiError> {
    let value = f64_field(value, field)?;
    if value.is_some_and(|number| number <= 0.0) {
        return Err(invalid(format!("{field} 必须为正数")));
    }
    Ok(value)
}

fn non_negative_field(value: Option<&Value>, field: &str) -> Result<Option<f64>, ApiError> {
    let value = f64_field(value, field)?;
    if value.is_some_and(|number| number < 0.0) {
        return Err(invalid(format!("{field} 不能为负数")));
    }
    Ok(value)
}

fn str_required<'a>(value: Option<&'a Value>, field: &str) -> Result<&'a str, ApiError> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| invalid(format!("缺少 {field}")))
}

fn raw_field<'a>(row: &'a Value, key: &str) -> Option<&'a Value> {
    row.get("raw").and_then(|raw| raw.get(key))
}

pub(crate) fn canonical_date(raw: &str) -> Option<String> {
    let text = raw.trim();
    let cleaned: String = text
        .chars()
        .filter(|character| !matches!(character, '-' | '/'))
        .collect();
    if cleaned.len() != 8 || !cleaned.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let formatted = format!("{}-{}-{}", &cleaned[0..4], &cleaned[4..6], &cleaned[6..8]);
    let epoch = parse_iso_utc(&format!("{formatted}T00:00:00Z"))?;
    let (year, month, day) = civil_from_days(epoch.div_euclid(86_400));
    (format!("{year:04}-{month:02}-{day:02}") == formatted).then_some(formatted)
}

fn parse_date_value(value: Option<&Value>) -> Option<String> {
    let text = match value? {
        Value::String(text) => text.as_str(),
        Value::Number(number) => {
            return canonical_date(&number.to_string());
        }
        _ => return None,
    };
    canonical_date(text)
}

fn exchange_prefix(market_id: i64) -> Option<&'static str> {
    match market_id {
        0 => Some("sz"),
        1 => Some("sh"),
        2 => Some("bj"),
        _ => None,
    }
}

fn is_st_or_delisting(name: &str) -> bool {
    name.to_ascii_uppercase().contains("ST") || name.contains('退')
}

fn is_first_day_new(name: &str) -> bool {
    name.trim_start().starts_with('N')
}

pub(crate) fn qualifies_limit_sample(name: &str) -> bool {
    !is_st_or_delisting(name) && !is_first_day_new(name)
}

fn parse_ladder_row(row: &Value) -> Result<LadderRow, ApiError> {
    let date_value = row
        .get("trading_date_value")
        .or_else(|| raw_field(row, "rqex"))
        .or_else(|| row.get("trading_date"));
    let trade_date =
        parse_date_value(date_value).ok_or_else(|| invalid("涨跌停明细缺少有效交易日"))?;
    let code = str_required(
        row.get("code").or_else(|| raw_field(row, "ZQDM")),
        "涨跌停明细 code",
    )?;
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid("涨跌停明细 code 不是六位代码"));
    }
    let market_id = i64_required(
        row.get("market_id").or_else(|| raw_field(row, "SC")),
        "涨跌停明细 market_id",
    )?;
    let exchange = exchange_prefix(market_id)
        .ok_or_else(|| invalid(format!("涨跌停明细 market_id 未知：{market_id}")))?;
    let name = str_required(
        row.get("name").or_else(|| raw_field(row, "ZQJC")),
        "涨跌停明细 name",
    )?;
    let limit_type = i64_required(
        row.get("limit_type").or_else(|| raw_field(row, "ztlb")),
        "涨跌停明细 limit_type",
    )?;
    if !matches!(limit_type, 0 | 1 | 3) {
        return Err(invalid(format!("涨跌停明细 limit_type 未知：{limit_type}")));
    }
    let board_level = i64_field(
        row.get("board_level").or_else(|| raw_field(row, "lbts")),
        "涨跌停明细 board_level",
    )?
    .filter(|level| *level > 0);
    Ok(LadderRow {
        trade_date: trade_date.clone(),
        full_code: format!("{exchange}{code}"),
        name: name.to_owned(),
        limit_type,
        board_level,
    })
}

fn bump_max_date(max_date: &mut Option<String>, date: &str) {
    if max_date.as_deref().is_none_or(|current| date > current) {
        *max_date = Some(date.to_owned());
    }
}

fn parse_f10_inner(value: &Value, require_summary: bool) -> Result<LadderData, ApiError> {
    if let Some(code) = value.get("error_code").and_then(Value::as_i64) {
        if code != 0 {
            return Err(invalid(format!("涨跌停接口 error_code={code}")));
        }
    }
    let rows = value
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("涨跌停响应缺少 rows 数组"))?;
    let summary = match value.get("summary") {
        Some(Value::Array(items)) => items.as_slice(),
        None | Some(Value::Null) if !require_summary => &[],
        _ => {
            return Err(invalid(
                "涨跌停响应缺少 summary 数组（include_summary 未返回）",
            ));
        }
    };

    let mut ladder = LadderData::default();
    for row in rows {
        let parsed = parse_ladder_row(row)?;
        bump_max_date(&mut ladder.max_date, &parsed.trade_date);
        ladder
            .rows_by_date
            .entry(parsed.trade_date.clone())
            .or_default()
            .insert(parsed.full_code.clone(), parsed);
    }
    for row in summary {
        let date_value = row
            .get("N001")
            .or_else(|| row.get("t001"))
            .or_else(|| raw_field(row, "N001"))
            .or_else(|| raw_field(row, "t001"));
        let trade_date =
            parse_date_value(date_value).ok_or_else(|| invalid("涨跌停概况缺少有效交易日"))?;
        let up_count = i64_field(
            row.get("N002").or_else(|| raw_field(row, "N002")),
            "概况 N002",
        )?;
        let down_count = i64_field(
            row.get("N003").or_else(|| raw_field(row, "N003")),
            "概况 N003",
        )?;
        let today_amount = f64_field(
            row.get("N007").or_else(|| raw_field(row, "N007")),
            "概况 N007",
        )?;
        if up_count.is_some_and(|count| count < 0) || down_count.is_some_and(|count| count < 0) {
            return Err(invalid("涨跌停概况的涨跌家数为负数"));
        }
        if today_amount.is_some_and(|amount| amount < 0.0) {
            return Err(invalid("涨跌停概况的成交额为负数"));
        }
        bump_max_date(&mut ladder.max_date, &trade_date);
        ladder.summaries.insert(
            trade_date,
            SummaryRow {
                up_count,
                down_count,
                today_amount,
            },
        );
    }
    Ok(ladder)
}

fn parse_f10(value: &Value) -> Result<LadderData, ApiError> {
    parse_f10_inner(value, true)
}

pub(crate) fn parse_f10_historical(value: &Value) -> Result<LadderData, ApiError> {
    parse_f10_inner(value, false)
}

pub(crate) fn parse_index_series(value: &Value) -> Result<Vec<KlineRow>, ApiError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid("bars.get 指数响应不是对象"))?;
    let series = map
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(INDEX_CODE))
        .map(|(_, series)| series)
        .or_else(|| (map.len() == 1).then(|| map.values().next()).flatten())
        .ok_or_else(|| invalid("bars.get 指数响应缺少指数代码"))?;
    let bars = series
        .get("bars")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("bars.get 指数响应缺少 bars 数组"))?;
    let mut by_date = BTreeMap::new();
    for bar in bars {
        let stamp = bar
            .get("time")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("指数 K 线缺少 time"))?;
        let date_text = stamp
            .get(..10)
            .ok_or_else(|| invalid("指数 K 线 time 格式无效"))?;
        let trade_date =
            canonical_date(date_text).ok_or_else(|| invalid("指数 K 线 time 不是有效日期"))?;
        let open = positive_field(bar.get("open"), "指数 K 线 open")?;
        let high = positive_field(bar.get("high"), "指数 K 线 high")?;
        let low = positive_field(bar.get("low"), "指数 K 线 low")?;
        let close = positive_field(bar.get("close"), "指数 K 线 close")?;
        if let (Some(high), Some(low)) = (high, low) {
            if high + 1e-9 < low {
                return Err(invalid("指数 K 线 high 低于 low"));
            }
        }
        let volume = non_negative_field(
            bar.get("volume_lots").or_else(|| bar.get("volume")),
            "指数 K 线 volume",
        )?;
        let amount = non_negative_field(bar.get("amount"), "指数 K 线 amount")?;
        by_date.insert(
            trade_date.clone(),
            KlineRow {
                code: INDEX_CODE.to_owned(),
                source: FACTS_SYNC_INDEX_SOURCE.to_owned(),
                period: "day".to_owned(),
                adjust: "none".to_owned(),
                trade_date,
                open,
                high,
                low,
                close,
                volume,
                amount,
            },
        );
    }
    Ok(by_date.into_values().collect())
}

fn parse_index_bars(value: &Value) -> Result<Vec<KlineRow>, ApiError> {
    let all = parse_index_series(value)?;
    if all.len() < 2 {
        return Err(invalid("指数日线不足 2 根，无法确定目标交易日与前收"));
    }
    let start = all.len() - 2;
    let latest = all[start..].to_vec();
    for (label, bar) in [("前一交易日", &latest[0]), ("目标交易日", &latest[1])] {
        if bar.open.is_none() || bar.high.is_none() || bar.low.is_none() || bar.close.is_none() {
            return Err(invalid(format!("{label}指数日线 OHLC 不完整")));
        }
    }
    Ok(latest)
}

fn parse_stock_list(value: &Value) -> Result<Vec<StockInfo>, ApiError> {
    let rows = value
        .as_array()
        .ok_or_else(|| invalid("codes.latest_stock_list 返回不是数组"))?;
    let mut stocks = BTreeMap::new();
    for row in rows {
        let category = row
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if category != "a_share" {
            continue;
        }
        let exchange = str_required(row.get("exchange"), "股票列表 exchange")?.to_ascii_lowercase();
        if !matches!(exchange.as_str(), "sh" | "sz" | "bj") {
            return Err(invalid(format!("股票列表 exchange 未知：{exchange}")));
        }
        let code = str_required(row.get("code"), "股票列表 code")?;
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid("股票列表 code 不是六位代码"));
        }
        let name = str_required(row.get("name"), "股票列表 name")?;
        let full_code = format!("{exchange}{code}");
        stocks.insert(
            full_code.clone(),
            StockInfo {
                full_code,
                name: name.to_owned(),
            },
        );
    }
    if stocks.is_empty() {
        return Err(invalid("股票列表没有 A 股"));
    }
    Ok(stocks.into_values().collect())
}

fn parse_legacy_suspended_into(
    value: &Value,
    suspended: &mut BTreeSet<String>,
) -> Result<(), ApiError> {
    let rows = value
        .as_array()
        .ok_or_else(|| invalid("quotes.legacy 返回不是数组"))?;
    for row in rows {
        let status = row
            .get("trading_status_raw")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid("quotes.legacy 行缺少 trading_status_raw"))?;
        if status & 0x20 == 0 {
            continue;
        }
        let exchange = str_required(row.get("exchange"), "quotes.legacy exchange")?
            .trim()
            .to_ascii_lowercase();
        if !matches!(exchange.as_str(), "sh" | "sz" | "bj") {
            return Err(invalid(format!("quotes.legacy exchange 未知：{exchange}")));
        }
        let code = str_required(row.get("code"), "quotes.legacy code")?;
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid("quotes.legacy code 不是六位代码"));
        }
        suspended.insert(format!("{exchange}{code}"));
    }
    Ok(())
}

fn parse_snapshots_into(
    value: &Value,
    snapshots: &mut BTreeMap<String, QuoteRow>,
) -> Result<(), ApiError> {
    let rows = value
        .as_array()
        .ok_or_else(|| invalid("quotes.get_snapshots 返回不是数组"))?;
    for row in rows {
        let Some(exchange) = row.get("exchange").and_then(Value::as_str) else {
            continue;
        };
        let Some(code) = row.get("code").and_then(Value::as_str) else {
            continue;
        };
        let exchange = exchange.trim().to_ascii_lowercase();
        let code = code.trim();
        if !matches!(exchange.as_str(), "sh" | "sz" | "bj")
            || code.len() != 6
            || !code.bytes().all(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        let last_price = f64_field(row.get("last_price"), "快照 last_price")?;
        let high_price = f64_field(row.get("high_price"), "快照 high_price")?;
        let pre_close_price = f64_field(row.get("pre_close_price"), "快照 pre_close_price")?;
        snapshots.insert(
            format!("{exchange}{code}"),
            QuoteRow {
                last_price,
                high_price,
                pre_close_price,
            },
        );
    }
    Ok(())
}

pub(crate) fn find_series<'a>(
    map: &'a serde_json::Map<String, Value>,
    code: &str,
) -> Option<&'a Value> {
    map.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(code))
        .map(|(_, series)| series)
        .or_else(|| {
            map.iter()
                .find(|(_, series)| {
                    series
                        .get("exchange")
                        .and_then(Value::as_str)
                        .zip(series.get("code").and_then(Value::as_str))
                        .is_some_and(|(exchange, number)| {
                            format!("{}{}", exchange.to_ascii_lowercase(), number)
                                .eq_ignore_ascii_case(code)
                        })
                })
                .map(|(_, series)| series)
        })
}

fn parse_yizi_bars(
    value: &Value,
    codes: &[String],
    previous_date: &str,
) -> Result<BTreeMap<String, Option<bool>>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| "bars.get 响应不是代码映射".to_owned())?;
    let mut out = BTreeMap::new();
    for code in codes {
        let mut flag = None;
        if let Some(series) = find_series(map, code) {
            if let Some(bars) = series.get("bars").and_then(Value::as_array) {
                for bar in bars {
                    let date = bar
                        .get("time")
                        .and_then(Value::as_str)
                        .and_then(|stamp| stamp.get(..10));
                    if date != Some(previous_date) {
                        continue;
                    }
                    let number = |name: &str| {
                        bar.get(name)
                            .and_then(Value::as_f64)
                            .filter(|value| value.is_finite() && *value > 0.0)
                    };
                    if let (Some(open), Some(high), Some(low), Some(close)) = (
                        number("open"),
                        number("high"),
                        number("low"),
                        number("close"),
                    ) {
                        flag = Some(
                            (open - high).abs() <= YIZI_EPSILON
                                && (high - low).abs() <= YIZI_EPSILON
                                && (low - close).abs() <= YIZI_EPSILON,
                        );
                    }
                    break;
                }
            }
        }
        out.insert(code.clone(), flag);
    }
    Ok(out)
}

pub(crate) async fn call_gateway<R: Rpc>(
    rpc: &R,
    method: &str,
    params: Value,
) -> Result<Value, ApiError> {
    rpc.call(method, params)
        .await
        .map_err(|error| gateway_error(method, &error))
}

async fn fetch_suspended_codes<R: Rpc>(
    rpc: &R,
    stocks: &[StockInfo],
) -> Result<BTreeSet<String>, ApiError> {
    let mut suspended = BTreeSet::new();
    for chunk in stocks.chunks(SUSPENDED_CHUNK) {
        let codes: Vec<&str> = chunk.iter().map(|stock| stock.full_code.as_str()).collect();
        let value = call_gateway(rpc, "quotes.legacy", json!({ "codes": codes })).await?;
        parse_legacy_suspended_into(&value, &mut suspended)?;
    }
    Ok(suspended)
}

async fn fetch_stock_list<R: Rpc>(rpc: &R) -> Result<Vec<StockInfo>, ApiError> {
    let mut last = String::new();
    for attempt in 0..2 {
        match rpc.call("codes.latest_stock_list", json!({})).await {
            Ok(value) => return parse_stock_list(&value),
            Err(error) => last = error,
        }
        if attempt == 0 {
            continue;
        }
    }
    Err(gateway_error("codes.latest_stock_list", &last))
}

struct MarketStatSummary {
    up_count: i64,
    down_count: i64,
    today_amount: f64,
}

fn parse_market_stat_summary(value: &Value) -> Result<MarketStatSummary, ApiError> {
    let up_count = i64_field(value.get("up_count"), "market_stat up_count")?;
    let down_count = i64_field(value.get("down_count"), "market_stat down_count")?;
    let today_amount = f64_field(value.get("total_amount"), "market_stat total_amount")?;
    match (up_count, down_count, today_amount) {
        (Some(up), Some(down), Some(amount)) if up >= 0 && down >= 0 && amount >= 0.0 => {
            Ok(MarketStatSummary {
                up_count: up,
                down_count: down,
                today_amount: amount,
            })
        }
        (Some(up), Some(down), Some(amount)) if up >= 0 && down >= 0 && amount < 0.0 => {
            Err(invalid("market_stat total_amount 为负数"))
        }
        (Some(up), Some(down), _) if up >= 0 && down >= 0 => {
            Err(invalid("helpers.market_stat 缺少 total_amount"))
        }
        _ => Err(invalid(
            "helpers.market_stat 缺少或包含非法 up_count/down_count",
        )),
    }
}

async fn fetch_index_pair<R: Rpc>(rpc: &R) -> Result<(KlineRow, KlineRow), ApiError> {
    let index_value = call_gateway(
        rpc,
        "bars.get",
        json!({
            "code": [INDEX_CODE],
            "period": "day",
            "start": 0,
            "count": 5,
            "adjust": "none",
            "kind": "index"
        }),
    )
    .await?;
    let mut index_bars = parse_index_bars(&index_value)?;
    let target = index_bars
        .pop()
        .ok_or_else(|| invalid("指数日线缺少目标交易日"))?;
    let previous = index_bars
        .pop()
        .ok_or_else(|| invalid("指数日线缺少前一交易日"))?;
    Ok((previous, target))
}

async fn fetch_inputs<R: Rpc>(rpc: &R, now: i64) -> Result<SyncInputs, ApiError> {
    let index_pair = fetch_index_pair(rpc).await?;
    fetch_inputs_with_index(rpc, now, index_pair).await
}

async fn fetch_inputs_with_index<R: Rpc>(
    rpc: &R,
    now: i64,
    index_pair: (KlineRow, KlineRow),
) -> Result<SyncInputs, ApiError> {
    let (index_previous, index_target) = index_pair;
    let previous_date = index_previous.trade_date.clone();
    let target_date = index_target.trade_date.clone();
    let today = shanghai_date(now);
    if target_date > today {
        return Err(invalid(format!(
            "指数最新交易日 {target_date} 晚于当前上海日期 {today}"
        )));
    }

    let f10_value = call_gateway(
        rpc,
        "f10.limit_up_down_list",
        json!({
            "start_date": previous_date,
            "end_date": today,
            "include_summary": true
        }),
    )
    .await?;
    let mut ladder = parse_f10(&f10_value)?;
    if let Some(max_date) = ladder.max_date.as_deref() {
        if max_date > target_date.as_str() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "gateway_index_not_settled",
                format!("指数日线最新交易日为 {target_date}，但涨跌停数据已到 {max_date}"),
            )
            .with_hint("等待指数日线更新后重试；本次未写入任何数据"));
        }
    }

    let mut diagnostics = Vec::new();
    let has_f10_summary = ladder.summaries.contains_key(&target_date);
    let missing_summary_fields = ladder.summaries.get(&target_date).is_none_or(|row| {
        row.up_count.is_none() || row.down_count.is_none() || row.today_amount.is_none()
    });
    let mut summary_source = "f10";
    if missing_summary_fields {
        match rpc.call("helpers.market_stat", json!({})).await {
            Ok(value) => match parse_market_stat_summary(&value) {
                Ok(fallback) => {
                    let entry = ladder
                        .summaries
                        .entry(target_date.clone())
                        .or_insert(SummaryRow {
                            up_count: None,
                            down_count: None,
                            today_amount: None,
                        });
                    let mut filled = false;
                    if entry.up_count.is_none() {
                        entry.up_count = Some(fallback.up_count);
                        filled = true;
                    }
                    if entry.down_count.is_none() {
                        entry.down_count = Some(fallback.down_count);
                        filled = true;
                    }
                    if entry.today_amount.is_none() {
                        entry.today_amount = Some(fallback.today_amount);
                        filled = true;
                    }
                    if filled {
                        summary_source = if has_f10_summary {
                            "f10+market_stat"
                        } else {
                            "market_stat"
                        };
                        diagnostics.push(
                            "F10 市场概况缺失或不完整，已用 helpers.market_stat 自动补全 up_count/down_count/turnover_wan_yi".to_owned(),
                        );
                    }
                }
                Err(error) => diagnostics.push(format!(
                    "helpers.market_stat 自动补全数据无效：{}",
                    error.message()
                )),
            },
            Err(error) => diagnostics.push(format!(
                "helpers.market_stat 自动补全失败：{}",
                clip(&error, 160)
            )),
        }
    }
    if !ladder.summaries.contains_key(&target_date) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "gateway_data_not_settled",
            format!("{target_date} 的涨跌停市场概况尚未返回"),
        )
        .with_hint("收盘数据可能尚未稳定，请稍后重试；本次未写入任何数据"));
    }

    let stocks = fetch_stock_list(rpc).await?;
    let suspended = fetch_suspended_codes(rpc, &stocks).await?;
    let active_codes: Vec<String> = stocks
        .iter()
        .filter(|stock| !suspended.contains(&stock.full_code))
        .map(|stock| stock.full_code.clone())
        .collect();
    if active_codes.is_empty() {
        return Err(invalid("A 股列表扣除停牌后为空"));
    }

    let mut snapshots = BTreeMap::new();
    for chunk in active_codes.chunks(SNAPSHOT_CHUNK) {
        let value = call_gateway(
            rpc,
            "quotes.get_snapshots",
            json!({"codes": chunk, "on_missing": "skip"}),
        )
        .await?;
        parse_snapshots_into(&value, &mut snapshots)?;
    }

    let mut yizi = BTreeMap::new();
    let yesterday_candidates: Vec<String> = ladder
        .rows_by_date
        .get(&previous_date)
        .map(|rows| {
            rows.values()
                .filter(|row| row.limit_type == 1 && qualifies_limit_sample(&row.name))
                .map(|row| row.full_code.clone())
                .collect()
        })
        .unwrap_or_default();
    for chunk in yesterday_candidates.chunks(YIZI_CHUNK) {
        for code in chunk {
            yizi.insert(code.clone(), None);
        }
        match rpc
            .call(
                "bars.get",
                json!({
                    "code": chunk,
                    "period": "day",
                    "start": 0,
                    "count": 2,
                    "adjust": "none",
                    "kind": "stock"
                }),
            )
            .await
        {
            Ok(value) => match parse_yizi_bars(&value, chunk, &previous_date) {
                Ok(parsed) => {
                    for (code, flag) in parsed {
                        yizi.insert(code, flag);
                    }
                }
                Err(error) => diagnostics.push(format!(
                    "昨日涨停股日线解析失败，部分一字判定缺失：{}",
                    clip(&error, 160)
                )),
            },
            Err(error) => diagnostics.push(format!(
                "昨日涨停股日线获取失败，部分一字判定缺失：{}",
                clip(&error, 160)
            )),
        }
    }

    Ok(SyncInputs {
        previous_date,
        target_date,
        index_previous,
        index_target,
        ladder,
        stocks,
        suspended,
        snapshots,
        yizi,
        summary_source,
        diagnostics,
    })
}

fn ratio_option(
    numerator: usize,
    denominator: usize,
    name: &str,
    diagnostics: &mut Vec<String>,
) -> Option<f64> {
    if denominator == 0 {
        diagnostics.push(format!("{name} 分母为 0，留空"));
        return None;
    }
    if numerator > denominator {
        diagnostics.push(format!(
            "{name} 分子大于分母（{numerator}/{denominator}），留空"
        ));
        return None;
    }
    Some(round4(numerator as f64 / denominator as f64))
}

fn mean_close_return(sample: &[&LadderRow], snapshots: &BTreeMap<String, QuoteRow>) -> Option<f64> {
    if sample.is_empty() {
        return None;
    }
    let mut total = 0.0;
    for row in sample {
        let quote = snapshots.get(&row.full_code)?;
        let pre_close = quote
            .pre_close_price
            .filter(|value| value.is_finite() && *value > 0.0)?;
        let last = quote
            .last_price
            .filter(|value| value.is_finite() && *value > 0.0)?;
        total += (last / pre_close - 1.0) * 100.0;
    }
    Some(round2(total / sample.len() as f64))
}

fn quote_complete(quote: Option<&QuoteRow>) -> bool {
    quote.is_some_and(|quote| {
        quote
            .pre_close_price
            .is_some_and(|value| value.is_finite() && value > 0.0)
            && quote
                .last_price
                .is_some_and(|value| value.is_finite() && value > 0.0)
    })
}

fn compute_fact(inputs: SyncInputs, now: i64) -> Result<ComputedSync, ApiError> {
    compute_fact_with_mode(inputs, now, FACTS_SYNC_DATA_VERSION, false)
}

pub(crate) fn compute_historical_fact(
    inputs: SyncInputs,
    now: i64,
) -> Result<ComputedSync, ApiError> {
    compute_fact_with_mode(inputs, now, FACTS_BACKFILL_DATA_VERSION, true)
}

fn compute_fact_with_mode(
    inputs: SyncInputs,
    now: i64,
    data_version: &str,
    historical: bool,
) -> Result<ComputedSync, ApiError> {
    let mut diagnostics = inputs.diagnostics;
    let target_rows: Vec<&LadderRow> = inputs
        .ladder
        .rows_by_date
        .get(&inputs.target_date)
        .map(|rows| rows.values().collect())
        .unwrap_or_default();
    let previous_rows_opt = inputs.ladder.rows_by_date.get(&inputs.previous_date);
    let previous_rows: Vec<&LadderRow> = previous_rows_opt
        .map(|rows| rows.values().collect())
        .unwrap_or_default();
    let previous_data_available =
        inputs.ladder.summaries.contains_key(&inputs.previous_date) || previous_rows_opt.is_some();

    let target_eligible: Vec<&LadderRow> = target_rows
        .iter()
        .copied()
        .filter(|row| qualifies_limit_sample(&row.name))
        .collect();
    let previous_eligible: Vec<&LadderRow> = previous_rows
        .iter()
        .copied()
        .filter(|row| qualifies_limit_sample(&row.name))
        .collect();

    let mut limit_up_count = 0_usize;
    let mut broken_count = 0_usize;
    let mut limit_down_count = 0_usize;
    let mut target_board_complete = true;
    let mut max_ladder: Option<i64> = None;
    for row in &target_eligible {
        match row.limit_type {
            1 => {
                limit_up_count += 1;
                match row.board_level {
                    Some(level) => {
                        max_ladder = Some(max_ladder.map_or(level, |current| current.max(level)));
                    }
                    None => target_board_complete = false,
                }
            }
            3 => broken_count += 1,
            0 => limit_down_count += 1,
            _ => {}
        }
    }
    let max_ladder_height = if target_board_complete {
        Some(max_ladder.unwrap_or(0))
    } else {
        diagnostics.push("当日涨停明细缺少板位，max_ladder_height 留空".to_owned());
        None
    };

    let broken_rate = if limit_up_count + broken_count > 0 {
        Some(round2(
            broken_count as f64 / (limit_up_count + broken_count) as f64 * 100.0,
        ))
    } else {
        diagnostics.push("当日涨停+炸板为 0，broken_rate 留空".to_owned());
        None
    };

    let previous_limit_up_rows: Vec<&LadderRow> = previous_eligible
        .iter()
        .copied()
        .filter(|row| row.limit_type == 1)
        .collect();
    let previous_board_complete = previous_limit_up_rows
        .iter()
        .all(|row| row.board_level.is_some());

    let (promotion_1to2, promotion_2to3) = if !previous_data_available {
        diagnostics.push("缺少上一交易日涨跌停数据，晋级率与昨日溢价留空".to_owned());
        (None, None)
    } else if !target_board_complete || !previous_board_complete {
        diagnostics.push("涨停明细缺少板位，晋级率留空".to_owned());
        (None, None)
    } else {
        let previous_board_one = previous_limit_up_rows
            .iter()
            .filter(|row| row.board_level == Some(1))
            .count();
        let previous_board_two = previous_limit_up_rows
            .iter()
            .filter(|row| row.board_level == Some(2))
            .count();
        let target_board_two = target_eligible
            .iter()
            .filter(|row| row.limit_type == 1 && row.board_level == Some(2))
            .count();
        let target_board_three = target_eligible
            .iter()
            .filter(|row| row.limit_type == 1 && row.board_level == Some(3))
            .count();
        (
            ratio_option(
                target_board_two,
                previous_board_one,
                "promotion_1to2",
                &mut diagnostics,
            ),
            ratio_option(
                target_board_three,
                previous_board_two,
                "promotion_2to3",
                &mut diagnostics,
            ),
        )
    };

    let mut yizi_detected = 0_usize;
    let mut yizi_unknown = 0_usize;
    for row in &previous_limit_up_rows {
        match inputs.yizi.get(&row.full_code) {
            Some(Some(true)) => yizi_detected += 1,
            Some(Some(false)) => {}
            _ => yizi_unknown += 1,
        }
    }
    let non_yizi_sample: Vec<&LadderRow> = previous_limit_up_rows
        .iter()
        .copied()
        .filter(|row| inputs.yizi.get(&row.full_code) == Some(&Some(false)))
        .collect();
    let lianban_sample: Vec<&LadderRow> = if previous_board_complete {
        previous_limit_up_rows
            .iter()
            .copied()
            .filter(|row| row.board_level.is_some_and(|level| level >= 2))
            .collect()
    } else {
        Vec::new()
    };

    let prev_limit_premium = if !previous_data_available {
        None
    } else if yizi_unknown > 0 {
        diagnostics.push(format!(
            "昨日涨停股有 {yizi_unknown} 只缺少一字判定，prev_limit_premium 留空"
        ));
        None
    } else if non_yizi_sample.is_empty() {
        diagnostics.push("昨日非一字涨停样本为空，prev_limit_premium 留空".to_owned());
        None
    } else if !non_yizi_sample
        .iter()
        .all(|row| quote_complete(inputs.snapshots.get(&row.full_code)))
    {
        diagnostics.push("昨日非一字涨停样本快照不完整，prev_limit_premium 留空".to_owned());
        None
    } else {
        mean_close_return(&non_yizi_sample, &inputs.snapshots)
    };

    let prev_lianban_premium = if !previous_data_available {
        None
    } else if !previous_board_complete {
        diagnostics.push("昨日涨停明细缺少板位，prev_lianban_premium 留空".to_owned());
        None
    } else if lianban_sample.is_empty() {
        diagnostics.push("昨日连板样本为空，prev_lianban_premium 留空".to_owned());
        None
    } else if !lianban_sample
        .iter()
        .all(|row| quote_complete(inputs.snapshots.get(&row.full_code)))
    {
        diagnostics.push("昨日连板样本快照不完整，prev_lianban_premium 留空".to_owned());
        None
    } else {
        mean_close_return(&lianban_sample, &inputs.snapshots)
    };

    let (big_loss_count, universe_summary) = if historical {
        diagnostics.push("历史日期无全市场历史快照/准确历史股票池，big_loss_count 留空".to_owned());
        (
            None,
            json!({
                "historical": true,
                "snapshots": inputs.snapshots.len(),
                "universe_available": false,
            }),
        )
    } else {
        let active_stocks: Vec<&StockInfo> = inputs
            .stocks
            .iter()
            .filter(|stock| !inputs.suspended.contains(&stock.full_code))
            .collect();
        let big_loss_sample: Vec<&StockInfo> = active_stocks
            .iter()
            .copied()
            .filter(|stock| !is_first_day_new(&stock.name))
            .collect();
        let missing_snapshots = big_loss_sample
            .iter()
            .filter(|stock| !inputs.snapshots.contains_key(&stock.full_code))
            .count();
        let unusable_snapshots = big_loss_sample
            .iter()
            .filter(|stock| {
                inputs.snapshots.get(&stock.full_code).is_some_and(|quote| {
                    !(quote
                        .high_price
                        .is_some_and(|value| value.is_finite() && value > 0.0)
                        && quote
                            .last_price
                            .is_some_and(|value| value.is_finite() && value > 0.0))
                })
            })
            .count();
        let big_loss_count = if missing_snapshots > 0 || unusable_snapshots > 0 {
            diagnostics.push(format!(
                "大面样本快照不完整（缺失 {missing_snapshots}、无效 {unusable_snapshots}），big_loss_count 留空"
            ));
            None
        } else {
            let count = big_loss_sample
                .iter()
                .filter(|stock| {
                    inputs
                        .snapshots
                        .get(&stock.full_code)
                        .and_then(|quote| quote.high_price.zip(quote.last_price))
                        .is_some_and(|(high, close)| {
                            high > 0.0
                                && close > 0.0
                                && (high - close) / high * 100.0 >= BIG_LOSS_DRAWDOWN_PCT - 1e-9
                        })
                })
                .count();
            Some(count as i64)
        };
        (
            big_loss_count,
            json!({
                "a_shares": inputs.stocks.len(),
                "suspended": inputs.suspended.len(),
                "active": active_stocks.len(),
                "big_loss_sample": big_loss_sample.len(),
                "snapshots": inputs.snapshots.len(),
                "missing_snapshots": missing_snapshots,
                "unusable_snapshots": unusable_snapshots,
            }),
        )
    };

    let target_summary_present = inputs.ladder.summaries.contains_key(&inputs.target_date);
    let target_summary = inputs
        .ladder
        .summaries
        .get(&inputs.target_date)
        .cloned()
        .unwrap_or_else(|| {
            if historical {
                diagnostics
                    .push("历史市场概况缺失，up_count/down_count/turnover_wan_yi 留空".to_owned());
            }
            SummaryRow {
                up_count: None,
                down_count: None,
                today_amount: None,
            }
        });
    if target_summary_present
        && (target_summary.up_count.is_none() || target_summary.down_count.is_none())
    {
        diagnostics.push("市场概况涨跌家数缺失，up_count/down_count 留空".to_owned());
    }
    if target_summary_present && target_summary.today_amount.is_none() {
        diagnostics.push("市场概况成交额缺失，turnover_wan_yi 留空".to_owned());
    }
    let up_count = target_summary.up_count;
    let down_count = target_summary.down_count;
    let breadth = up_count
        .zip(down_count)
        .and_then(|(up, down)| (up + down > 0).then_some(up as f64 / (up + down) as f64));
    let turnover_wan_yi = target_summary
        .today_amount
        .filter(|amount| amount.is_finite() && *amount >= 0.0)
        .map(|amount| round4(amount / 1_000_000_000_000.0));
    let index_pct = inputs
        .index_target
        .close
        .zip(inputs.index_previous.close)
        .filter(|(_, previous)| *previous > 0.0)
        .map(|(close, previous)| round2((close / previous - 1.0) * 100.0));
    let heat_synthetic = match (breadth, broken_rate, promotion_2to3) {
        (Some(breadth), Some(rate), Some(p23)) => {
            let acceptance = 1.0 - rate / 100.0;
            let promotion = (p23 / 0.5).min(1.0);
            Some(round2(
                (100.0 * (0.4 * breadth + 0.3 * acceptance + 0.3 * promotion)).clamp(0.0, 100.0),
            ))
        }
        _ => None,
    };

    let available_at = format!("{}T07:00:00.000Z", inputs.target_date);
    let available_epoch =
        parse_iso_utc(&available_at).ok_or_else(|| ApiError::internal("无法构造事实可用时点"))?;
    if now < available_epoch {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "gateway_data_not_settled",
            format!("{} 的事实可用时点尚未到达", inputs.target_date),
        )
        .with_hint("请在交易日收盘后重试；本次未写入任何数据"));
    }
    let fact = MarketDailyFact {
        trade_date: inputs.target_date.clone(),
        up_count,
        down_count,
        limit_up_count: Some(limit_up_count as i64),
        limit_down_count: Some(limit_down_count as i64),
        broken_count: Some(broken_count as i64),
        broken_rate,
        promotion_1to2,
        promotion_2to3,
        prev_limit_premium,
        prev_lianban_premium,
        max_ladder_height,
        big_loss_count,
        heat_synthetic,
        turnover_wan_yi,
        index_pct,
        data_version: data_version.to_owned(),
        source_run_ids: None,
        available_at,
        captured_at: format_iso_utc(now),
    };

    let inputs_summary = json!({
        "index": {
            "code": INDEX_CODE,
            "previous_trade_date": inputs.previous_date,
            "trade_date": inputs.target_date,
            "previous_close": inputs.index_previous.close,
            "close": inputs.index_target.close,
            "pct": index_pct,
        },
        "ladder": {
            "target_rows": target_rows.len(),
            "target_rows_after_exclusion": target_eligible.len(),
            "previous_rows": previous_rows.len(),
            "previous_rows_after_exclusion": previous_eligible.len(),
            "previous_data_available": previous_data_available,
            "limit_up": limit_up_count,
            "broken": broken_count,
            "limit_down": limit_down_count,
            "previous_limit_up": previous_limit_up_rows.len(),
            "yesterday_limit_up_candidates": previous_limit_up_rows.len(),
            "yesterday_yizi_detected": yizi_detected,
            "yesterday_yizi_unknown": yizi_unknown,
            "yesterday_non_yizi_sample": non_yizi_sample.len(),
            "yesterday_lianban_sample": lianban_sample.len(),
        },
        "universe": universe_summary,
        "summary_source": inputs.summary_source,
    });

    Ok(ComputedSync {
        fact,
        index_bars: vec![inputs.index_previous, inputs.index_target],
        diagnostics,
        inputs: inputs_summary,
    })
}

fn persist_computed(store: &Store, computed: ComputedSync) -> Result<Value, ApiError> {
    let existing = store
        .get_market_daily_fact(&computed.fact.trade_date)
        .map_err(store_error)?;
    let created = existing.is_none();
    let fact = computed.fact;
    let index_bars = computed.index_bars;
    store
        .write_batch(|batch| {
            batch.upsert_market_daily_fact(&fact)?;
            batch.upsert_klines(&index_bars, None)?;
            Ok(())
        })
        .map_err(store_error)?;

    let missing_core_fields: Vec<&str> = fact.missing_core_fields();
    let index_dates: Vec<String> = index_bars
        .iter()
        .map(|bar| bar.trade_date.clone())
        .collect();
    let previous_trade_date = index_dates
        .first()
        .cloned()
        .unwrap_or_else(|| fact.trade_date.clone());
    let created_count = usize::from(created);
    let updated_count = usize::from(!created);
    Ok(json!({
        "source": FACTS_SYNC_SOURCE,
        "trade_date": fact.trade_date,
        "previous_trade_date": previous_trade_date,
        "fact": fact,
        "facts_imported": 1,
        "facts_created": created_count,
        "facts_updated": updated_count,
        "trade_dates": [fact.trade_date],
        "index_bars_imported": index_bars.len(),
        "index_dates": index_dates,
        "missing_core_fields": missing_core_fields,
        "diagnostics": computed.diagnostics,
        "inputs": computed.inputs,
        "available_at": fact.available_at,
        "captured_at": fact.captured_at,
        "data_version": fact.data_version,
        "policy": {
            "gateway_sync": true,
            "affects_rules": false,
            "external_model": false,
            "orders": false,
            "session_gate": true,
            "writes": ["market_daily_fact", "sh000001:kline_bars"],
            "boundary": FACTS_SYNC_BOUNDARY,
        },
        "disclaimer": FACTS_SYNC_DISCLAIMER,
    }))
}

pub async fn sync_payload<R: Rpc>(
    store: &Arc<Store>,
    rpc: &R,
    now: i64,
) -> Result<Value, ApiError> {
    session_gate(now)?;
    let inputs = fetch_inputs(rpc, now).await?;
    let computed = compute_fact(inputs, now)?;
    let store = Arc::clone(store);
    tokio::task::spawn_blocking(move || persist_computed(&store, computed))
        .await
        .map_err(|error| ApiError::internal(format!("T1 事实汇总落库任务失败：{error}")))?
}

async fn existing_gateway_fact(store: &Arc<Store>, trade_date: &str) -> Result<bool, ApiError> {
    let store = Arc::clone(store);
    let trade_date = trade_date.to_owned();
    let existing = tokio::task::spawn_blocking(move || store.get_market_daily_fact(&trade_date))
        .await
        .map_err(|error| ApiError::internal(format!("T1 事实检查任务失败：{error}")))?
        .map_err(store_error)?;
    Ok(existing.is_some_and(|fact| fact.data_version == FACTS_SYNC_DATA_VERSION))
}

/// Scheduler entry point: same computation and audit as the manual route, but
/// skips a trade date that already has a gateway-synced fact. The check is
/// persisted in the fact row itself, so a restart stays idempotent.
pub(crate) async fn scheduled_sync_with<R: Rpc>(
    state: &ConsoleState,
    rpc: &R,
    now: i64,
) -> Result<Option<Value>, ApiError> {
    session_gate(now)?;
    let index_pair = fetch_index_pair(rpc).await?;
    let target_date = index_pair.1.trade_date.clone();
    let store = state.store_handle();
    if existing_gateway_fact(&store, &target_date).await? {
        return Ok(None);
    }
    let inputs = fetch_inputs_with_index(rpc, now, index_pair).await?;
    let computed = compute_fact(inputs, now)?;
    let store = Arc::clone(&store);
    let payload = tokio::task::spawn_blocking(move || persist_computed(&store, computed))
        .await
        .map_err(|error| ApiError::internal(format!("T1 事实汇总落库任务失败：{error}")))??;
    let detail = json!({
        "trade_date": payload["trade_date"],
        "source": payload["source"],
        "facts": payload["facts_imported"],
        "facts_created": payload["facts_created"],
        "facts_updated": payload["facts_updated"],
        "index_bars": payload["index_bars_imported"],
        "missing_core_fields": payload["missing_core_fields"],
        "diagnostics": payload["diagnostics"],
        "inputs": payload["inputs"],
        "trigger": "schedule",
    });
    audit(
        state,
        "system",
        "decision.fact.sync",
        "market_daily_fact",
        detail,
        None,
    );
    Ok(Some(payload))
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/decision/facts/sync", post(sync_facts))
}

async fn sync_facts(State(state): State<Arc<ConsoleState>>) -> Response {
    let now = now_epoch();
    let rpc = state.rpc();
    match sync_with(&state, &rpc, now).await {
        Ok(payload) => Json(payload).into_response(),
        Err(error) => error.into_response(),
    }
}

pub(crate) async fn sync_with<R: Rpc>(
    state: &ConsoleState,
    rpc: &R,
    now: i64,
) -> Result<Value, ApiError> {
    let store = state.store_handle();
    let payload = sync_payload(&store, rpc, now).await?;
    let actor = require_actor();
    let detail = json!({
        "trade_date": payload["trade_date"],
        "source": payload["source"],
        "facts": payload["facts_imported"],
        "facts_created": payload["facts_created"],
        "facts_updated": payload["facts_updated"],
        "index_bars": payload["index_bars_imported"],
        "missing_core_fields": payload["missing_core_fields"],
        "diagnostics": payload["diagnostics"],
        "inputs": payload["inputs"],
    });
    audit(
        state,
        &actor,
        "decision.fact.sync",
        "market_daily_fact",
        detail,
        None,
    );
    Ok(payload)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::Mutex;
    use std::time::Duration;

    use crate::collect::RpcFuture;

    use super::*;

    const TARGET: &str = "2026-04-02";
    const PREVIOUS: &str = "2026-04-01";
    const NOW: &str = "2026-04-02T08:00:00Z";

    fn fixture_index_response() -> Value {
        let bars = json!([
            {
                "time": "2026-03-31T15:00:00+08:00",
                "open": 2980.0,
                "high": 3000.0,
                "low": 2970.0,
                "close": 2990.0,
                "volume_lots": 900.0,
                "amount": 2.8e11
            },
            {
                "time": "2026-04-01T15:00:00+08:00",
                "open": 2990.0,
                "high": 3010.0,
                "low": 2980.0,
                "close": 3000.0,
                "volume_lots": 1000.0,
                "amount": 3.0e11
            },
            {
                "time": "2026-04-02T15:00:00+08:00",
                "open": 2995.0,
                "high": 3000.0,
                "low": 2960.0,
                "close": 2976.0,
                "volume_lots": 1100.0,
                "amount": 3.2e11
            }
        ]);
        json!({
            INDEX_CODE: {
                "exchange": "sh",
                "code": "000001",
                "period_name": "day",
                "adjust_mode": "none",
                "bars": bars
            }
        })
    }

    fn ladder_row(
        date: &str,
        code: &str,
        market_id: i64,
        name: &str,
        limit_type: i64,
        board_level: Option<i64>,
    ) -> Value {
        let compact = date.replace('-', "");
        json!({
            "trading_date": format!("{}月{}日", &date[5..7], &date[8..10]),
            "trading_date_value": compact,
            "board_level": board_level,
            "highest_board_level": 3,
            "code": code,
            "market_id": market_id,
            "name": name,
            "limit_type": limit_type,
            "raw": {
                "rqex": compact,
                "ZQDM": code,
                "SC": market_id,
                "ZQJC": name,
                "ztlb": limit_type
            }
        })
    }

    fn fixture_f10_response() -> Value {
        let rows = json!([
            ladder_row(PREVIOUS, "000001", 0, "甲科技", 1, Some(1)),
            ladder_row(PREVIOUS, "600001", 1, "乙电子", 1, Some(1)),
            ladder_row(PREVIOUS, "000002", 0, "丙材料", 1, Some(2)),
            ladder_row(PREVIOUS, "600002", 1, "丁能源", 1, Some(2)),
            ladder_row(PREVIOUS, "000003", 0, "ST风险", 1, Some(1)),
            ladder_row(PREVIOUS, "600003", 1, "N新股", 1, Some(1)),
            ladder_row(TARGET, "000004", 0, "戊制造", 1, Some(2)),
            ladder_row(TARGET, "600004", 1, "己医药", 1, Some(2)),
            ladder_row(TARGET, "000005", 0, "庚汽车", 1, Some(3)),
            ladder_row(TARGET, "600005", 1, "辛金融", 1, Some(1)),
            ladder_row(TARGET, "000006", 0, "壬农业", 3, None),
            ladder_row(TARGET, "600006", 1, "癸地产", 0, None),
            ladder_row(TARGET, "000007", 0, "ST退市", 1, Some(1)),
            ladder_row(TARGET, "600007", 1, "N首日", 1, Some(1))
        ]);
        let summary = json!([
            {"N001": "20260401", "N002": 2800, "N003": 2200, "N007": 1.6e12},
            {"N001": "20260402", "N002": 3000, "N003": 2000, "N007": 1.8e12}
        ]);
        json!({
            "entry": "CWServ.cfg_fx_lbtt",
            "error_code": 0,
            "start_date": "20260401",
            "end_date": "20260402",
            "rows": rows,
            "summary": summary
        })
    }

    fn stock(exchange: &str, code: &str, name: &str) -> Value {
        json!({
            "exchange": exchange,
            "market_id": if exchange == "sh" { 1 } else { 0 },
            "code": code,
            "name": name,
            "category": "a_share",
            "board": "sse_main"
        })
    }

    fn fixture_market_stat_response() -> Value {
        json!({
            "up_count": 3100,
            "down_count": 1900,
            "neutral_count": 100,
            "suspended_count": 10,
            "total_count": 5110,
            "total_amount": 1.9e12,
            "total_volume": 1000.0,
            "total_market_cap": 5.0e13,
            "limit_up_count": 4,
            "limit_down_count": 1
        })
    }

    fn fixture_stock_list_response() -> Value {
        json!([
            stock("sz", "000001", "甲科技"),
            stock("sh", "600001", "乙电子"),
            stock("sz", "000002", "丙材料"),
            stock("sh", "600002", "丁能源"),
            stock("sz", "000004", "戊制造"),
            stock("sh", "600004", "己医药"),
            stock("sz", "000005", "庚汽车"),
            stock("sh", "600005", "辛金融"),
            stock("sz", "000006", "壬农业"),
            stock("sh", "600006", "癸地产"),
            stock("sz", "000010", "大面甲"),
            stock("sz", "000011", "大面乙"),
            stock("sz", "000012", "小面丙"),
            stock("sz", "000013", "ST大面"),
            stock("sh", "600010", "N大面"),
            stock("sh", "600011", "停牌股")
        ])
    }

    fn fixture_legacy_quotes_response(codes: &[String]) -> Value {
        Value::Array(
            codes
                .iter()
                .map(|full_code| {
                    let (exchange, code) = full_code.split_at(2);
                    json!({
                        "exchange": exchange,
                        "code": code,
                        "trading_status_raw": if full_code == "sh600011" { 32 } else { 0 }
                    })
                })
                .collect(),
        )
    }

    fn snapshot(exchange: &str, code: &str, pre_close: f64, last: f64, high: f64) -> Value {
        json!({
            "exchange": exchange,
            "market_id": if exchange == "sh" { 1 } else { 0 },
            "code": code,
            "last_price": last,
            "open_price": pre_close,
            "high_price": high,
            "low_price": last.min(high),
            "pre_close_price": pre_close,
            "total_hand": 1000,
            "amount": 1000.0
        })
    }

    fn fixture_snapshots_response() -> Value {
        json!([
            snapshot("sz", "000001", 10.0, 10.2, 10.3),
            snapshot("sh", "600001", 20.0, 22.0, 22.0),
            snapshot("sz", "000002", 30.0, 31.2, 31.5),
            snapshot("sh", "600002", 40.0, 39.2, 40.0),
            snapshot("sz", "000004", 50.0, 50.0, 50.5),
            snapshot("sh", "600004", 60.0, 60.5, 60.5),
            snapshot("sz", "000005", 70.0, 70.7, 71.0),
            snapshot("sh", "600005", 80.0, 80.0, 80.5),
            snapshot("sz", "000006", 90.0, 85.0, 90.0),
            snapshot("sh", "600006", 100.0, 90.8, 95.0),
            snapshot("sz", "000010", 10.0, 8.9, 10.0),
            snapshot("sz", "000011", 10.0, 9.0, 10.0),
            snapshot("sz", "000012", 10.0, 9.01, 10.0),
            snapshot("sz", "000013", 10.0, 8.8, 10.0),
            snapshot("sh", "600010", 10.0, 8.0, 10.0)
        ])
    }

    fn fixture_yizi_response(codes: &[String]) -> Value {
        let all = [
            (
                "sz000001",
                "2026-04-01T15:00:00+08:00",
                10.0,
                10.2,
                9.9,
                10.1,
            ),
            (
                "sh600001",
                "2026-04-01T15:00:00+08:00",
                22.0,
                22.0,
                22.0,
                22.0,
            ),
            (
                "sz000002",
                "2026-04-01T15:00:00+08:00",
                30.5,
                31.0,
                30.2,
                31.2,
            ),
            (
                "sh600002",
                "2026-04-01T15:00:00+08:00",
                40.0,
                40.0,
                40.0,
                40.0,
            ),
        ];
        let mut map = serde_json::Map::new();
        for (code, time, open, high, low, close) in all {
            if codes.iter().any(|wanted| wanted.eq_ignore_ascii_case(code)) {
                map.insert(
                    code.to_owned(),
                    json!({
                        "exchange": &code[..2],
                        "code": &code[2..],
                        "bars": [{
                            "time": time,
                            "open": open,
                            "high": high,
                            "low": low,
                            "close": close,
                            "volume_lots": 100.0,
                            "amount": 1000.0
                        }]
                    }),
                );
            }
        }
        Value::Object(map)
    }

    fn inputs_from_fixtures() -> SyncInputs {
        let index_bars = parse_index_bars(&fixture_index_response()).unwrap();
        let ladder = parse_f10(&fixture_f10_response()).unwrap();
        let stocks = parse_stock_list(&fixture_stock_list_response()).unwrap();
        let stock_codes: Vec<String> = stocks.iter().map(|stock| stock.full_code.clone()).collect();
        let mut suspended = BTreeSet::new();
        parse_legacy_suspended_into(
            &fixture_legacy_quotes_response(&stock_codes),
            &mut suspended,
        )
        .unwrap();
        let mut snapshots = BTreeMap::new();
        parse_snapshots_into(&fixture_snapshots_response(), &mut snapshots).unwrap();
        let candidate_codes: Vec<String> = ladder
            .rows_by_date
            .get(PREVIOUS)
            .map(|rows| {
                rows.values()
                    .filter(|row| row.limit_type == 1 && qualifies_limit_sample(&row.name))
                    .map(|row| row.full_code.clone())
                    .collect()
            })
            .unwrap_or_default();
        let yizi = parse_yizi_bars(
            &fixture_yizi_response(&candidate_codes),
            &candidate_codes,
            PREVIOUS,
        )
        .unwrap();
        SyncInputs {
            previous_date: PREVIOUS.to_owned(),
            target_date: TARGET.to_owned(),
            index_previous: index_bars[0].clone(),
            index_target: index_bars[1].clone(),
            ladder,
            stocks,
            suspended,
            snapshots,
            yizi,
            summary_source: "f10",
            diagnostics: Vec::new(),
        }
    }

    fn now_epoch() -> i64 {
        parse_iso_utc(NOW).unwrap()
    }

    #[test]
    fn session_gate_rejects_open_market_and_allows_settled_windows() {
        let open = parse_iso_utc("2026-04-02T01:30:00Z").unwrap(); // 09:30 Shanghai Thursday
        let err = session_gate(open).unwrap_err();
        assert_eq!(err.status(), StatusCode::CONFLICT);
        assert_eq!(err.code(), "market_session_open");

        let auction = parse_iso_utc("2026-04-02T01:15:00Z").unwrap();
        assert!(session_gate(auction).is_err());
        let lunch = parse_iso_utc("2026-04-02T04:00:00Z").unwrap();
        assert!(session_gate(lunch).is_err());
        let settled = parse_iso_utc("2026-04-02T07:05:00Z").unwrap();
        assert!(session_gate(settled).is_ok());
        let pre_open = parse_iso_utc("2026-04-02T01:14:59Z").unwrap();
        assert!(session_gate(pre_open).is_ok());
        let saturday = parse_iso_utc("2026-04-04T02:00:00Z").unwrap();
        assert!(session_gate(saturday).is_ok());
    }

    #[test]
    fn computes_full_fact_from_documented_definitions() {
        let computed = compute_fact(inputs_from_fixtures(), now_epoch()).unwrap();
        assert!(
            computed.diagnostics.is_empty(),
            "{:?}",
            computed.diagnostics
        );
        let fact = &computed.fact;
        assert_eq!(fact.trade_date, TARGET);
        assert_eq!(fact.up_count, Some(3000));
        assert_eq!(fact.down_count, Some(2000));
        assert_eq!(fact.limit_up_count, Some(4));
        assert_eq!(fact.limit_down_count, Some(1));
        assert_eq!(fact.broken_count, Some(1));
        assert_eq!(fact.broken_rate, Some(20.0));
        assert_eq!(fact.promotion_1to2, Some(1.0));
        assert_eq!(fact.promotion_2to3, Some(0.5));
        assert_eq!(fact.prev_limit_premium, Some(3.0));
        assert_eq!(fact.prev_lianban_premium, Some(1.0));
        assert_eq!(fact.max_ladder_height, Some(3));
        assert_eq!(fact.big_loss_count, Some(3));
        assert_eq!(fact.heat_synthetic, Some(78.0));
        assert_eq!(fact.turnover_wan_yi, Some(1.8));
        assert_eq!(fact.index_pct, Some(-0.8));
        assert_eq!(fact.data_version, FACTS_SYNC_DATA_VERSION);
        assert_eq!(fact.source_run_ids, None);
        assert_eq!(fact.available_at, "2026-04-02T07:00:00.000Z");
        assert_eq!(fact.captured_at, "2026-04-02T08:00:00.000Z");
        assert!(fact.missing_core_fields().is_empty());

        assert_eq!(computed.index_bars.len(), 2);
        assert_eq!(computed.index_bars[0].trade_date, PREVIOUS);
        assert_eq!(computed.index_bars[1].trade_date, TARGET);
        assert_eq!(computed.index_bars[1].source, FACTS_SYNC_INDEX_SOURCE);
        assert_eq!(computed.index_bars[1].close, Some(2976.0));
        assert_eq!(computed.inputs["ladder"]["yesterday_yizi_detected"], 2);
        assert_eq!(computed.inputs["ladder"]["yesterday_yizi_unknown"], 0);
        assert_eq!(computed.inputs["ladder"]["yesterday_non_yizi_sample"], 2);
        assert_eq!(computed.inputs["ladder"]["yesterday_lianban_sample"], 2);
        assert_eq!(computed.inputs["universe"]["active"], 15);
        assert_eq!(computed.inputs["universe"]["snapshots"], 15);

        let persisted = persist_computed(
            &Store::open_in_memory().unwrap(),
            compute_fact(inputs_from_fixtures(), now_epoch()).unwrap(),
        )
        .unwrap();
        assert_eq!(persisted["facts_created"], 1);
        assert_eq!(persisted["facts_updated"], 0);
        assert_eq!(persisted["index_bars_imported"], 2);
        assert_eq!(persisted["policy"]["gateway_sync"], true);
        assert_eq!(persisted["source"], FACTS_SYNC_SOURCE);
    }

    #[test]
    fn leaves_incomplete_inputs_null_instead_of_filling() {
        let mut inputs = inputs_from_fixtures();
        inputs.snapshots.remove("sz000010");
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.big_loss_count, None);
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("大面样本快照不完整")));

        let mut inputs = inputs_from_fixtures();
        inputs.snapshots.get_mut("sz000010").unwrap().last_price = Some(0.0);
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.big_loss_count, None);
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("无效 1")));

        let mut inputs = inputs_from_fixtures();
        inputs.yizi.remove("sz000001");
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.prev_limit_premium, None);
        assert_eq!(computed.fact.prev_lianban_premium, Some(1.0));
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("prev_limit_premium 留空")));

        let mut inputs = inputs_from_fixtures();
        inputs.ladder.rows_by_date.remove(PREVIOUS);
        inputs.ladder.summaries.remove(PREVIOUS);
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.promotion_1to2, None);
        assert_eq!(computed.fact.promotion_2to3, None);
        assert_eq!(computed.fact.prev_limit_premium, None);
        assert_eq!(computed.fact.prev_lianban_premium, None);
        assert_eq!(computed.fact.max_ladder_height, Some(3));
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("缺少上一交易日涨跌停数据")));

        let mut inputs = inputs_from_fixtures();
        inputs.ladder.rows_by_date.remove(TARGET);
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.limit_up_count, Some(0));
        assert_eq!(computed.fact.broken_count, Some(0));
        assert_eq!(computed.fact.broken_rate, None);
        assert_eq!(computed.fact.max_ladder_height, Some(0));
        assert_eq!(computed.fact.promotion_1to2, Some(0.0));
        assert_eq!(computed.fact.promotion_2to3, Some(0.0));
        assert_eq!(computed.fact.heat_synthetic, None);

        let mut inputs = inputs_from_fixtures();
        let summary = inputs.ladder.summaries.get_mut(TARGET).unwrap();
        summary.up_count = None;
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.up_count, None);
        assert_eq!(computed.fact.heat_synthetic, None);
        assert!(computed.fact.missing_core_fields().contains(&"up_count"));
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("市场概况涨跌家数缺失")));

        let mut inputs = inputs_from_fixtures();
        let summary = inputs.ladder.summaries.get_mut(TARGET).unwrap();
        summary.today_amount = None;
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.turnover_wan_yi, None);
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("市场概况成交额缺失")));
    }

    #[test]
    fn rejects_future_ratio_and_bad_gateway_shapes() {
        let mut inputs = inputs_from_fixtures();
        // Keep only one previous board-1 stock while target still has two board-2 stocks.
        let previous = inputs.ladder.rows_by_date.get_mut(PREVIOUS).unwrap();
        previous.retain(|_, row| row.full_code == "sh600001");
        let computed = compute_fact(inputs, now_epoch()).unwrap();
        assert_eq!(computed.fact.promotion_1to2, None);
        assert!(computed
            .diagnostics
            .iter()
            .any(|line| line.contains("分子大于分母")));

        assert!(parse_index_bars(&json!({"sh000001": {"bars": []}})).is_err());
        assert!(parse_f10(&json!({"rows": [], "error_code": 7, "summary": []})).is_err());
        assert!(parse_f10(&json!({"rows": [], "summary": "bad"})).is_err());
        assert!(parse_legacy_suspended_into(
            &json!([{"exchange": "sh", "code": "600011"}]),
            &mut BTreeSet::new()
        )
        .is_err());
        assert!(parse_legacy_suspended_into(
            &json!([{"exchange": "hk", "code": "00700", "trading_status_raw": 32}]),
            &mut BTreeSet::new()
        )
        .is_err());
    }

    struct MockRpc<F> {
        calls: Arc<Mutex<Vec<(String, Value)>>>,
        handler: F,
    }

    impl<F> Rpc for MockRpc<F>
    where
        F: Fn(&str, &Value) -> Result<Value, String> + Send + Sync,
    {
        fn call(&self, method: &str, params: Value) -> RpcFuture<'_> {
            let result = (self.handler)(method, &params);
            self.calls.lock().unwrap().push((method.to_owned(), params));
            Box::pin(async move { result })
        }
    }

    fn mock_rpc<F>(handler: F) -> MockRpc<F>
    where
        F: Fn(&str, &Value) -> Result<Value, String> + Send + Sync,
    {
        MockRpc {
            calls: Arc::new(Mutex::new(Vec::new())),
            handler,
        }
    }

    fn fixture_gateway(method: &str, params: &Value) -> Result<Value, String> {
        match method {
            "bars.get" => {
                if params.get("kind").and_then(Value::as_str) == Some("index") {
                    Ok(fixture_index_response())
                } else {
                    let codes: Vec<String> = params
                        .get("code")
                        .and_then(Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(|value| value.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    Ok(fixture_yizi_response(&codes))
                }
            }
            "f10.limit_up_down_list" => Ok(fixture_f10_response()),
            "codes.latest_stock_list" => Ok(fixture_stock_list_response()),
            "quotes.legacy" => {
                let codes: Vec<String> = params
                    .get("codes")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(|value| value.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(fixture_legacy_quotes_response(&codes))
            }
            "quotes.get_snapshots" => Ok(fixture_snapshots_response()),
            "helpers.market_stat" => Ok(fixture_market_stat_response()),
            other => Err(format!("unexpected method: {other}")),
        }
    }

    async fn wait_for_audit(store: &Store, action: &str) -> Vec<etdx_store::AuditEntry> {
        for _ in 0..50 {
            let entries = store.recent_audit(50).unwrap();
            if entries.iter().any(|entry| entry.action == action) {
                return entries;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        store.recent_audit(50).unwrap()
    }

    #[tokio::test]
    async fn sync_route_writes_fact_index_bars_and_audit() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let now = now_epoch();

        let payload = sync_with(&state, &rpc, now).await.unwrap();
        assert_eq!(payload["source"], FACTS_SYNC_SOURCE);
        assert_eq!(payload["trade_date"], TARGET);
        assert_eq!(payload["previous_trade_date"], PREVIOUS);
        assert_eq!(payload["facts_imported"], 1);
        assert_eq!(payload["facts_created"], 1);
        assert_eq!(payload["facts_updated"], 0);
        assert_eq!(payload["index_bars_imported"], 2);
        assert_eq!(payload["index_dates"], json!([PREVIOUS, TARGET]));
        assert_eq!(payload["missing_core_fields"], json!([]));
        assert_eq!(payload["diagnostics"], json!([]));
        assert_eq!(payload["fact"]["trade_date"], TARGET);
        assert_eq!(payload["fact"]["broken_rate"], 20.0);
        assert_eq!(payload["fact"]["prev_limit_premium"], 3.0);
        assert_eq!(payload["fact"]["prev_lianban_premium"], 1.0);
        assert_eq!(payload["fact"]["big_loss_count"], 3);
        assert_eq!(payload["policy"]["gateway_sync"], true);
        assert_eq!(payload["policy"]["affects_rules"], false);
        assert_eq!(payload["policy"]["orders"], false);

        let fact = store.get_market_daily_fact(TARGET).unwrap().unwrap();
        assert_eq!(fact.limit_up_count, Some(4));
        assert_eq!(fact.big_loss_count, Some(3));
        assert_eq!(fact.data_version, FACTS_SYNC_DATA_VERSION);
        assert_eq!(fact.captured_at, format_iso_utc(now));
        let bars = store.list_index_daily_bars(INDEX_CODE).unwrap();
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[1].trade_date, TARGET);
        assert_eq!(bars[1].close, Some(2976.0));
        assert_eq!(bars[1].source, "index");

        let audit = wait_for_audit(&store, "decision.fact.sync").await;
        let entry = audit
            .iter()
            .find(|entry| entry.action == "decision.fact.sync")
            .unwrap();
        assert_eq!(entry.target, "market_daily_fact");
        assert_eq!(entry.detail["trade_date"], TARGET);
        assert_eq!(entry.detail["facts"], 1);
        assert_eq!(entry.detail["index_bars"], 2);
        assert_eq!(entry.detail["facts_created"], 1);

        let calls = rpc.calls.lock().unwrap().clone();
        let f10 = calls
            .iter()
            .find(|(method, _)| method == "f10.limit_up_down_list")
            .unwrap();
        assert_eq!(f10.1["start_date"], PREVIOUS);
        assert_eq!(f10.1["end_date"], TARGET);
        assert_eq!(f10.1["include_summary"], true);
        let index_call = calls
            .iter()
            .find(|(method, params)| method == "bars.get" && params["kind"] == "index")
            .unwrap();
        assert_eq!(index_call.1["code"], json!([INDEX_CODE]));
        assert_eq!(index_call.1["period"], "day");
        assert_eq!(index_call.1["kind"], "index");
        let snapshot_call = calls
            .iter()
            .find(|(method, _)| method == "quotes.get_snapshots")
            .unwrap();
        assert_eq!(snapshot_call.1["on_missing"], "skip");
        let legacy_calls: Vec<_> = calls
            .iter()
            .filter(|(method, _)| method == "quotes.legacy")
            .collect();
        assert!(!legacy_calls.is_empty());
        for (_, params) in &legacy_calls {
            let codes = params["codes"].as_array().unwrap();
            assert!(!codes.is_empty() && codes.len() <= SUSPENDED_CHUNK);
        }
        assert!(!calls
            .iter()
            .any(|(method, _)| method == "codes.latest_suspended"));
        assert!(calls.iter().any(|(method, params)| {
            method == "bars.get" && params["kind"] == "stock" && params["count"] == 2
        }));

        let again = sync_with(&state, &rpc, now).await.unwrap();
        assert_eq!(again["facts_created"], 0);
        assert_eq!(again["facts_updated"], 1);

        let mut sync_audits = 0;
        for _ in 0..50 {
            sync_audits = store
                .recent_audit(50)
                .unwrap()
                .iter()
                .filter(|entry| entry.action == "decision.fact.sync")
                .count();
            if sync_audits >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(sync_audits, 2);
    }

    #[tokio::test]
    async fn sync_route_rejects_session_and_unsettled_data_without_writes() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let open_now = parse_iso_utc("2026-04-02T02:00:00Z").unwrap();
        let error = sync_with(&state, &rpc, open_now).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::CONFLICT);
        assert_eq!(error.code(), "market_session_open");
        assert!(rpc.calls.lock().unwrap().is_empty());
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());

        let unsettled = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                let mut value = fixture_f10_response();
                value["summary"] = json!([
                    {"N001": "20260401", "N002": 2800, "N003": 2200, "N007": 1.6e12}
                ]);
                Ok(value)
            } else if method == "helpers.market_stat" {
                Err("market stat unavailable".to_owned())
            } else {
                fixture_gateway(method, params)
            }
        });
        let error = sync_with(&state, &unsettled, now_epoch())
            .await
            .unwrap_err();
        assert_eq!(error.status(), StatusCode::CONFLICT);
        assert_eq!(error.code(), "gateway_data_not_settled");
        assert_eq!(
            error.hint(),
            Some("收盘数据可能尚未稳定，请稍后重试；本次未写入任何数据")
        );
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
        assert!(store.list_index_daily_bars(INDEX_CODE).unwrap().is_empty());
        assert!(store
            .recent_audit(20)
            .unwrap()
            .iter()
            .all(|entry| { entry.action != "decision.fact.sync" }));
    }

    #[tokio::test]
    async fn sync_auto_completes_missing_summary_with_market_stat() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let partial = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                let mut value = fixture_f10_response();
                value["summary"] = json!([
                    {"N001": "20260401", "N002": 2800, "N003": 2200, "N007": 1.6e12},
                    {"N001": "20260402", "N002": 3000}
                ]);
                Ok(value)
            } else {
                fixture_gateway(method, params)
            }
        });
        let payload = sync_with(&state, &partial, now_epoch()).await.unwrap();
        assert_eq!(payload["fact"]["up_count"], 3000);
        assert_eq!(payload["fact"]["down_count"], 1900);
        assert_eq!(payload["fact"]["turnover_wan_yi"], 1.9);
        assert_eq!(payload["inputs"]["summary_source"], "f10+market_stat");
        assert!(payload["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line
                .as_str()
                .is_some_and(|text| text.contains("helpers.market_stat 自动补全"))));
        assert!(partial
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(method, _)| method == "helpers.market_stat"));

        let missing_store = Arc::new(Store::open_in_memory().unwrap());
        let missing_state = crate::server::test_console_state(Arc::clone(&missing_store));
        let missing = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                let mut value = fixture_f10_response();
                value["summary"] = json!([
                    {"N001": "20260401", "N002": 2800, "N003": 2200, "N007": 1.6e12}
                ]);
                Ok(value)
            } else {
                fixture_gateway(method, params)
            }
        });
        let payload = sync_with(&missing_state, &missing, now_epoch())
            .await
            .unwrap();
        assert_eq!(payload["fact"]["up_count"], 3100);
        assert_eq!(payload["fact"]["down_count"], 1900);
        assert_eq!(payload["fact"]["turnover_wan_yi"], 1.9);
        assert_eq!(payload["inputs"]["summary_source"], "market_stat");
        let stored = missing_store
            .get_market_daily_fact(TARGET)
            .unwrap()
            .unwrap();
        assert_eq!(stored.up_count, Some(3100));
        assert_eq!(stored.down_count, Some(1900));
    }

    #[tokio::test]
    async fn sync_rejects_missing_summary_when_market_stat_unavailable() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                let mut value = fixture_f10_response();
                value["summary"] = json!([
                    {"N001": "20260401", "N002": 2800, "N003": 2200, "N007": 1.6e12}
                ]);
                Ok(value)
            } else if method == "helpers.market_stat" {
                Err("market stat unavailable".to_owned())
            } else {
                fixture_gateway(method, params)
            }
        });
        let error = sync_with(&state, &rpc, now_epoch()).await.unwrap_err();
        assert_eq!(error.code(), "gateway_data_not_settled");
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
        assert!(store.list_index_daily_bars(INDEX_CODE).unwrap().is_empty());
        assert!(store
            .recent_audit(20)
            .unwrap()
            .iter()
            .all(|entry| entry.action != "decision.fact.sync"));
    }

    #[tokio::test]
    async fn scheduled_sync_writes_once_audits_system_and_skips_existing_fact() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .set_setting("decision.fact.sync_enabled", "true")
            .unwrap();
        store.set_setting("decision.fact.sync_hour", "16").unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let due = parse_iso_utc("2026-04-02T08:00:00Z").unwrap();

        crate::scheduler::fact_sync_sweep_at_with_rpc(&state, &rpc, due).await;
        let fact = store.get_market_daily_fact(TARGET).unwrap().unwrap();
        assert_eq!(fact.data_version, FACTS_SYNC_DATA_VERSION);
        assert_eq!(store.list_index_daily_bars(INDEX_CODE).unwrap().len(), 2);
        let audit = wait_for_audit(&store, "decision.fact.sync").await;
        let entry = audit
            .iter()
            .find(|entry| entry.action == "decision.fact.sync")
            .unwrap();
        assert_eq!(entry.actor, "system");
        assert_eq!(entry.detail["trigger"], "schedule");
        assert_eq!(entry.detail["trade_date"], TARGET);

        let calls_after_first = rpc.calls.lock().unwrap().len();
        crate::scheduler::fact_sync_sweep_at_with_rpc(&state, &rpc, due).await;
        let calls_after_second = rpc.calls.lock().unwrap().len();
        // The second pass fetches only the small index pair to learn the latest
        // trade date, then skips before the full gateway sweep.
        assert_eq!(calls_after_second, calls_after_first + 1);
        let calls = rpc.calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .filter(|(method, _)| method == "f10.limit_up_down_list")
                .count(),
            1
        );
        drop(calls);
        let sync_audits = store
            .recent_audit(50)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.action == "decision.fact.sync")
            .count();
        assert_eq!(sync_audits, 1);
    }

    #[tokio::test]
    async fn scheduled_sync_skips_manual_synced_fact_without_writing() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .set_setting("decision.fact.sync_enabled", "true")
            .unwrap();
        store.set_setting("decision.fact.sync_hour", "16").unwrap();
        store
            .upsert_market_daily_fact(&MarketDailyFact {
                trade_date: TARGET.to_owned(),
                up_count: None,
                down_count: None,
                limit_up_count: None,
                limit_down_count: None,
                broken_count: None,
                broken_rate: None,
                promotion_1to2: None,
                promotion_2to3: None,
                prev_limit_premium: None,
                prev_lianban_premium: None,
                max_ladder_height: None,
                big_loss_count: None,
                heat_synthetic: None,
                turnover_wan_yi: None,
                index_pct: None,
                data_version: FACTS_SYNC_DATA_VERSION.to_owned(),
                source_run_ids: None,
                available_at: format!("{TARGET}T07:00:00.000Z"),
                captured_at: format!("{TARGET}T07:01:00.000Z"),
            })
            .unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let due = parse_iso_utc("2026-04-02T08:00:00Z").unwrap();
        crate::scheduler::fact_sync_sweep_at_with_rpc(&state, &rpc, due).await;
        assert_eq!(rpc.calls.lock().unwrap().len(), 1);
        assert!(store.recent_audit(20).unwrap().is_empty());
    }
}
