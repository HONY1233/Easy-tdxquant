//! Historical T1 market-fact backfill from the local gateway.
//!
//! The gateway only exposes current snapshots/universe, so historical rows
//! cannot reproduce the full-market big-loss drawdown count. This module fills
//! the fields derivable from historical index bars, F10 limit-board rows and
//! summaries, and prior limit-up stock daily bars. Every missing input stays
//! `NULL` with a diagnostic; no current snapshot or guessed universe is used.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use etdx_store::{KlineRow, MarketDailyFact, Store};
use serde::Deserialize;
use serde::Serialize;
use serde_json::{json, Value};

use crate::api_decision::store_error;
use crate::clock::{now_epoch, shanghai_date};
use crate::collect::Rpc;
use crate::decision::INDEX_CODE;
use crate::facts_sync::{
    call_gateway, canonical_date, clip, compute_historical_fact, find_series, parse_f10_historical,
    parse_index_series, qualifies_limit_sample, LadderData, QuoteRow, SyncInputs,
    FACTS_BACKFILL_DATA_VERSION, FACTS_SYNC_SOURCE,
};
use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub const FACTS_BACKFILL_BOUNDARY: &str = "T1 事实历史回填：仅用网关历史指数日线、历史涨跌停明细/概况和昨日涨停股历史日线，按 D27/D36 口径计算历史市场日事实并原子写入 market_daily_fact/指数日线及审计；历史全市场大面数无法可靠重建而留空并报告诊断，不使用当前快照/当前股票池、不改规则/参数/门控、不调用外部模型、不下单。";
pub const FACTS_BACKFILL_DISCLAIMER: &str = "历史回填数据仅用于确定性规则计算与回放研究，不代表投资建议或交易指令；历史大面数 big_loss_count 留空，正式使用前请人工复核。";

const MAX_RANGE_DAYS: i64 = 60;
const F10_CHUNK_DATES: usize = 5;
const STOCK_CHUNK: usize = 10;
const BAR_PAGE: u64 = 800;
const MAX_INDEX_PAGES: usize = 20;
const MAX_STOCK_PAGES: usize = 20;
const YIZI_EPSILON: f64 = 1e-6;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackfillRequest {
    start_date: String,
    end_date: String,
    #[serde(default = "default_skip_existing")]
    skip_existing: bool,
}

fn default_skip_existing() -> bool {
    true
}

#[derive(Debug, Clone)]
struct ValidatedRange {
    start_date: String,
    end_date: String,
    skip_existing: bool,
}

#[derive(Debug, Clone, Default)]
struct PriceBar {
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
}

#[derive(Debug, Clone)]
struct ActivePlan {
    target_date: String,
    previous_date: String,
    index_previous: KlineRow,
    index_target: KlineRow,
}

#[derive(Debug, Serialize)]
struct BackfillItem {
    trade_date: String,
    previous_trade_date: Option<String>,
    status: &'static str,
    fact: Option<MarketDailyFact>,
    missing_core_fields: Vec<&'static str>,
    diagnostics: Vec<String>,
    inputs: Option<Value>,
}

fn bad(code: &'static str, message: impl Into<String>, hint: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, message.into()).with_hint(hint)
}

fn validate_range(request: &BackfillRequest, now: i64) -> Result<ValidatedRange, ApiError> {
    let start_date = canonical_date(&request.start_date).ok_or_else(|| {
        bad(
            "backfill_invalid_date",
            format!("start_date 不是有效日期：{}", request.start_date),
            "日期格式使用 YYYY-MM-DD",
        )
    })?;
    let end_date = canonical_date(&request.end_date).ok_or_else(|| {
        bad(
            "backfill_invalid_date",
            format!("end_date 不是有效日期：{}", request.end_date),
            "日期格式使用 YYYY-MM-DD",
        )
    })?;
    if start_date > end_date {
        return Err(bad(
            "backfill_invalid_range",
            "start_date 不能晚于 end_date",
            "调整起止日期后重试；本次未写入任何数据",
        ));
    }
    let start_days = crate::clock::parse_iso_utc(&format!("{start_date}T00:00:00Z"))
        .ok_or_else(|| ApiError::internal("无法解析回填开始日期"))?
        .div_euclid(86_400);
    let end_days = crate::clock::parse_iso_utc(&format!("{end_date}T00:00:00Z"))
        .ok_or_else(|| ApiError::internal("无法解析回填结束日期"))?
        .div_euclid(86_400);
    if end_days.saturating_sub(start_days) + 1 > MAX_RANGE_DAYS {
        return Err(bad(
            "backfill_range_too_large",
            format!("单次历史回填区间不能超过 {MAX_RANGE_DAYS} 个自然日"),
            "拆分日期区间后分批回填；本次未写入任何数据",
        ));
    }
    let today = shanghai_date(now);
    if end_date >= today {
        return Err(bad(
            "backfill_end_not_historical",
            format!("历史回填结束日期必须早于上海今天（{today}）"),
            "当日最新交易日请使用 POST /api/decision/facts/sync；本次未写入任何数据",
        ));
    }
    Ok(ValidatedRange {
        start_date,
        end_date,
        skip_existing: request.skip_existing,
    })
}

fn index_bar_complete(bar: &KlineRow) -> bool {
    bar.open.is_some() && bar.high.is_some() && bar.low.is_some() && bar.close.is_some()
}

async fn fetch_index_history<R: Rpc>(rpc: &R, start_date: &str) -> Result<Vec<KlineRow>, ApiError> {
    let mut by_date = BTreeMap::new();
    let mut offset = 0_u64;
    for _ in 0..MAX_INDEX_PAGES {
        let value = call_gateway(
            rpc,
            "bars.get",
            json!({
                "code": [INDEX_CODE],
                "period": "day",
                "start": offset,
                "count": BAR_PAGE,
                "adjust": "none",
                "kind": "index"
            }),
        )
        .await?;
        let bars = parse_index_series(&value)?;
        if bars.is_empty() {
            return Ok(by_date.into_values().collect());
        }
        let count = bars.len() as u64;
        for bar in bars {
            by_date.insert(bar.trade_date.clone(), bar);
        }
        if by_date
            .keys()
            .next()
            .is_some_and(|date| date.as_str() < start_date)
        {
            return Ok(by_date.into_values().collect());
        }
        offset += count;
    }
    Err(ApiError::new(
        StatusCode::BAD_REQUEST,
        "backfill_range_too_deep",
        "指数历史分页超过上限，仍未能覆盖回填开始日期",
    )
    .with_hint("选择较近的历史日期区间后重试；本次未写入任何数据"))
}

async fn load_existing_facts(
    store: &Arc<Store>,
    dates: &[String],
) -> Result<BTreeMap<String, MarketDailyFact>, ApiError> {
    let store = Arc::clone(store);
    let dates = dates.to_vec();
    let result = tokio::task::spawn_blocking(move || {
        let mut facts = BTreeMap::new();
        for date in dates {
            if let Some(fact) = store.get_market_daily_fact(&date).map_err(store_error)? {
                facts.insert(date, fact);
            }
        }
        Ok::<_, ApiError>(facts)
    })
    .await
    .map_err(|error| ApiError::internal(format!("T1 事实读取任务失败：{error}")))?;
    result
}

fn merge_ladder(target: &mut LadderData, source: LadderData) {
    for (date, rows) in source.rows_by_date {
        let entry = target.rows_by_date.entry(date).or_default();
        for (code, row) in rows {
            entry.insert(code, row);
        }
    }
    for (date, summary) in source.summaries {
        target.summaries.insert(date, summary);
    }
    if let Some(max_date) = source.max_date {
        if target
            .max_date
            .as_deref()
            .is_none_or(|current| max_date.as_str() > current)
        {
            target.max_date = Some(max_date);
        }
    }
}

type PriceBarsByCode = BTreeMap<String, BTreeMap<String, PriceBar>>;
type ParsedStockBars = BTreeMap<String, (BTreeMap<String, PriceBar>, usize)>;

fn parse_stock_bars_response(value: &Value, codes: &[String]) -> Result<ParsedStockBars, String> {
    let map = value
        .as_object()
        .ok_or_else(|| "bars.get 响应不是代码映射".to_owned())?;
    let mut out = BTreeMap::new();
    for code in codes {
        let Some(series) = find_series(map, code) else {
            out.insert(code.clone(), (BTreeMap::new(), 0));
            continue;
        };
        let Some(bars) = series.get("bars").and_then(Value::as_array) else {
            out.insert(code.clone(), (BTreeMap::new(), 0));
            continue;
        };
        let raw_len = bars.len();
        let mut parsed = BTreeMap::new();
        for bar in bars {
            let Some(stamp) = bar.get("time").and_then(Value::as_str) else {
                continue;
            };
            let Some(date) = stamp.get(..10).and_then(canonical_date) else {
                continue;
            };
            let number = |name: &str| {
                bar.get(name)
                    .and_then(Value::as_f64)
                    .filter(|value| value.is_finite() && *value > 0.0)
            };
            parsed.insert(
                date,
                PriceBar {
                    open: number("open"),
                    high: number("high"),
                    low: number("low"),
                    close: number("close"),
                },
            );
        }
        out.insert(code.clone(), (parsed, raw_len));
    }
    Ok(out)
}

async fn fetch_stock_bars<R: Rpc>(
    rpc: &R,
    needed: &BTreeMap<String, BTreeSet<String>>,
    offsets: &BTreeMap<String, usize>,
    diagnostics: &mut Vec<String>,
) -> PriceBarsByCode {
    if needed.is_empty() {
        return BTreeMap::new();
    }
    let max_offset = needed
        .values()
        .flat_map(|dates| dates.iter())
        .filter_map(|date| offsets.get(date).copied())
        .max()
        .unwrap_or(0);
    let initial_count = u64::try_from(max_offset.saturating_add(2))
        .unwrap_or(BAR_PAGE)
        .min(BAR_PAGE);
    let codes: Vec<String> = needed.keys().cloned().collect();
    let mut result: PriceBarsByCode = BTreeMap::new();
    let mut next_starts: BTreeMap<String, usize> = BTreeMap::new();

    let mut pending: Vec<Vec<String>> = codes
        .chunks(STOCK_CHUNK)
        .rev()
        .map(|chunk| chunk.to_vec())
        .collect();
    while let Some(chunk) = pending.pop() {
        let value = match rpc
            .call(
                "bars.get",
                json!({
                    "code": &chunk,
                    "period": "day",
                    "start": 0,
                    "count": initial_count,
                    "adjust": "none",
                    "kind": "stock"
                }),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => {
                if chunk.len() > 1 {
                    let mid = chunk.len() / 2;
                    pending.push(chunk[mid..].to_vec());
                    pending.push(chunk[..mid].to_vec());
                } else {
                    diagnostics.push(format!(
                        "历史个股日线获取失败 {}，部分溢价/一字判定缺失：{}",
                        chunk[0],
                        clip(&error, 160)
                    ));
                }
                continue;
            }
        };
        let parsed = match parse_stock_bars_response(&value, &chunk) {
            Ok(parsed) => parsed,
            Err(error) => {
                diagnostics.push(format!(
                    "历史个股日线解析失败，部分溢价/一字判定缺失：{}",
                    clip(&error, 160)
                ));
                continue;
            }
        };
        for code in &chunk {
            let (bars, raw_len) = parsed.get(code).cloned().unwrap_or_default();
            result.entry(code.clone()).or_default().extend(bars);
            next_starts.insert(code.clone(), raw_len);
        }
    }

    for code in &codes {
        let needed_dates = &needed[code];
        let mut next_start = next_starts.get(code).copied().unwrap_or(0);
        let mut pages = 0_usize;
        loop {
            let Some(min_missing) = needed_dates
                .iter()
                .find(|date| {
                    !result
                        .get(code)
                        .is_some_and(|bars| bars.contains_key(*date))
                })
                .cloned()
            else {
                break;
            };
            let reached_missing_date = result
                .get(code)
                .and_then(|bars| bars.keys().next())
                .is_some_and(|earliest| earliest.as_str() <= min_missing.as_str());
            if reached_missing_date
                || next_start == 0
                || pages >= MAX_STOCK_PAGES
                || next_start > 65_000
            {
                break;
            }
            pages += 1;
            let value = match rpc
                .call(
                    "bars.get",
                    json!({
                        "code": [code],
                        "period": "day",
                        "start": next_start,
                        "count": BAR_PAGE,
                        "adjust": "none",
                        "kind": "stock"
                    }),
                )
                .await
            {
                Ok(value) => value,
                Err(error) => {
                    diagnostics.push(format!(
                        "历史个股日线补页失败 {code}：{}",
                        clip(&error, 160)
                    ));
                    break;
                }
            };
            let parsed = match parse_stock_bars_response(&value, std::slice::from_ref(code)) {
                Ok(parsed) => parsed,
                Err(error) => {
                    diagnostics.push(format!(
                        "历史个股日线解析失败 {code}：{}",
                        clip(&error, 160)
                    ));
                    break;
                }
            };
            let Some((bars, raw_len)) = parsed.get(code) else {
                break;
            };
            if *raw_len == 0 {
                break;
            }
            if let Some(entry) = result.get_mut(code) {
                entry.extend(bars.clone());
            }
            next_start = next_start.saturating_add(*raw_len);
        }
    }
    result
}

fn yizi_flag(bar: Option<&PriceBar>) -> Option<bool> {
    let bar = bar?;
    let (open, high, low, close) = (bar.open?, bar.high?, bar.low?, bar.close?);
    Some(
        (open - high).abs() <= YIZI_EPSILON
            && (high - low).abs() <= YIZI_EPSILON
            && (low - close).abs() <= YIZI_EPSILON,
    )
}

fn historical_inputs(
    plan: &ActivePlan,
    ladder: &LadderData,
    stock_bars: &PriceBarsByCode,
    shared_diagnostics: &[String],
) -> SyncInputs {
    let mut snapshots = BTreeMap::new();
    let mut yizi = BTreeMap::new();
    if let Some(rows) = ladder.rows_by_date.get(&plan.previous_date) {
        for row in rows.values() {
            if row.limit_type != 1 || !qualifies_limit_sample(&row.name) {
                continue;
            }
            let bars = stock_bars.get(&row.full_code);
            let previous = bars.and_then(|series| series.get(&plan.previous_date));
            let target = bars.and_then(|series| series.get(&plan.target_date));
            yizi.insert(row.full_code.clone(), yizi_flag(previous));
            let last_price = target.and_then(|bar| bar.close);
            let pre_close_price = previous.and_then(|bar| bar.close);
            let high_price = target.and_then(|bar| bar.high);
            if last_price.is_some() || pre_close_price.is_some() {
                snapshots.insert(
                    row.full_code.clone(),
                    QuoteRow {
                        last_price,
                        high_price,
                        pre_close_price,
                    },
                );
            }
        }
    }
    SyncInputs {
        previous_date: plan.previous_date.clone(),
        target_date: plan.target_date.clone(),
        index_previous: plan.index_previous.clone(),
        index_target: plan.index_target.clone(),
        ladder: ladder.clone(),
        stocks: Vec::new(),
        suspended: BTreeSet::new(),
        snapshots,
        yizi,
        summary_source: "f10",
        diagnostics: shared_diagnostics.to_vec(),
    }
}

fn skipped_existing_item(
    date: &str,
    previous: Option<String>,
    fact: MarketDailyFact,
) -> BackfillItem {
    let missing = fact.missing_core_fields();
    BackfillItem {
        trade_date: date.to_owned(),
        previous_trade_date: previous,
        status: "skipped_existing",
        fact: Some(fact),
        missing_core_fields: missing,
        diagnostics: vec!["已存在该交易日事实，按 skip_existing 跳过；本次未覆盖".to_owned()],
        inputs: None,
    }
}

fn skipped_unavailable_item(
    date: &str,
    previous: Option<String>,
    diagnostics: Vec<String>,
) -> BackfillItem {
    BackfillItem {
        trade_date: date.to_owned(),
        previous_trade_date: previous,
        status: "skipped_unavailable",
        fact: None,
        missing_core_fields: Vec::new(),
        diagnostics,
        inputs: None,
    }
}

async fn backfill_with<R: Rpc>(
    state: &Arc<ConsoleState>,
    rpc: &R,
    request: BackfillRequest,
    now: i64,
) -> Result<Value, ApiError> {
    let range = validate_range(&request, now)?;
    let series = fetch_index_history(rpc, &range.start_date).await?;
    let by_date: BTreeMap<String, KlineRow> = series
        .into_iter()
        .map(|bar| (bar.trade_date.clone(), bar))
        .collect();
    let sorted_dates: Vec<String> = by_date.keys().cloned().collect();
    let target_dates: Vec<String> = sorted_dates
        .iter()
        .filter(|date| {
            date.as_str() >= range.start_date.as_str() && date.as_str() <= range.end_date.as_str()
        })
        .cloned()
        .collect();
    if target_dates.is_empty() {
        return Err(bad(
            "backfill_range_has_no_trading_days",
            format!(
                "{} 至 {} 区间内没有指数交易日数据",
                range.start_date, range.end_date
            ),
            "调整日期区间后重试；本次未写入任何数据",
        ));
    }

    let store = state.store_handle();
    let existing = load_existing_facts(&store, &target_dates).await?;
    let offsets: BTreeMap<String, usize> = sorted_dates
        .iter()
        .enumerate()
        .map(|(index, date)| (date.clone(), sorted_dates.len() - 1 - index))
        .collect();
    let mut items_by_date: BTreeMap<String, BackfillItem> = BTreeMap::new();
    let mut plans: Vec<ActivePlan> = Vec::new();
    for target_date in &target_dates {
        let position = sorted_dates
            .iter()
            .position(|date| date == target_date)
            .unwrap_or(0);
        let previous_date = position
            .checked_sub(1)
            .and_then(|index| sorted_dates.get(index))
            .cloned();
        if range.skip_existing {
            if let Some(fact) = existing.get(target_date) {
                items_by_date.insert(
                    target_date.clone(),
                    skipped_existing_item(target_date, previous_date, fact.clone()),
                );
                continue;
            }
        }
        let Some(prev_date) = previous_date else {
            items_by_date.insert(
                target_date.clone(),
                skipped_unavailable_item(
                    target_date,
                    None,
                    vec!["缺少上一交易日指数日线，无法计算该交易日历史事实".to_owned()],
                ),
            );
            continue;
        };
        let Some(index_target) = by_date.get(target_date) else {
            continue;
        };
        let Some(index_previous) = by_date.get(&prev_date) else {
            continue;
        };
        if !index_bar_complete(index_target) || !index_bar_complete(index_previous) {
            items_by_date.insert(
                target_date.clone(),
                skipped_unavailable_item(
                    target_date,
                    Some(prev_date),
                    vec!["指数日线 OHLC 不完整，跳过该交易日".to_owned()],
                ),
            );
            continue;
        }
        plans.push(ActivePlan {
            target_date: target_date.clone(),
            previous_date: prev_date,
            index_previous: index_previous.clone(),
            index_target: index_target.clone(),
        });
    }

    let mut ladder = LadderData::default();
    for chunk in plans.chunks(F10_CHUNK_DATES) {
        let Some(first) = chunk.first() else {
            continue;
        };
        let Some(last) = chunk.last() else {
            continue;
        };
        let value = call_gateway(
            rpc,
            "f10.limit_up_down_list",
            json!({
                "start_date": first.previous_date,
                "end_date": last.target_date,
                "include_summary": true
            }),
        )
        .await?;
        let parsed = parse_f10_historical(&value)?;
        merge_ladder(&mut ladder, parsed);
    }

    let mut computable_plans = Vec::new();
    for plan in plans {
        let has_data = ladder.summaries.contains_key(&plan.target_date)
            || ladder.rows_by_date.contains_key(&plan.target_date);
        if !has_data {
            items_by_date.insert(
                plan.target_date.clone(),
                skipped_unavailable_item(
                    &plan.target_date,
                    Some(plan.previous_date),
                    vec!["网关未返回该交易日涨跌停明细或市场概况，未写入".to_owned()],
                ),
            );
        } else {
            computable_plans.push(plan);
        }
    }

    let mut needed_by_code: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for plan in &computable_plans {
        if let Some(rows) = ladder.rows_by_date.get(&plan.previous_date) {
            for row in rows.values() {
                if row.limit_type == 1 && qualifies_limit_sample(&row.name) {
                    let needed = needed_by_code.entry(row.full_code.clone()).or_default();
                    needed.insert(plan.previous_date.clone());
                    needed.insert(plan.target_date.clone());
                }
            }
        }
    }
    let mut shared_diagnostics = Vec::new();
    let stock_bars =
        fetch_stock_bars(rpc, &needed_by_code, &offsets, &mut shared_diagnostics).await;

    let mut facts_to_write: Vec<MarketDailyFact> = Vec::new();
    let mut index_bars_to_write: BTreeMap<String, KlineRow> = BTreeMap::new();
    for plan in &computable_plans {
        let inputs = historical_inputs(plan, &ladder, &stock_bars, &shared_diagnostics);
        let computed = compute_historical_fact(inputs, now)?;
        let fact = computed.fact;
        let missing = fact.missing_core_fields();
        let status = if existing.contains_key(&plan.target_date) {
            "updated"
        } else {
            "created"
        };
        items_by_date.insert(
            plan.target_date.clone(),
            BackfillItem {
                trade_date: plan.target_date.clone(),
                previous_trade_date: Some(plan.previous_date.clone()),
                status,
                fact: Some(fact.clone()),
                missing_core_fields: missing,
                diagnostics: computed.diagnostics,
                inputs: Some(computed.inputs),
            },
        );
        facts_to_write.push(fact);
        for bar in computed.index_bars {
            index_bars_to_write.insert(bar.trade_date.clone(), bar);
        }
    }

    let index_bars: Vec<KlineRow> = index_bars_to_write.into_values().collect();
    if !facts_to_write.is_empty() {
        let store_for_write = Arc::clone(&store);
        let facts_for_write = facts_to_write.clone();
        let bars_for_write = index_bars.clone();
        tokio::task::spawn_blocking(move || {
            store_for_write.write_batch(|batch| {
                for fact in &facts_for_write {
                    batch.upsert_market_daily_fact(fact)?;
                }
                if !bars_for_write.is_empty() {
                    batch.upsert_klines(&bars_for_write, None)?;
                }
                Ok(())
            })
        })
        .await
        .map_err(|error| ApiError::internal(format!("T1 历史事实落库任务失败：{error}")))?
        .map_err(store_error)?;
    }

    let items: Vec<BackfillItem> = items_by_date.into_values().collect();
    let facts_created = items.iter().filter(|item| item.status == "created").count();
    let facts_updated = items.iter().filter(|item| item.status == "updated").count();
    let facts_imported = facts_created + facts_updated;
    let skipped_dates: Vec<&str> = items
        .iter()
        .filter(|item| item.status.starts_with("skipped_"))
        .map(|item| item.trade_date.as_str())
        .collect();
    let trade_dates: Vec<&str> = items
        .iter()
        .filter(|item| matches!(item.status, "created" | "updated"))
        .map(|item| item.trade_date.as_str())
        .collect();
    let index_dates: Vec<&str> = index_bars
        .iter()
        .map(|bar| bar.trade_date.as_str())
        .collect();
    let missing_core_by_date: Vec<Value> = items
        .iter()
        .filter(|item| matches!(item.status, "created" | "updated"))
        .map(|item| {
            json!({
                "trade_date": item.trade_date,
                "missing_core_fields": item.missing_core_fields,
            })
        })
        .collect();
    let diagnostics_detail: Vec<Value> = items
        .iter()
        .filter(|item| !item.diagnostics.is_empty())
        .map(|item| {
            json!({
                "trade_date": item.trade_date,
                "status": item.status,
                "diagnostics": item.diagnostics,
            })
        })
        .collect();

    let payload = json!({
        "source": FACTS_SYNC_SOURCE,
        "data_version": FACTS_BACKFILL_DATA_VERSION,
        "start_date": range.start_date,
        "end_date": range.end_date,
        "skip_existing": range.skip_existing,
        "facts_imported": facts_imported,
        "facts_created": facts_created,
        "facts_updated": facts_updated,
        "facts_skipped": skipped_dates.len(),
        "trade_dates": trade_dates,
        "skipped_dates": skipped_dates,
        "items": items,
        "index_bars_imported": index_bars.len(),
        "index_dates": index_dates,
        "policy": {
            "gateway_backfill": true,
            "historical_big_loss_unavailable": true,
            "affects_rules": false,
            "external_model": false,
            "orders": false,
            "writes": ["market_daily_fact", format!("{INDEX_CODE}:kline_bars")],
            "boundary": FACTS_BACKFILL_BOUNDARY,
        },
        "disclaimer": FACTS_BACKFILL_DISCLAIMER,
    });
    let actor = require_actor();
    audit(
        state,
        &actor,
        "decision.fact.backfill",
        "market_daily_fact",
        json!({
            "start_date": payload["start_date"],
            "end_date": payload["end_date"],
            "skip_existing": payload["skip_existing"],
            "facts": payload["facts_imported"],
            "facts_created": payload["facts_created"],
            "facts_updated": payload["facts_updated"],
            "facts_skipped": payload["facts_skipped"],
            "trade_dates": payload["trade_dates"],
            "skipped_dates": payload["skipped_dates"],
            "index_bars": payload["index_bars_imported"],
            "index_dates": payload["index_dates"],
            "missing_core_by_date": missing_core_by_date,
            "diagnostics": diagnostics_detail,
        }),
        None,
    );
    Ok(payload)
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/decision/facts/backfill", post(backfill_facts))
}

async fn backfill_facts(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<BackfillRequest>,
) -> Response {
    let now = now_epoch();
    let rpc = state.rpc();
    match backfill_with(&state, &rpc, request, now).await {
        Ok(payload) => Json(payload).into_response(),
        Err(error) => error.into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::Mutex;
    use std::time::Duration;

    use crate::clock::{format_iso_utc, parse_iso_utc};
    use crate::collect::RpcFuture;

    use super::*;

    const D0: &str = "2026-03-31";
    const D1: &str = "2026-04-01";
    const D2: &str = "2026-04-02";

    fn now_after_range() -> i64 {
        parse_iso_utc("2026-04-03T08:00:00Z").unwrap()
    }

    fn index_bar(date: &str, close: f64) -> Value {
        json!({
            "time": format!("{date}T15:00:00+08:00"),
            "open": close,
            "high": close + 10.0,
            "low": close - 10.0,
            "close": close,
            "volume_lots": 1000.0,
            "amount": 3.0e11
        })
    }

    fn index_response(dates: &[(&str, f64)]) -> Value {
        let bars: Vec<Value> = dates
            .iter()
            .map(|(date, close)| index_bar(date, *close))
            .collect();
        let mut map = serde_json::Map::new();
        map.insert(
            INDEX_CODE.to_owned(),
            json!({"exchange": "sh", "code": "000001", "bars": bars}),
        );
        Value::Object(map)
    }

    fn stock_bar(date: &str, open: f64, high: f64, low: f64, close: f64) -> Value {
        json!({
            "time": format!("{date}T15:00:00+08:00"),
            "open": open,
            "high": high,
            "low": low,
            "close": close,
            "volume_lots": 1000.0,
            "amount": 1.0e8
        })
    }

    type FixtureBars = Vec<(&'static str, f64, f64, f64, f64)>;

    fn stock_bars_map() -> BTreeMap<String, FixtureBars> {
        let mut map = BTreeMap::new();
        map.insert(
            "sh600001".to_owned(),
            vec![
                (D0, 9.0, 9.5, 8.8, 9.2),
                (D1, 10.0, 10.0, 10.0, 10.0),
                (D2, 11.0, 11.2, 10.8, 11.0),
            ],
        );
        map.insert(
            "sh600002".to_owned(),
            vec![(D1, 10.0, 10.5, 9.8, 10.2), (D2, 11.0, 11.1, 10.6, 11.0)],
        );
        map
    }

    fn stock_response(codes: &[String]) -> Value {
        let fixture = stock_bars_map();
        let mut map = serde_json::Map::new();
        for code in codes {
            let bars: Vec<Value> = fixture
                .get(code)
                .map(|rows| {
                    rows.iter()
                        .map(|(date, open, high, low, close)| {
                            stock_bar(date, *open, *high, *low, *close)
                        })
                        .collect()
                })
                .unwrap_or_default();
            map.insert(
                code.clone(),
                json!({"exchange": "sh", "code": code, "bars": bars}),
            );
        }
        Value::Object(map)
    }

    fn ladder_row(
        date: &str,
        code: &str,
        market_id: i64,
        name: &str,
        limit_type: i64,
        board_level: Option<i64>,
    ) -> Value {
        json!({
            "trading_date_value": date,
            "code": code,
            "market_id": market_id,
            "name": name,
            "limit_type": limit_type,
            "board_level": board_level
        })
    }

    fn summary_row(date: &str, up: i64, down: i64, amount: f64) -> Value {
        json!({
            "N001": date.replace('-', ""),
            "N002": up,
            "N003": down,
            "N007": amount
        })
    }

    fn f10_response() -> Value {
        json!({
            "error_code": 0,
            "rows": [
                ladder_row(D0, "600001", 1, "甲", 1, Some(1)),
                ladder_row(D1, "600001", 1, "甲", 1, Some(2)),
                ladder_row(D1, "600002", 1, "乙", 1, Some(1)),
                ladder_row(D1, "600003", 1, "丙", 3, None),
                ladder_row(D1, "600004", 1, "丁", 0, None),
                ladder_row(D2, "600001", 1, "甲", 1, Some(3)),
                ladder_row(D2, "600002", 1, "乙", 1, Some(2)),
                ladder_row(D2, "600003", 1, "丙", 3, None),
                ladder_row(D2, "600005", 1, "戊", 0, None)
            ],
            "summary": [
                summary_row(D0, 2800, 2100, 1.6e12),
                summary_row(D1, 3000, 2000, 2.0e12),
                summary_row(D2, 3200, 1800, 1.8e12)
            ]
        })
    }

    fn fixture_gateway(method: &str, params: &Value) -> Result<Value, String> {
        match method {
            "bars.get" => match params.get("kind").and_then(Value::as_str) {
                Some("index") => Ok(index_response(&[(D0, 2900.0), (D1, 2950.0), (D2, 2980.0)])),
                Some("stock") => {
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
                    Ok(stock_response(&codes))
                }
                _ => Err("unexpected bars kind".to_owned()),
            },
            "f10.limit_up_down_list" => Ok(f10_response()),
            other => Err(format!("unexpected method: {other}")),
        }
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

    fn request(start: &str, end: &str, skip_existing: bool) -> BackfillRequest {
        BackfillRequest {
            start_date: start.to_owned(),
            end_date: end.to_owned(),
            skip_existing,
        }
    }

    fn item<'a>(payload: &'a Value, date: &str) -> &'a Value {
        payload["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["trade_date"] == date)
            .unwrap()
    }

    async fn wait_for_audit(
        store: &Store,
        action: &str,
        at_least: usize,
    ) -> Vec<etdx_store::AuditEntry> {
        for _ in 0..80 {
            let entries = store.recent_audit(100).unwrap();
            if entries
                .iter()
                .filter(|entry| entry.action == action)
                .count()
                >= at_least
            {
                return entries;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        store.recent_audit(100).unwrap()
    }

    #[tokio::test]
    async fn backfills_historical_facts_without_current_universe_and_audits() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let now = now_after_range();
        let payload = backfill_with(&state, &rpc, request(D1, D2, true), now)
            .await
            .unwrap();

        assert_eq!(payload["source"], FACTS_SYNC_SOURCE);
        assert_eq!(payload["data_version"], FACTS_BACKFILL_DATA_VERSION);
        assert_eq!(payload["start_date"], D1);
        assert_eq!(payload["end_date"], D2);
        assert_eq!(payload["skip_existing"], true);
        assert_eq!(payload["facts_imported"], 2);
        assert_eq!(payload["facts_created"], 2);
        assert_eq!(payload["facts_updated"], 0);
        assert_eq!(payload["facts_skipped"], 0);
        assert_eq!(payload["trade_dates"], json!([D1, D2]));
        assert_eq!(payload["skipped_dates"], json!([]));
        assert_eq!(payload["index_bars_imported"], 3);
        assert_eq!(payload["index_dates"], json!([D0, D1, D2]));
        assert_eq!(payload["policy"]["gateway_backfill"], true);
        assert_eq!(payload["policy"]["historical_big_loss_unavailable"], true);
        assert_eq!(payload["policy"]["affects_rules"], false);
        assert_eq!(payload["policy"]["external_model"], false);
        assert_eq!(payload["policy"]["orders"], false);
        assert!(payload["policy"]["writes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == &json!(format!("{INDEX_CODE}:kline_bars"))));
        assert_eq!(payload["disclaimer"], FACTS_BACKFILL_DISCLAIMER);

        let d1 = item(&payload, D1);
        assert_eq!(d1["status"], "created");
        assert_eq!(d1["fact"]["trade_date"], D1);
        assert_eq!(d1["fact"]["limit_up_count"], 2);
        assert_eq!(d1["fact"]["broken_count"], 1);
        assert_eq!(d1["fact"]["limit_down_count"], 1);
        assert_eq!(d1["fact"]["broken_rate"], 33.33);
        assert_eq!(d1["fact"]["promotion_1to2"], 1.0);
        assert_eq!(d1["fact"]["promotion_2to3"], Value::Null);
        assert_eq!(d1["fact"]["prev_limit_premium"], 8.7);
        assert_eq!(d1["fact"]["prev_lianban_premium"], Value::Null);
        assert_eq!(d1["fact"]["max_ladder_height"], 2);
        assert_eq!(d1["fact"]["big_loss_count"], Value::Null);
        assert_eq!(d1["fact"]["heat_synthetic"], Value::Null);
        assert_eq!(d1["fact"]["turnover_wan_yi"], 2.0);
        assert_eq!(d1["fact"]["index_pct"], 1.72);
        assert_eq!(d1["fact"]["data_version"], FACTS_BACKFILL_DATA_VERSION);
        assert!(d1["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().contains("历史日期无全市场历史快照")));

        let d2 = item(&payload, D2);
        assert_eq!(d2["status"], "created");
        assert_eq!(d2["fact"]["limit_up_count"], 2);
        assert_eq!(d2["fact"]["broken_count"], 1);
        assert_eq!(d2["fact"]["limit_down_count"], 1);
        assert_eq!(d2["fact"]["broken_rate"], 33.33);
        assert_eq!(d2["fact"]["promotion_1to2"], 1.0);
        assert_eq!(d2["fact"]["promotion_2to3"], 1.0);
        assert_eq!(d2["fact"]["prev_limit_premium"], 7.84);
        assert_eq!(d2["fact"]["prev_lianban_premium"], 10.0);
        assert_eq!(d2["fact"]["max_ladder_height"], 3);
        assert_eq!(d2["fact"]["big_loss_count"], Value::Null);
        assert_eq!(d2["fact"]["heat_synthetic"], 75.6);
        assert_eq!(d2["fact"]["turnover_wan_yi"], 1.8);
        assert_eq!(d2["fact"]["index_pct"], 1.02);
        assert_eq!(d2["missing_core_fields"], json!(["big_loss_count"]));
        assert_eq!(d2["inputs"]["universe"]["historical"], true);
        assert_eq!(d2["inputs"]["universe"]["universe_available"], false);
        assert!(d2["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().contains("big_loss_count 留空")));

        let stored = store.get_market_daily_fact(D2).unwrap().unwrap();
        assert_eq!(stored.big_loss_count, None);
        assert_eq!(stored.data_version, FACTS_BACKFILL_DATA_VERSION);
        assert_eq!(stored.captured_at, format_iso_utc(now));
        let bars = store.list_index_daily_bars(INDEX_CODE).unwrap();
        assert_eq!(bars.len(), 3);
        assert_eq!(bars[2].trade_date, D2);

        let entries = wait_for_audit(&store, "decision.fact.backfill", 1).await;
        let entry = entries
            .iter()
            .find(|entry| entry.action == "decision.fact.backfill")
            .unwrap();
        assert_eq!(entry.target, "market_daily_fact");
        assert_eq!(entry.actor, "local");
        assert_eq!(entry.detail["facts"], 2);
        assert_eq!(entry.detail["facts_created"], 2);
        assert_eq!(entry.detail["trade_dates"], json!([D1, D2]));
        assert_eq!(entry.detail["index_bars"], 3);

        let calls = rpc.calls.lock().unwrap().clone();
        assert!(!calls.iter().any(|(method, _)| matches!(
            method.as_str(),
            "codes.latest_stock_list"
                | "codes.latest_suspended"
                | "quotes.legacy"
                | "quotes.get_snapshots"
        )));
        let f10 = calls
            .iter()
            .find(|(method, _)| method == "f10.limit_up_down_list")
            .unwrap();
        assert_eq!(f10.1["start_date"], D0);
        assert_eq!(f10.1["end_date"], D2);
        assert_eq!(f10.1["include_summary"], true);
        let stock = calls
            .iter()
            .find(|(method, params)| method == "bars.get" && params["kind"] == "stock")
            .unwrap();
        assert_eq!(stock.1["adjust"], "none");
        assert_eq!(stock.1["period"], "day");
        assert_eq!(stock.1["count"], 4);
    }

    #[tokio::test]
    async fn skips_existing_by_default_and_overwrites_only_when_requested() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let now = now_after_range();

        backfill_with(&state, &rpc, request(D1, D2, true), now)
            .await
            .unwrap();
        let calls_before = rpc.calls.lock().unwrap().len();
        let second = backfill_with(&state, &rpc, request(D1, D2, true), now)
            .await
            .unwrap();
        assert_eq!(second["facts_imported"], 0);
        assert_eq!(second["facts_created"], 0);
        assert_eq!(second["facts_updated"], 0);
        assert_eq!(second["facts_skipped"], 2);
        assert_eq!(second["trade_dates"], json!([]));
        assert_eq!(second["skipped_dates"], json!([D1, D2]));
        assert_eq!(second["index_bars_imported"], 0);
        assert_eq!(item(&second, D1)["status"], "skipped_existing");
        assert_eq!(item(&second, D1)["fact"]["big_loss_count"], Value::Null);
        let calls_after = rpc.calls.lock().unwrap().clone();
        assert_eq!(calls_after.len(), calls_before + 1);
        assert!(!calls_after[calls_before..]
            .iter()
            .any(|(method, _)| method == "f10.limit_up_down_list"));
        assert_eq!(store.list_market_daily_facts(None, None).unwrap().len(), 2);

        let mut existing = store.get_market_daily_fact(D1).unwrap().unwrap();
        existing.big_loss_count = Some(99);
        store.upsert_market_daily_fact(&existing).unwrap();
        let over = backfill_with(&state, &rpc, request(D1, D2, false), now)
            .await
            .unwrap();
        assert_eq!(over["skip_existing"], false);
        assert_eq!(over["facts_imported"], 2);
        assert_eq!(over["facts_created"], 0);
        assert_eq!(over["facts_updated"], 2);
        assert_eq!(over["facts_skipped"], 0);
        assert_eq!(item(&over, D1)["status"], "updated");
        assert_eq!(item(&over, D1)["fact"]["big_loss_count"], Value::Null);
        assert_eq!(
            store
                .get_market_daily_fact(D1)
                .unwrap()
                .unwrap()
                .big_loss_count,
            None
        );
        let entries = wait_for_audit(&store, "decision.fact.backfill", 3).await;
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.action == "decision.fact.backfill")
                .count(),
            3
        );
    }

    #[tokio::test]
    async fn leaves_missing_summary_and_bars_null_with_diagnostics() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                let mut value = f10_response();
                value["summary"] = json!([
                    summary_row(D0, 2800, 2100, 1.6e12),
                    summary_row(D1, 3000, 2000, 2.0e12)
                ]);
                Ok(value)
            } else if method == "bars.get" && params["kind"] == "stock" {
                let codes: Vec<String> = params["code"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect();
                let filtered: Vec<String> = codes
                    .into_iter()
                    .filter(|code| code != "sh600002")
                    .collect();
                Ok(stock_response(&filtered))
            } else {
                fixture_gateway(method, params)
            }
        });
        let payload = backfill_with(&state, &rpc, request(D2, D2, true), now_after_range())
            .await
            .unwrap();
        let d2 = item(&payload, D2);
        assert_eq!(d2["fact"]["up_count"], Value::Null);
        assert_eq!(d2["fact"]["down_count"], Value::Null);
        assert_eq!(d2["fact"]["turnover_wan_yi"], Value::Null);
        assert_eq!(d2["fact"]["heat_synthetic"], Value::Null);
        assert_eq!(d2["fact"]["prev_limit_premium"], Value::Null);
        assert_eq!(d2["fact"]["prev_lianban_premium"], 10.0);
        assert_eq!(d2["fact"]["big_loss_count"], Value::Null);
        let diagnostics = d2["diagnostics"].as_array().unwrap();
        assert!(diagnostics
            .iter()
            .any(|line| line.as_str().unwrap().contains("历史市场概况缺失")));
        assert!(diagnostics
            .iter()
            .any(|line| line.as_str().unwrap().contains("缺少一字判定")));
        let missing = d2["missing_core_fields"].as_array().unwrap();
        for field in [
            "up_count",
            "down_count",
            "prev_limit_premium",
            "big_loss_count",
            "turnover_wan_yi",
        ] {
            assert!(missing.iter().any(|value| value == field));
        }
    }

    #[tokio::test]
    async fn skips_unavailable_day_and_gateway_failure_writes_nothing() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                let mut value = f10_response();
                value["rows"] = Value::Array(
                    value["rows"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|row| row["trading_date_value"] != D2)
                        .cloned()
                        .collect(),
                );
                value["summary"] = json!([
                    summary_row(D0, 2800, 2100, 1.6e12),
                    summary_row(D1, 3000, 2000, 2.0e12)
                ]);
                Ok(value)
            } else {
                fixture_gateway(method, params)
            }
        });
        let payload = backfill_with(&state, &rpc, request(D1, D2, true), now_after_range())
            .await
            .unwrap();
        assert_eq!(payload["facts_imported"], 1);
        assert_eq!(payload["facts_created"], 1);
        assert_eq!(payload["facts_skipped"], 1);
        assert_eq!(payload["trade_dates"], json!([D1]));
        assert_eq!(payload["skipped_dates"], json!([D2]));
        assert_eq!(item(&payload, D2)["status"], "skipped_unavailable");
        assert_eq!(item(&payload, D2)["fact"], Value::Null);
        assert!(store.get_market_daily_fact(D2).unwrap().is_none());

        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let failing = mock_rpc(|method, params| {
            if method == "f10.limit_up_down_list" {
                Err("f10 offline".to_owned())
            } else {
                fixture_gateway(method, params)
            }
        });
        let error = backfill_with(&state, &failing, request(D1, D2, true), now_after_range())
            .await
            .unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(error.code(), "gateway_error");
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
        assert!(store.list_index_daily_bars(INDEX_CODE).unwrap().is_empty());
        assert!(!store
            .recent_audit(20)
            .unwrap()
            .iter()
            .any(|entry| entry.action == "decision.fact.backfill"));
    }

    #[tokio::test]
    async fn validates_range_before_calling_gateway() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(fixture_gateway);
        let now = now_after_range();

        let error = backfill_with(&state, &rpc, request(D1, "2026-04-03", true), now)
            .await
            .unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error.code(), "backfill_end_not_historical");

        let error = backfill_with(&state, &rpc, request(D2, D1, true), now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backfill_invalid_range");

        let error = backfill_with(&state, &rpc, request("2026-01-01", "2026-03-05", true), now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backfill_range_too_large");

        let error = backfill_with(&state, &rpc, request("2026-13-40", D2, true), now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "backfill_invalid_date");
        assert!(rpc.calls.lock().unwrap().is_empty());
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn index_history_pages_until_previous_trading_day_is_covered() {
        let rpc = mock_rpc(|method, params| {
            if method != "bars.get" {
                return Err("unexpected".to_owned());
            }
            let start = params["start"].as_u64().unwrap_or(0);
            if start == 0 {
                Ok(index_response(&[(D2, 2980.0), (D1, 2950.0)]))
            } else {
                Ok(index_response(&[(D0, 2900.0), ("2026-03-30", 2880.0)]))
            }
        });
        let bars = fetch_index_history(&rpc, D0).await.unwrap();
        assert_eq!(bars.len(), 4);
        assert_eq!(bars[0].trade_date, "2026-03-30");
        assert_eq!(bars[3].trade_date, D2);
        let calls = rpc.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].1["start"], 0);
        assert_eq!(calls[1].1["start"], 2);
        assert_eq!(calls[0].1["count"], 800);
    }

    #[tokio::test]
    async fn retries_timed_out_stock_bar_chunks_by_splitting_codes() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = mock_rpc(|method, params| {
            if method == "bars.get" && params["kind"] == "stock" {
                let codes = params["code"].as_array().unwrap();
                if codes.len() > 1 {
                    return Err("TimeoutError: operation deadline elapsed".to_owned());
                }
                let code = codes[0].as_str().unwrap().to_owned();
                return Ok(stock_response(&[code]));
            }
            fixture_gateway(method, params)
        });
        let payload = backfill_with(&state, &rpc, request(D2, D2, true), now_after_range())
            .await
            .unwrap();
        let d2 = item(&payload, D2);
        assert_eq!(d2["fact"]["prev_limit_premium"], 7.84);
        assert_eq!(d2["fact"]["prev_lianban_premium"], 10.0);
        assert_eq!(d2["fact"]["big_loss_count"], Value::Null);
        let stock_calls = rpc
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, params)| method == "bars.get" && params["kind"] == "stock")
            .count();
        assert_eq!(stock_calls, 3);
    }
}
