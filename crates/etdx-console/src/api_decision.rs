//! Read-only decision console API.
//!
//! The API exposes deterministic rule output computed from stored T1 market
//! facts plus optional Shanghai Composite index bars. It has no write routes;
//! the LLM/Agent layer, when added later, lives in separate append-only tables
//! and can only read these results, never mutate facts or rule state.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::{MarketDailyFact, Store, StoreError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::clock::{civil_from_days, parse_iso_utc, shanghai_date};
use crate::decision::{
    evaluate_series, IndexBar, RuleDecision, RuleParams, INDEX_CODE, PARAM_VERSION, RULE_VERSION,
};
use crate::server::{ApiError, ConsoleState};
use crate::stock_context::{
    collect_stock_context, STOCK_CONTEXT_DISCLAIMER, STOCK_CONTEXT_VERSION,
};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/decision/day", get(day))
        .route("/api/decision/history", get(history))
        .route("/api/decision/rules", get(rules))
        .route("/api/decision/readiness", get(readiness))
        .route("/api/decision/stocks/{code}", get(stock_context_view))
        .route(
            "/api/decision/stocks/{code}/diagnostics",
            get(stock_diagnostics_view),
        )
}

const HISTORY_DEFAULT_LIMIT: usize = 30;
const HISTORY_MAX_LIMIT: usize = 200;

pub(crate) fn store_error(error: StoreError) -> ApiError {
    ApiError::internal(format!("读取决策数据失败：{error}"))
}

pub(crate) fn no_data() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "decision_no_data",
        "尚无市场日事实（market_daily_fact）",
    )
    .with_hint("决策台只读取已落库的 T1 事实，不生成模拟数据；请先采集或导入市场日事实")
}

pub(crate) fn valid_date(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.len() != 10 {
        return Err(ApiError::bad_request("date 必须为 YYYY-MM-DD"));
    }
    let Some(epoch) = parse_iso_utc(&format!("{trimmed}T00:00:00Z")) else {
        return Err(ApiError::bad_request("date 必须为合法的 YYYY-MM-DD"));
    };
    let (year, month, day) = civil_from_days(epoch.div_euclid(86_400));
    if format!("{year:04}-{month:02}-{day:02}") != trimmed {
        return Err(ApiError::bad_request("date 不是合法的公历日期"));
    }
    Ok(trimmed.to_owned())
}

fn cutoff_epoch(date: &str) -> Result<i64, ApiError> {
    parse_iso_utc(&format!("{date}T07:00:00Z"))
        .ok_or_else(|| ApiError::internal("无法构造决策时点"))
}

fn available_at_epoch(fact: &MarketDailyFact) -> Option<i64> {
    parse_iso_utc(&fact.available_at)
}

fn index_bars_up_to(store: &Store, date: &str) -> Result<Vec<IndexBar>, ApiError> {
    let bars = store
        .list_index_daily_bars(INDEX_CODE)
        .map_err(store_error)?;
    Ok(bars
        .into_iter()
        .filter(|row| row.trade_date.as_str() <= date)
        .map(|row| IndexBar::from_kline(&row))
        .collect())
}

pub(crate) struct EvaluatedDay {
    pub decision: RuleDecision,
    pub index_bars: usize,
    pub evaluated_rows: usize,
    pub excluded_unavailable: usize,
}

impl EvaluatedDay {
    pub(crate) fn index_available(&self) -> bool {
        self.index_bars > 0
    }
}

pub(crate) fn evaluate_day(
    store: &Store,
    raw_date: Option<&str>,
) -> Result<EvaluatedDay, ApiError> {
    let all_facts = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?;
    let Some(latest) = all_facts.last() else {
        return Err(no_data());
    };
    let date = match raw_date {
        Some(raw) => valid_date(raw)?,
        None => latest.trade_date.clone(),
    };
    let target = all_facts
        .iter()
        .find(|row| row.trade_date == date)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "decision_date_not_found",
                format!("{date} 没有市场日事实"),
            )
            .with_hint("请选择已有事实的交易日，或到「数据」页检查事实落库情况")
        })?;
    let cutoff = cutoff_epoch(&date)?;
    if available_at_epoch(target).is_none_or(|at| at > cutoff) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "decision_not_available",
            format!("{date} 的市场日事实尚未到可用时间"),
        )
        .with_hint("available_at 晚于决策时点 15:00（Asia/Shanghai），不得提前使用未来事实"));
    }
    let mut facts = Vec::new();
    let mut excluded_unavailable = 0usize;
    for row in &all_facts {
        if row.trade_date.as_str() > date.as_str() {
            continue;
        }
        if available_at_epoch(row).is_some_and(|at| at <= cutoff) {
            facts.push(row.clone());
        } else {
            excluded_unavailable += 1;
        }
    }
    let index_bars = index_bars_up_to(store, &date)?;
    let decisions =
        evaluate_series(&facts, &index_bars, &RuleParams::default()).map_err(ApiError::internal)?;
    let Some(decision) = decisions.into_iter().last() else {
        return Err(ApiError::internal("规则引擎未返回决策"));
    };
    if decision.trade_date != date {
        return Err(ApiError::internal("规则引擎返回的交易日与请求不一致"));
    }
    Ok(EvaluatedDay {
        decision,
        index_bars: index_bars.len(),
        evaluated_rows: facts.len(),
        excluded_unavailable,
    })
}

fn day_payload(store: &Store, raw_date: Option<&str>) -> Result<Value, ApiError> {
    let day = evaluate_day(store, raw_date)?;
    Ok(json!({
        "decision": day.decision,
        "index_context": {
            "code": INDEX_CODE,
            "bars": day.index_bars,
            "available": day.index_available(),
        },
        "evaluated_rows": day.evaluated_rows,
        "excluded_unavailable": day.excluded_unavailable,
    }))
}

async fn day(State(state): State<Arc<ConsoleState>>, Query(query): Query<DayQuery>) -> Response {
    let store = state.store_handle();
    let raw_date = query.date;
    match tokio::task::spawn_blocking(move || day_payload(&store, raw_date.as_deref())).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct DayQuery {
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HistoryQuery {
    from: Option<String>,
    to: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

fn decision_summary(decision: &RuleDecision) -> Value {
    json!({
        "trade_date": decision.trade_date,
        "as_of": decision.as_of,
        "decision_time": decision.decision_time,
        "data_status": decision.data_status,
        "phase": {
            "code": decision.phase.code,
            "label": decision.phase.label,
            "band": decision.phase.band,
            "cap_pct": decision.phase.cap_pct,
        },
        "direction": {
            "code": decision.direction.code,
            "label": decision.direction.label,
        },
        "position": {
            "code": decision.position.code,
            "label": decision.position.label,
        },
        "quadrant": {
            "code": decision.quadrant.code,
            "label": decision.quadrant.label,
        },
        "veto": {
            "tier": decision.veto.tier,
            "label": decision.veto.label,
        },
        "action": {
            "allowed": decision.action.allowed,
            "flow": decision.action.flow,
            "flow_label": decision.action.flow_label,
            "status": decision.action.status,
            "cap_pct": decision.action.cap_pct,
        },
        "gates": decision.gates.iter().map(|gate| json!({
            "rule_id": gate.rule_id,
            "status": gate.status,
            "reason": gate.reason,
        })).collect::<Vec<_>>(),
        "skipped_count": decision.skipped.len(),
        "facts_digest": decision.facts_digest,
        "decision_digest": decision.decision_digest,
    })
}

fn history_payload(store: &Store, query: &HistoryQuery) -> Result<Value, ApiError> {
    let limit = query.limit.unwrap_or(HISTORY_DEFAULT_LIMIT);
    if !(1..=HISTORY_MAX_LIMIT).contains(&limit) {
        return Err(ApiError::bad_request(format!(
            "limit 必须在 1..={HISTORY_MAX_LIMIT} 之间"
        )));
    }
    let offset = query.offset.unwrap_or(0);
    let from = query.from.as_deref().map(valid_date).transpose()?;
    let to = query.to.as_deref().map(valid_date).transpose()?;
    if let (Some(from), Some(to)) = (&from, &to) {
        if from > to {
            return Err(ApiError::bad_request("from 不能晚于 to"));
        }
    }
    let all_facts = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?;
    let mut matched: Vec<&MarketDailyFact> = all_facts
        .iter()
        .filter(|row| {
            from.as_deref()
                .is_none_or(|value| row.trade_date.as_str() >= value)
        })
        .filter(|row| {
            to.as_deref()
                .is_none_or(|value| row.trade_date.as_str() <= value)
        })
        .collect();
    matched.sort_by(|a, b| b.trade_date.cmp(&a.trade_date));
    let total = matched.len();
    let target_rows: Vec<MarketDailyFact> = matched
        .into_iter()
        .skip(offset)
        .take(limit)
        .cloned()
        .collect();
    let all_bars = store
        .list_index_daily_bars(INDEX_CODE)
        .map_err(store_error)?;
    let params = RuleParams::default();
    let mut items = Vec::new();
    let mut unavailable = 0usize;
    for target in &target_rows {
        let cutoff = cutoff_epoch(&target.trade_date)?;
        let target_available = available_at_epoch(target).is_some_and(|at| at <= cutoff);
        if !target_available {
            unavailable += 1;
            continue;
        }
        let prefix: Vec<MarketDailyFact> = all_facts
            .iter()
            .filter(|row| row.trade_date.as_str() <= target.trade_date.as_str())
            .filter(|row| available_at_epoch(row).is_some_and(|at| at <= cutoff))
            .cloned()
            .collect();
        let bars: Vec<IndexBar> = all_bars
            .iter()
            .filter(|row| row.trade_date.as_str() <= target.trade_date.as_str())
            .map(IndexBar::from_kline)
            .collect();
        let decisions = evaluate_series(&prefix, &bars, &params).map_err(ApiError::internal)?;
        if let Some(decision) = decisions.into_iter().last() {
            items.push(decision_summary(&decision));
        }
    }
    Ok(json!({
        "items": items,
        "total": total,
        "offset": offset,
        "limit": limit,
        "unavailable": unavailable,
        "from": from,
        "to": to,
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
    }))
}

async fn history(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<HistoryQuery>,
) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || history_payload(&store, &query)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

pub(crate) fn rules_payload() -> Value {
    let params = RuleParams::default();
    json!({
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "params": {
            "stage_window": params.stage_window,
            "pos_h60_threshold": params.pos_h60_threshold,
            "position_threshold": params.position_threshold,
            "high_broken_rate_pct": params.high_broken_rate_pct,
            "breadth_min": params.breadth_min,
            "ice_zt_max": params.ice_zt_max,
            "cluster_gap_days": params.cluster_gap_days,
            "break_confirm_days": params.break_confirm_days,
            "kp_confirm_lag": params.kp_confirm_lag,
        },
        "actions_order": ["新增", "加仓", "补仓", "接力", "持有", "卖出"],
        "rules": [
            {
                "rule_id": "R-E-01",
                "name": "方向判定",
                "layer": "效应层",
                "status": "active",
                "summary": "昨日涨停溢价>0、昨日连板溢价>0、大面家数收敛（big_loss_count(t) < big_loss_count(t-1)）三项中 ≥2 项为正 → 赚钱，否则亏钱；任一核心输入缺失或首个交易日 → UNKNOWN。",
                "missing_behavior": "UNKNOWN；不生成方向 veto，但象限降级，flow 只减不增"
            },
            {
                "rule_id": "R-E-02",
                "name": "位置判定",
                "layer": "效应层",
                "status": "active",
                "summary": "锚点 = 最近冰点候选日（涨停数 ≤30）；pos_h = 当前最高板 / 锚点以来最高板峰值；≥0.8 → 高位，否则低位。",
                "missing_behavior": "无锚点或高度缺失 → UNKNOWN"
            },
            {
                "rule_id": "R-E-03",
                "name": "象限合成",
                "layer": "效应层",
                "status": "active",
                "summary": "方向 × 位置 → 低位赚钱 / 高位赚钱 / 高位亏钱 / 低位亏钱。",
                "missing_behavior": "任一轴 UNKNOWN → 象限 UNKNOWN，flow 只减不增"
            },
            {
                "rule_id": "R-E-04",
                "name": "约束合成与 D38 方向 veto",
                "layer": "效应层",
                "status": "active",
                "summary": "允许动作 = 阶段 allow ∧ 剔除 veto ∧ 未触发硬门。D38：方向=亏钱且 prem<0 且 big_dd(t) ≥ big_dd(t-1) → 强否决 {新增,加仓,补仓,接力,持有}；其余亏钱 → 半否决 {新增,加仓,补仓,接力}；赚钱 → 空。卖出永不被 veto。",
                "missing_behavior": "方向 UNKNOWN → 不产生 veto；硬门 skipped → 仅保留持有/卖出"
            },
            {
                "rule_id": "R-E-05",
                "name": "切换留痕",
                "layer": "效应层",
                "status": "active",
                "summary": "记录阶段、方向、位置、象限、veto 的变化，输出 axis_flip_evidence[]。",
                "missing_behavior": "无前一日决策时仅记录当前状态"
            },
            {
                "rule_id": "R-E-06",
                "name": "阶段重判",
                "layer": "效应层",
                "status": "suspended",
                "summary": "原用于分歧×低位时的阶段重判；D39 的 M4 四相位状态机没有分歧阶段，当前挂起保留。",
                "missing_behavior": "不参与动作许可"
            },
            {
                "rule_id": "R-M-03",
                "name": "冰点簇与 KP",
                "layer": "市场层",
                "status": "active",
                "summary": "候选日 = 涨停数 ≤30；相邻候选日间隔 ≤3 个交易日归入同一簇；KP = 簇内上证指数最低价最小值。当前簇供冰点确认使用，严格完成簇（最后候选日距今 ≥4 交易日）供 R-M-04 使用。",
                "missing_behavior": "缺少指数最低价 → KP 未知，相关分支 skipped"
            },
            {
                "rule_id": "R-M-04",
                "name": "指数走弱锁（系统性风险硬门）",
                "layer": "市场层",
                "status": "active",
                "summary": "严格完成冰点簇 KP：上证指数连续 2 日收盘 < KP 且（下跌家数占比 ≥0.8 或 跌停数 > 涨停数）→ 触发锁定；解除需收盘站回 KP 且亏钱效应不再泛滥。锁定期间强制空仓、总 cap=0，仅保留风险降低动作。",
                "missing_behavior": "缺少已完成簇 KP、指数日线或家数 → skipped（不默认通过），动作仅保留持有/卖出"
            },
            {
                "rule_id": "R-M-05",
                "name": "M4 四相位状态机",
                "layer": "市场层",
                "status": "active",
                "summary": "状态只在 {PRE, 冰点, 修复, 发酵, 退潮} 中；hi60 = 当前最高板 / 最近 60 日最高板峰值 ≥0.8。PRE→冰点(候选)；冰点→修复(方向UP∧涨停数>30 或 冰点确认三条件)；修复→冰点(候选 或 方向DOWN∧收盘<KP)；修复→发酵(连续2日 hi60∧方向UP)；发酵→退潮(方向DOWN)；退潮→修复(连续2日 方向UP∧低位赚钱)。",
                "missing_behavior": "PRE 约束 UNKNOWN；确认三条件缺指数/成交额时跳过该分支并记录 skipped"
            },
            {
                "rule_id": "H-HEAT-01",
                "name": "高风险硬门：炸板率",
                "layer": "市场层",
                "status": "active",
                "summary": "炸板率 > 45% → 硬门触发，仅保留风险降低动作；≤45% 通过。",
                "missing_behavior": "broken_rate 缺失 → skipped（不默认通过），动作仅保留持有/卖出"
            },
            {
                "rule_id": "H-HEAT-02",
                "name": "2进3晋级率提示",
                "layer": "描述层",
                "status": "descriptive",
                "summary": "promotion_2to3 == 0 仅作描述提示。",
                "missing_behavior": "缺失 → unknown，不影响动作"
            },
            {
                "rule_id": "H-HEAT-03",
                "name": "涨跌家数广度提示",
                "layer": "描述层",
                "status": "descriptive",
                "summary": "上涨家数 /（上涨+下跌）< 0.2 仅作描述提示，不是硬门。",
                "missing_behavior": "缺失 → unknown，不影响动作"
            },
            {
                "rule_id": "R-M-01",
                "name": "环境状态与三区",
                "layer": "市场层",
                "status": "not_enabled",
                "summary": "环境状态/冰点区-临界区-沸点区仅作描述，未参与动作许可。",
                "missing_behavior": "未启用"
            },
            {
                "rule_id": "R-M-02",
                "name": "五步预算与 band",
                "layer": "市场层",
                "status": "not_enabled",
                "summary": "D39 起 band 只查 M4 相位预算表 B0–B6；五步子相位仅描述，不单独计算 cap。",
                "missing_behavior": "未启用"
            }
        ],
        "phase_bands": [
            { "phase": "PRE", "label": "PRE", "status": "unknown", "band": null, "band_label": null, "cap_pct": null, "note": "首个冰点候选前；约束 UNKNOWN，只减不增" },
            { "phase": "ICE", "label": "冰点", "status": "active", "band": "B0", "band_label": "冻结", "cap_pct": 0, "note": "冻结：只减不增" },
            { "phase": "REPAIR", "label": "修复", "status": "active", "band": "B1", "band_label": "试错", "cap_pct": 3, "note": "试错仓 3 成" },
            { "phase": "FERMENT", "label": "发酵", "status": "active", "band": "B2", "band_label": "确认", "cap_pct": 5, "note": "确认仓 5 成" },
            { "phase": "EBB", "label": "退潮", "status": "active", "band": "B6", "band_label": "切换", "cap_pct": 1, "note": "切换仓 1 成" }
        ],
        "stage_allow": {
            "PRE": [],
            "ICE": ["卖出"],
            "REPAIR": ["新增", "持有", "卖出"],
            "FERMENT": ["新增", "加仓", "补仓", "接力", "持有", "卖出"],
            "EBB": ["新增", "持有", "卖出"]
        },
        "gate_policy": {
            "triggered": "仅保留卖出；R-M-04 触发时 cap=0",
            "skipped": "仅保留持有/卖出；不默认通过，不新增风险",
            "unknown_quadrant": "剔除 新增/加仓/补仓/接力（只减不增）"
        },
        "disabled_bands": ["B3", "B4", "B5"],
        "description_labels": [
            { "id": "hi3", "note": "高潮/分歧仅保留描述层标签（hi3），不是 M4 阶段，也不产生阶段 allow/cap" }
        ],
        "manual_red_lines": [
            { "id": "退潮期", "note": "未编码为判定式，需人工核对；不伪造通过/告警" },
            { "id": "连板断层", "note": "未编码为判定式，需人工核对；不伪造通过/告警" },
            { "id": "题材一日游", "note": "未编码为判定式，需人工核对；不伪造通过/告警" }
        ],
        "not_enabled": [
            { "group": "T2–T4 分层规则（正式诊断 v1）", "note": "R-L-01~04 / R-T-01~04 / R-S-01~02 已正式编码为确定性诊断规则 v1（schema v22，可选 theme_code），不参与动作许可；R-S-03~07 因缺计划/行情/选股池/持仓输入保持未启用" },
            { "group": "R-P / R-X 系列", "note": "尚未启用" },
            { "group": "G0–G9 预算/执行子规则", "note": "尚未启用，当前预算仅按相位 band 与单票/持仓约束展示" },
            { "group": "交易执行与券商下单", "note": "P0–P3 均不接入下单；决策台只读" }
        ],
        "constraints": {
            "total_cap_pct": "阶段 band cap（成，1 成=10%）；R-M-04 锁定为 0",
            "single_stock_cap_pct": 30.0,
            "single_stock_board_cap_pct": 20.0,
            "holdings_min": 3,
            "holdings_max": 5,
            "same_theme_no_stack": true,
            "note": "单票/持仓约束为展示常量，尚未接入仓位计算"
        },
        "notes": [
            "规则引擎只读事实，输出确定性结果；LLM 解释层不得改参数/规则/状态、不得越过硬门、不得下单。",
            "未知或 skipped 不得默认为通过；不得用假数据补齐缺失字段。",
            "证据只引用 as_of 前已可用的事实，并对事实与决策计算摘要（facts_digest / decision_digest）。"
        ]
    })
}

async fn rules() -> Response {
    Json(rules_payload()).into_response()
}

fn readiness_payload(store: &Store) -> Result<Value, ApiError> {
    let facts = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?;
    let bars = store
        .list_index_daily_bars(INDEX_CODE)
        .map_err(store_error)?;
    let latest = facts.last();
    let missing_core: Vec<String> = latest
        .map(|row| {
            row.missing_core_fields()
                .into_iter()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let latest_complete = latest.is_some() && missing_core.is_empty();
    let latest_index = bars.last().map(|row| row.trade_date.clone());
    let latest_available_at = latest.map(|row| row.available_at.clone());
    Ok(json!({
        "state": "ready",
        "ready": latest_complete,
        "full_gate_ready": latest_complete && !bars.is_empty(),
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "market_fact": {
            "count": facts.len(),
            "latest_trade_date": latest.map(|row| row.trade_date.clone()),
            "latest_available_at": latest_available_at,
            "latest_core_complete": latest_complete,
            "missing_core_fields": missing_core,
            "note": "T1 市场日事实来自已落库数据（支持本地 JSON 导入、网关收盘后手动/定时汇总与历史区间回填）；决策台不会从其他表合成缺失字段。"
        },
        "index_context": {
            "code": INDEX_CODE,
            "bars": bars.len(),
            "latest_trade_date": latest_index,
            "available": !bars.is_empty(),
            "note": "上证指数日线用于 R-M-05 冰点确认、修复→冰点分支与 R-M-04 指数走弱锁；缺失时相关分支标记 skipped，且硬门 skipped 不默认通过。"
        },
        "pending": [
            { "rule_id": "R-E-06", "status": "suspended", "note": "D39 后无分歧阶段，挂起" },
            { "rule_id": "R-M-01 / R-M-02", "status": "not_enabled", "note": "环境状态与五步预算仅描述层" },
            { "rule_id": "R-S-03–07", "status": "not_enabled", "note": "T2–T4 正式诊断 v1 已实现 R-L/R-T/R-S-01/02（不参与动作许可）；R-S-03–07 依赖计划/白名单/行情/持仓输入，仍未启用" },
            { "rule_id": "三红线：退潮期 / 连板断层 / 题材一日游", "status": "manual", "note": "未编码为判定式，需人工核对，不伪造通过" }
        ],
        "limitations": [
            "P0 只读市场层 T1 规则；没有 Agent 研判、新闻/公告研究或自动执行。",
            "T1 事实支持本地 JSON 导入、网关收盘后手动/定时汇总与历史区间回填并写审计；缺失字段留空并报告诊断（历史回填的 big_loss_count 恒留空），可用日期仍由已落库 market_daily_fact 决定。",
            "T2–T4 分层事实表（schema v22，T3 可选 theme_code）支持本地 JSON 显式导入与只读查看；R-L-01~04 / R-T-01~04 / R-S-01~02 提供正式诊断 v1（不参与动作许可，UNKNOWN 不视为通过），R-S-03~07 因缺计划/行情/选股池/持仓输入仍未启用。",
            "缺少指数日线时 R-M-04 与冰点确认分支为 skipped，不生成虚构结果。"
        ]
    }))
}

async fn readiness(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || readiness_payload(&store)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Resolve the decision date used for local stock fact availability. Explicit
/// `date` wins, otherwise the latest stored market fact date, otherwise today
/// in Asia/Shanghai.
pub(crate) fn stock_as_of_date(store: &Store, raw_date: Option<&str>) -> Result<String, ApiError> {
    if let Some(raw) = raw_date.map(str::trim).filter(|value| !value.is_empty()) {
        return valid_date(raw);
    }
    let latest = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?
        .last()
        .map(|row| row.trade_date.clone());
    match latest {
        Some(date) => valid_date(&date),
        None => Ok(shanghai_date(crate::clock::now_epoch())),
    }
}

#[derive(Debug, Deserialize)]
struct StockQuery {
    date: Option<String>,
}

fn stock_availability_text() -> &'static str {
    "本地已落库个股事实仅在业务日期与抓取日期均不晚于 as_of_date 时才可用；含业务日期的时效事实缺失或无法解析业务日期视为不可用，无业务日期的快照类事实仅以抓取日期约束；缺失与仅原始行显式标记，不补值、不触网"
}

fn stock_context_payload(
    store: &Store,
    code: &str,
    raw_date: Option<&str>,
) -> Result<Value, ApiError> {
    let as_of = stock_as_of_date(store, raw_date)?;
    let context = collect_stock_context(store, code, &as_of).map_err(store_error)?;
    let diagnostics = context.diagnostics_value();
    Ok(json!({
        "code": context.code,
        "as_of_date": as_of,
        "context_version": STOCK_CONTEXT_VERSION,
        "availability": {
            "decision_date": context.as_of_date,
            "rule": stock_availability_text(),
        },
        "sections": context.sections_json(),
        "citations": context.citations(),
        "missing_sections": context.missing_sections(),
        "raw_only_sections": context.raw_only_sections(),
        "raw_rows_count": context.raw_rows_count,
        "raw_sections": context.raw_sections_json(),
        "diagnostics": {
            "rule_version": diagnostics["rule_version"],
            "param_version": diagnostics["param_version"],
            "diagnostic_only": true,
            "rules": diagnostics["rules"],
            "missing_inputs": diagnostics["missing_inputs"],
        },
        "policy": {
            "read_only": true,
            "local_only": true,
            "external_model": false,
            "diagnostic_only": true,
            "affects_rules": false,
            "affects_gates": false,
            "affects_orders": false,
            "affects_paper": false,
            "orders": false,
        },
        "disclaimer": STOCK_CONTEXT_DISCLAIMER,
    }))
}

fn stock_diagnostics_payload(
    store: &Store,
    code: &str,
    raw_date: Option<&str>,
) -> Result<Value, ApiError> {
    let as_of = stock_as_of_date(store, raw_date)?;
    let context = collect_stock_context(store, code, &as_of).map_err(store_error)?;
    let mut view = context.diagnostics_value();
    if let Some(object) = view.as_object_mut() {
        object.insert("code".to_owned(), json!(context.code));
        object.insert("as_of_date".to_owned(), json!(context.as_of_date));
        object.insert("context_version".to_owned(), json!(STOCK_CONTEXT_VERSION));
        object.insert(
            "availability".to_owned(),
            json!({
                "decision_date": context.as_of_date,
                "rule": stock_availability_text(),
            }),
        );
        object.insert(
            "raw_only_sections".to_owned(),
            json!(context.raw_only_sections()),
        );
        object.insert(
            "missing_sections".to_owned(),
            json!(context.missing_sections()),
        );
    }
    Ok(view)
}

async fn stock_context_view(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<StockQuery>,
) -> Response {
    let Some(code) = crate::api_stocks::normalize_code(&code) else {
        return ApiError::bad_request("code 必须为 6 位股票代码（可带 sh/sz/bj 前缀）")
            .into_response();
    };
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || {
        stock_context_payload(&store, &code, query.date.as_deref())
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn stock_diagnostics_view(
    State(state): State<Arc<ConsoleState>>,
    Path(code): Path<String>,
    Query(query): Query<StockQuery>,
) -> Response {
    let Some(code) = crate::api_stocks::normalize_code(&code) else {
        return ApiError::bad_request("code 必须为 6 位股票代码（可带 sh/sz/bj 前缀）")
            .into_response();
    };
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || {
        stock_diagnostics_payload(&store, &code, query.date.as_deref())
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use etdx_store::MarketDailyFact;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;

    fn fact(date: &str, zt: i64) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(zt),
            limit_down_count: Some(10),
            broken_count: Some(20),
            broken_rate: Some(20.0),
            promotion_1to2: Some(0.4),
            promotion_2to3: Some(0.35),
            prev_limit_premium: Some(1.9),
            prev_lianban_premium: Some(2.4),
            max_ladder_height: Some(4),
            big_loss_count: Some(40),
            heat_synthetic: Some(65.0),
            turnover_wan_yi: Some(1.8),
            index_pct: Some(0.6),
            data_version: "v-test".to_owned(),
            source_run_ids: Some("1".to_owned()),
            available_at: format!("{date}T07:00:00.000Z"),
            captured_at: format!("{date}T07:01:00.000Z"),
        }
    }

    async fn call(state: Arc<ConsoleState>, uri: &str) -> (StatusCode, Value) {
        let response = crate::server::router(state)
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
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn day_returns_404_when_no_facts_exist() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store);
        let (status, body) = call(state, "/api/decision/day").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "decision_no_data");
        assert!(body["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("不生成模拟数据"));
    }

    #[tokio::test]
    async fn day_returns_decision_and_enforces_available_at() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        store
            .upsert_market_daily_fact(&fact("2026-04-02", 60))
            .unwrap();
        let mut future = fact("2026-04-03", 80);
        future.available_at = "2026-04-03T09:00:00.000Z".to_owned();
        store.upsert_market_daily_fact(&future).unwrap();
        let state = crate::server::test_console_state(store);

        let (status, body) = call(state.clone(), "/api/decision/day?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["decision"]["trade_date"], "2026-04-02");
        assert_eq!(body["decision"]["phase"]["code"], "REPAIR");
        assert_eq!(body["decision"]["direction"]["code"], "PROFIT");
        assert_eq!(body["index_context"]["available"], false);
        let gate = body["decision"]["gates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|gate| gate["rule_id"] == "R-M-04")
            .unwrap();
        assert_eq!(gate["status"], "skipped");
        assert_eq!(
            body["decision"]["action"]["allowed"],
            json!(["持有", "卖出"])
        );

        let (status, body) = call(state.clone(), "/api/decision/day?date=2026-04-03").await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "decision_not_available");

        let (status, body) = call(state, "/api/decision/day?date=2026-04-04").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "decision_date_not_found");
    }

    #[tokio::test]
    async fn invalid_date_is_rejected() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        let state = crate::server::test_console_state(store);
        for uri in [
            "/api/decision/day?date=2026-2-30",
            "/api/decision/day?date=2026-02-31",
            "/api/decision/day?date=not-a-date",
        ] {
            let (status, body) = call(state.clone(), uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
            assert_eq!(body["error"]["code"], "invalid_request");
        }
    }

    #[tokio::test]
    async fn history_returns_newest_first_and_skips_unavailable_targets() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        for (date, zt) in [("2026-04-01", 25), ("2026-04-02", 60), ("2026-04-03", 80)] {
            store.upsert_market_daily_fact(&fact(date, zt)).unwrap();
        }
        let mut future = fact("2026-04-04", 80);
        future.available_at = "2026-04-04T10:00:00.000Z".to_owned();
        store.upsert_market_daily_fact(&future).unwrap();
        let state = crate::server::test_console_state(store);

        let (status, body) = call(
            state.clone(),
            "/api/decision/history?from=2026-04-01&to=2026-04-04&limit=10",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total"], 4);
        assert_eq!(body["unavailable"], 1);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["trade_date"], "2026-04-03");
        assert_eq!(items[2]["trade_date"], "2026-04-01");
        assert_eq!(items[2]["direction"]["code"], "UNKNOWN");

        let (status, body) = call(state.clone(), "/api/decision/history?limit=0").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"]["message"].as_str().unwrap().contains("limit"));
        let (status, _) = call(state, "/api/decision/history?from=2026-04-05&to=2026-04-01").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn rules_catalog_names_active_suspended_and_manual_items() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store);
        let (status, body) = call(state, "/api/decision/rules").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["rule_version"], RULE_VERSION);
        let rules = body["rules"].as_array().unwrap();
        let find = |id: &str| rules.iter().find(|rule| rule["rule_id"] == id).unwrap();
        assert_eq!(find("R-E-01")["status"], "active");
        assert_eq!(find("R-E-06")["status"], "suspended");
        assert_eq!(find("H-HEAT-02")["status"], "descriptive");
        assert_eq!(body["disabled_bands"], json!(["B3", "B4", "B5"]));
        assert_eq!(body["stage_allow"]["ICE"], json!(["卖出"]));
        assert_eq!(body["stage_allow"]["PRE"], json!([]));
        assert_eq!(body["manual_red_lines"].as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn stock_context_and_diagnostics_are_read_only_with_provenance_and_missing() {
        use etdx_store::{StockF10RawRow, StockProfileRow, StockViolationRow};

        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_market_daily_fact(&fact("2026-04-02", 60))
            .unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let (status, before) = call(state.clone(), "/api/decision/day?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{before}");
        assert!(store.recent_audit(10).unwrap().is_empty());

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
                themes_json: Some("[]".to_owned()),
                source: "f10.company_profile:8".to_owned(),
                fetched_at: "2026-04-02T02:00:00.000Z".to_owned(),
                run_id: Some(21),
            })
            .unwrap();
        store
            .upsert_stock_violation(&StockViolationRow {
                code: "sz000034".to_owned(),
                row_key: "rec-1".to_owned(),
                detail_id: Some("rec-1".to_owned()),
                filing_date: Some("2026-03-20".to_owned()),
                progress: Some("立案".to_owned()),
                penalty_decision: None,
                penalty_published_date: None,
                case_type: None,
                extension: None,
                query_key: "q1:a".to_owned(),
                source: "f10.governance:wgcl".to_owned(),
                fetched_at: "2026-04-02T02:01:00.000Z".to_owned(),
                run_id: Some(22),
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_f10_raw_row(&StockF10RawRow {
                code: "sz000034".to_owned(),
                entry: "CWServ.tdxf10_gg_cwzd".to_owned(),
                section: "cwldjfx".to_owned(),
                query_key: "q1:a".to_owned(),
                result_set: 0,
                row_ordinal: 0,
                row_key: "rs0:r0".to_owned(),
                columns_json: "[\"T001\"]".to_owned(),
                row_cells_json: None,
                row_json: "{\"T001\":\"raw-only\"}".to_owned(),
                source: "f10.finance_diagnosis".to_owned(),
                fetched_at: "2026-04-02T02:02:00.000Z".to_owned(),
                run_id: Some(23),
            })
            .unwrap();

        let (status, body) =
            call(state.clone(), "/api/decision/stocks/000034?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["code"], "sz000034");
        assert_eq!(body["as_of_date"], "2026-04-02");
        assert_eq!(
            body["context_version"],
            crate::stock_context::STOCK_CONTEXT_VERSION
        );
        assert_eq!(body["policy"]["read_only"], true);
        assert_eq!(body["policy"]["orders"], false);
        let sections = body["sections"].as_array().unwrap();
        let profile = sections.iter().find(|s| s["section"] == "profile").unwrap();
        assert_eq!(profile["status"], "present");
        assert_eq!(profile["items"][0]["source"], "f10.company_profile:8");
        assert_eq!(
            profile["items"][0]["fetched_at"],
            "2026-04-02T02:00:00.000Z"
        );
        assert_eq!(profile["items"][0]["run_id"], 21);
        assert_eq!(
            profile["items"][0]["citation"],
            "stock:sz000034:profile:latest"
        );
        let governance = sections
            .iter()
            .find(|s| s["section"] == "governance")
            .unwrap();
        assert_eq!(governance["status"], "present");
        assert_eq!(
            governance["items"][0]["citation"],
            "stock:sz000034:governance:rec-1"
        );
        let diagnoses = sections
            .iter()
            .find(|s| s["section"] == "diagnoses")
            .unwrap();
        assert_eq!(diagnoses["status"], "raw_only");
        let northbound = sections
            .iter()
            .find(|s| s["section"] == "northbound")
            .unwrap();
        assert_eq!(northbound["status"], "missing");
        assert_eq!(northbound["items"], json!([]));
        assert!(body["citations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == "stock:sz000034:profile:latest"));
        assert!(body["raw_only_sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == "diagnoses"));
        let diagnostic_rules = body["diagnostics"]["rules"].as_array().unwrap();
        assert_eq!(diagnostic_rules.len(), 7);

        let (status, diagnostics) = call(
            state.clone(),
            "/api/decision/stocks/000034/diagnostics?date=2026-04-02",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{diagnostics}");
        assert_eq!(
            diagnostics["rule_version"],
            crate::stock_context::STOCK_DIAG_RULE_VERSION
        );
        assert_eq!(diagnostics["diagnostic_only"], true);
        assert_eq!(diagnostics["policy"]["affects_rules"], false);
        assert_eq!(diagnostics["policy"]["affects_gates"], false);
        assert_eq!(diagnostics["policy"]["affects_orders"], false);
        assert_eq!(diagnostics["policy"]["affects_paper"], false);
        let rule = diagnostics["rules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|rule| rule["rule_id"] == "S-D-04")
            .unwrap();
        assert_eq!(rule["status"], "unknown");
        assert_eq!(rule["missing_inputs"], json!(["northbound"]));

        // Earlier decision date hides the facts fetched on 2026-04-02.
        let (status, earlier) =
            call(state.clone(), "/api/decision/stocks/000034?date=2026-04-01").await;
        assert_eq!(status, StatusCode::OK, "{earlier}");
        assert_eq!(earlier["citations"], json!([]));
        assert_eq!(
            earlier["sections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["section"] == "profile")
                .unwrap()["status"],
            "missing"
        );

        // The P0 decision output is unchanged by reading or seeding stock facts.
        let (status, after) = call(state.clone(), "/api/decision/day?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{after}");
        assert_eq!(after, before);
        assert!(!after.to_string().contains("stock:"));

        let (status, invalid) = call(state.clone(), "/api/decision/stocks/abc").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(invalid["error"]["code"], "invalid_request");
        let (status, invalid) = call(state.clone(), "/api/decision/stocks/000034?date=bad").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(invalid["error"]["code"], "invalid_request");
        assert!(store.recent_audit(10).unwrap().is_empty());
    }

    #[tokio::test]
    async fn readiness_reports_facts_and_missing_index_context() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store.clone());
        let (status, body) = call(state.clone(), "/api/decision/readiness").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ready"], false);
        assert_eq!(body["market_fact"]["count"], 0);

        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        let (status, body) = call(state, "/api/decision/readiness").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ready"], true);
        assert_eq!(body["full_gate_ready"], false);
        assert_eq!(body["index_context"]["available"], false);
        assert_eq!(body["pending"].as_array().unwrap().len(), 4);
    }
}
