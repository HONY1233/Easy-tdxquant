//! Deterministic market/effect rule engine (D1–D40 market-layer slice).
//!
//! Read-only: takes T1 market facts and optional Shanghai Composite index
//! bars, returns a deterministic decision. It never writes facts, never calls
//! a model and never accepts caller overrides. Thresholds are compiled
//! parameters; changing any of them is a rule change and requires a version
//! bump.

use std::collections::BTreeMap;

use etdx_store::{KlineRow, MarketDailyFact};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const RULE_VERSION: &str = "rules-2026-12-20.1";
pub const PARAM_VERSION: &str = "params-2026-12-20.1";
pub const INDEX_CODE: &str = "sh000001";

pub const ACTIONS: [&str; 6] = ["新增", "加仓", "补仓", "接力", "持有", "卖出"];

/// All tunables in one place; values mirror the documented D25/D27–D39 rules.
#[derive(Debug, Clone)]
pub struct RuleParams {
    /// Rolling window for the M4 phase height ratio (D39).
    pub stage_window: usize,
    /// `max_ladder / rolling peak >= threshold` (D39).
    pub pos_h60_threshold: f64,
    /// R-E-02 height position threshold (D5/D30).
    pub position_threshold: f64,
    /// H-HEAT-01 hard gate: broken rate strictly above this fails (D35).
    pub high_broken_rate_pct: f64,
    /// H-HEAT-03 hint and the D25 down-ratio mirror (`down/(up+down) >= 0.8`).
    pub breadth_min: f64,
    /// D33 ice candidate upper bound on limit-up count.
    pub ice_zt_max: i64,
    /// D33 adjacent ice candidates within this gap belong to one cluster.
    pub cluster_gap_days: usize,
    /// D25 consecutive closes below KP for the index-weakness condition.
    pub break_confirm_days: usize,
    /// D25/D32 strict completion lag for a finished ice cluster's KP.
    pub kp_confirm_lag: usize,
}

impl Default for RuleParams {
    fn default() -> Self {
        Self {
            stage_window: 60,
            pos_h60_threshold: 0.8,
            position_threshold: 0.8,
            high_broken_rate_pct: 45.0,
            breadth_min: 0.2,
            ice_zt_max: 30,
            cluster_gap_days: 3,
            break_confirm_days: 2,
            kp_confirm_lag: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexBar {
    pub trade_date: String,
    pub low: Option<f64>,
    pub close: Option<f64>,
}

impl IndexBar {
    pub fn from_kline(row: &KlineRow) -> Self {
        Self {
            trade_date: row.trade_date.clone(),
            low: row.low,
            close: row.close,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectionSignal {
    pub field: &'static str,
    pub label: &'static str,
    pub value: Option<f64>,
    pub positive: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectionOutput {
    pub code: String,
    pub label: String,
    pub status: String,
    pub signals: Vec<DirectionSignal>,
    pub positive_count: Option<u8>,
    pub strong_signal: bool,
    pub strong_reason: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PositionOutput {
    pub code: String,
    pub label: String,
    pub status: String,
    pub ratio: Option<f64>,
    pub current: Option<f64>,
    pub peak: Option<f64>,
    pub anchor_date: Option<String>,
    pub threshold: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuadrantOutput {
    pub code: String,
    pub label: String,
    pub status: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhaseOutput {
    pub code: String,
    pub label: String,
    pub status: String,
    pub band: Option<String>,
    pub band_label: Option<String>,
    pub cap_pct: Option<f64>,
    pub hi60: Option<bool>,
    pub stage_window: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VetoOutput {
    pub tier: String,
    pub label: String,
    pub actions: Vec<String>,
    pub strong_signal: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GateOutput {
    pub rule_id: &'static str,
    pub name: &'static str,
    pub status: String,
    pub value: Option<f64>,
    pub threshold: Option<f64>,
    pub reason: String,
    pub audit: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct HintOutput {
    pub rule_id: &'static str,
    pub name: &'static str,
    pub status: String,
    pub value: Option<f64>,
    pub threshold: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BudgetConstraints {
    pub total_cap_pct: Option<f64>,
    pub single_stock_cap_pct: f64,
    pub single_stock_board_cap_pct: f64,
    pub holdings_min: u32,
    pub holdings_max: u32,
    pub same_theme_no_stack: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionOutput {
    pub allowed: Vec<String>,
    pub forbidden: Vec<String>,
    pub stage_allow: Vec<String>,
    pub flow: String,
    pub flow_label: String,
    pub cap_pct: Option<f64>,
    pub status: String,
    pub reason: String,
    pub unknown_reason: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkippedRule {
    pub rule_id: String,
    pub code: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransitionOutput {
    pub previous_phase: Option<String>,
    pub previous_quadrant: Option<String>,
    pub previous_veto_tier: Option<String>,
    pub axis_flip_evidence: Vec<String>,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvidenceItem {
    pub rule_id: &'static str,
    pub title: String,
    pub fields: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleDecision {
    pub trade_date: String,
    pub as_of: Option<String>,
    pub decision_time: String,
    pub rule_version: &'static str,
    pub param_version: &'static str,
    pub data_version: String,
    pub facts_digest: String,
    pub decision_digest: String,
    pub data_status: String,
    pub fact: MarketDailyFact,
    pub phase: PhaseOutput,
    pub direction: DirectionOutput,
    pub position: PositionOutput,
    pub quadrant: QuadrantOutput,
    pub veto: VetoOutput,
    pub action: ActionOutput,
    pub gates: Vec<GateOutput>,
    pub hints: Vec<HintOutput>,
    pub constraints: BudgetConstraints,
    pub skipped: Vec<SkippedRule>,
    pub missing_fields: Vec<String>,
    pub unknown_reason: Vec<String>,
    pub evidence: Vec<EvidenceItem>,
    pub transition: TransitionOutput,
    pub history_days: usize,
}

#[derive(Debug, Clone)]
struct Cluster {
    candidates: Vec<usize>,
    min_low: Option<f64>,
    last_candidate: usize,
}

impl Cluster {
    fn new(index: usize, low: Option<f64>) -> Self {
        Self {
            candidates: vec![index],
            min_low: low,
            last_candidate: index,
        }
    }

    fn push(&mut self, index: usize, low: Option<f64>) {
        self.candidates.push(index);
        self.last_candidate = index;
        // Any candidate with an unknown index low makes KP unknown; a missing
        // low must never be skipped in favour of a later, higher low.
        self.min_low = match (self.min_low, low) {
            (Some(a), Some(b)) => Some(a.min(b)),
            _ => None,
        };
    }
}

/// Clusters rebuilt from a prefix only, so future rows never influence height.
fn build_clusters(
    rows: &[MarketDailyFact],
    index: &BTreeMap<String, IndexBar>,
    params: &RuleParams,
) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if !is_candidate(row, params) {
            continue;
        }
        let low = index.get(&row.trade_date).and_then(|bar| bar.low);
        if let Some(last) = clusters.last_mut() {
            if i - last.last_candidate <= params.cluster_gap_days {
                last.push(i, low);
                continue;
            }
        }
        clusters.push(Cluster::new(i, low));
    }
    clusters
}

/// Cluster containing the most recent candidate at or before `day`, with its
/// KP/peak computed only from candidates known by that day.
fn cluster_at_day(
    clusters: &[Cluster],
    day: usize,
    index: &BTreeMap<String, IndexBar>,
    rows: &[MarketDailyFact],
) -> Option<Cluster> {
    let cluster = clusters
        .iter()
        .rev()
        .find(|cluster| cluster.candidates[0] <= day)?;
    let mut snapshot = Cluster::new(cluster.candidates[0], {
        let date = &rows[cluster.candidates[0]].trade_date;
        index.get(date).and_then(|bar| bar.low)
    });
    for idx in cluster.candidates.iter().copied().filter(|idx| *idx <= day) {
        if idx == cluster.candidates[0] {
            continue;
        }
        let low = index.get(&rows[idx].trade_date).and_then(|bar| bar.low);
        snapshot.push(idx, low);
    }
    Some(snapshot)
}

fn completed_cluster_at<'a>(
    clusters: &'a [Cluster],
    day: usize,
    params: &RuleParams,
) -> Option<&'a Cluster> {
    let cutoff = day.checked_sub(params.kp_confirm_lag)?;
    clusters
        .iter()
        .rev()
        .find(|cluster| cluster.last_candidate <= cutoff)
}

/// Evaluate the whole ordered series and return one decision per row.
///
/// Callers must have filtered rows and bars to what was actually available for
/// the target date (see `api_decision`). For any date the engine only uses rows
/// at or before that date. Later rows never affect earlier decisions.
pub fn evaluate_series(
    facts: &[MarketDailyFact],
    index_bars: &[IndexBar],
    params: &RuleParams,
) -> Result<Vec<RuleDecision>, String> {
    if facts.is_empty() {
        return Ok(Vec::new());
    }
    let mut ordered = facts.to_vec();
    ordered.sort_by(|a, b| a.trade_date.cmp(&b.trade_date));
    let index: BTreeMap<String, IndexBar> = index_bars
        .iter()
        .map(|bar| (bar.trade_date.clone(), bar.clone()))
        .collect();
    let mut out = Vec::with_capacity(ordered.len());
    let mut previous: Option<RuleDecision> = None;
    for (i, fact) in ordered.iter().enumerate() {
        let prefix = &ordered[..=i];
        let decision = evaluate_at(prefix, i, &index, params, previous.as_ref())?;
        previous = Some(decision.clone());
        let _ = fact;
        out.push(decision);
    }
    Ok(out)
}

/// Convenience wrapper for the latest row of a series.
pub fn evaluate_last(
    facts: &[MarketDailyFact],
    index_bars: &[IndexBar],
    params: &RuleParams,
) -> Result<Option<RuleDecision>, String> {
    Ok(evaluate_series(facts, index_bars, params)?
        .into_iter()
        .last())
}

fn evaluate_at(
    rows: &[MarketDailyFact],
    i: usize,
    index: &BTreeMap<String, IndexBar>,
    params: &RuleParams,
    previous: Option<&RuleDecision>,
) -> Result<RuleDecision, String> {
    let fact = &rows[i];
    let decision_time = format!("{}T07:00:00.000Z", fact.trade_date);
    let missing_fields = missing_fields(fact);
    let data_status = if core_missing_fields(fact).is_empty() {
        "complete"
    } else {
        "partial"
    };

    let clusters = build_clusters(rows, index, params);
    let direction = evaluate_direction(rows, i);
    let position = evaluate_position(rows, i, params);
    let quadrant = evaluate_quadrant(&direction, &position);
    let (phase, phase_skipped) = evaluate_phase(rows, i, &clusters, index, params);
    let (veto, veto_skipped) = evaluate_veto(&direction);
    let hheat_gate = evaluate_hheat_gate(fact, params);
    let hints = evaluate_hints(fact, params);
    let (rm04_gate, rm04_skipped) = evaluate_rm04(rows, i, &clusters, index, params);
    let action = evaluate_action(
        &phase,
        &direction,
        &position,
        &quadrant,
        &veto,
        &hheat_gate,
        &rm04_gate,
    );

    let mut skipped = Vec::new();
    if direction.code == "UNKNOWN" {
        skipped.push(SkippedRule {
            rule_id: "R-E-01".to_owned(),
            code: "unknown_direction".to_owned(),
            detail: direction.reason.clone(),
        });
    }
    if position.code == "UNKNOWN" {
        skipped.push(SkippedRule {
            rule_id: "R-E-02".to_owned(),
            code: "unknown_position".to_owned(),
            detail: position.reason.clone(),
        });
    }
    if direction.code == "UNKNOWN" || position.code == "UNKNOWN" {
        skipped.push(SkippedRule {
            rule_id: "R-E-03".to_owned(),
            code: "unknown_quadrant".to_owned(),
            detail: quadrant.reason.clone(),
        });
    }
    skipped.extend(veto_skipped);
    skipped.extend(phase_skipped);
    skipped.extend(rm04_skipped);
    if hheat_gate.status == "skipped" {
        skipped.push(SkippedRule {
            rule_id: "H-HEAT-01".to_owned(),
            code: "missing_broken_rate".to_owned(),
            detail: hheat_gate.reason.clone(),
        });
    }

    let evidence = build_evidence(
        rows,
        i,
        &direction,
        &position,
        &phase,
        &veto,
        &hheat_gate,
        &rm04_gate,
        &clusters,
        index,
        params,
    );
    let transition = build_transition(previous, &direction, &position, &phase, &quadrant, &veto);
    let constraints = budget_constraints(action.cap_pct);
    let facts_digest = digest_serializable(&json!({
        "facts": rows,
        "index": index,
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
    }))?;
    let decision_digest = digest_serializable(&json!({
        "trade_date": fact.trade_date,
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "data_version": fact.data_version,
        "phase": phase.code,
        "band": phase.band,
        "cap_pct": action.cap_pct,
        "direction": direction.code,
        "position": position.code,
        "quadrant": quadrant.code,
        "veto_tier": veto.tier,
        "allowed": action.allowed,
        "forbidden": action.forbidden,
        "heat_gate": hheat_gate.status,
        "rm04": rm04_gate.status,
        "unknown_reason": action.unknown_reason,
    }))?;

    let unknown_reason = action.unknown_reason.clone();
    Ok(RuleDecision {
        trade_date: fact.trade_date.clone(),
        as_of: Some(fact.available_at.clone()),
        decision_time,
        rule_version: RULE_VERSION,
        param_version: PARAM_VERSION,
        data_version: fact.data_version.clone(),
        facts_digest,
        decision_digest,
        data_status: data_status.to_owned(),
        fact: fact.clone(),
        phase,
        direction,
        position,
        quadrant,
        veto,
        action,
        gates: vec![hheat_gate, rm04_gate],
        hints,
        constraints,
        skipped,
        missing_fields,
        unknown_reason,
        evidence,
        transition,
        history_days: rows.len(),
    })
}

fn missing_fields(fact: &MarketDailyFact) -> Vec<String> {
    let checks: [(&str, bool); 16] = [
        ("up_count", fact.up_count.is_none()),
        ("down_count", fact.down_count.is_none()),
        ("limit_up_count", fact.limit_up_count.is_none()),
        ("limit_down_count", fact.limit_down_count.is_none()),
        ("broken_count", fact.broken_count.is_none()),
        ("broken_rate", fact.broken_rate.is_none()),
        ("promotion_1to2", fact.promotion_1to2.is_none()),
        ("promotion_2to3", fact.promotion_2to3.is_none()),
        ("prev_limit_premium", fact.prev_limit_premium.is_none()),
        ("prev_lianban_premium", fact.prev_lianban_premium.is_none()),
        ("max_ladder_height", fact.max_ladder_height.is_none()),
        ("big_loss_count", fact.big_loss_count.is_none()),
        ("heat_synthetic", fact.heat_synthetic.is_none()),
        ("turnover_wan_yi", fact.turnover_wan_yi.is_none()),
        ("index_pct", fact.index_pct.is_none()),
        ("source_run_ids", fact.source_run_ids.is_none()),
    ];
    checks
        .into_iter()
        .filter(|(_, missing)| *missing)
        .map(|(field, _)| field.to_owned())
        .collect()
}

fn core_missing_fields(fact: &MarketDailyFact) -> Vec<&'static str> {
    let checks: [(&str, bool); 12] = [
        ("up_count", fact.up_count.is_none()),
        ("down_count", fact.down_count.is_none()),
        ("limit_up_count", fact.limit_up_count.is_none()),
        ("limit_down_count", fact.limit_down_count.is_none()),
        ("broken_count", fact.broken_count.is_none()),
        ("broken_rate", fact.broken_rate.is_none()),
        ("prev_limit_premium", fact.prev_limit_premium.is_none()),
        ("prev_lianban_premium", fact.prev_lianban_premium.is_none()),
        ("max_ladder_height", fact.max_ladder_height.is_none()),
        ("big_loss_count", fact.big_loss_count.is_none()),
        ("turnover_wan_yi", fact.turnover_wan_yi.is_none()),
        ("index_pct", fact.index_pct.is_none()),
    ];
    checks
        .into_iter()
        .filter(|(_, missing)| *missing)
        .map(|(field, _)| field)
        .collect()
}

fn is_candidate(fact: &MarketDailyFact, params: &RuleParams) -> bool {
    fact.limit_up_count
        .is_some_and(|zt| zt <= params.ice_zt_max)
}

fn evaluate_direction(rows: &[MarketDailyFact], i: usize) -> DirectionOutput {
    let fact = &rows[i];
    let prev = i.checked_sub(1).and_then(|idx| rows.get(idx));
    let prem = fact.prev_limit_premium;
    let lprem = fact.prev_lianban_premium;
    let big_dd = fact.big_loss_count;
    let prev_big_dd = prev.and_then(|row| row.big_loss_count);
    let s_prem = prem.map(|v| v > 0.0);
    let s_lprem = lprem.map(|v| v > 0.0);
    let s_dd = prev_big_dd
        .zip(big_dd)
        .map(|(previous, current)| previous > current);
    let signals = vec![
        DirectionSignal {
            field: "prev_limit_premium",
            label: "昨日涨停溢价",
            value: prem,
            positive: s_prem,
        },
        DirectionSignal {
            field: "prev_lianban_premium",
            label: "昨日连板溢价",
            value: lprem,
            positive: s_lprem,
        },
        DirectionSignal {
            field: "big_loss_count_change",
            label: "大面家数收敛",
            value: prev_big_dd
                .zip(big_dd)
                .map(|(previous, current)| (previous - current) as f64),
            positive: s_dd,
        },
    ];
    let complete = prev.is_some() && prem.is_some() && lprem.is_some() && s_dd.is_some();
    if !complete {
        let mut reasons = Vec::new();
        if prev.is_none() {
            reasons.push("无前一交易日事实");
        }
        if prem.is_none() {
            reasons.push("prev_limit_premium 缺失");
        }
        if lprem.is_none() {
            reasons.push("prev_lianban_premium 缺失");
        }
        if prev_big_dd.is_none() || big_dd.is_none() {
            reasons.push("big_loss_count 当前或前值缺失");
        }
        return DirectionOutput {
            code: "UNKNOWN".to_owned(),
            label: "未知".to_owned(),
            status: "unknown".to_owned(),
            signals,
            positive_count: None,
            strong_signal: false,
            strong_reason: "方向未知，不计算强信号".to_owned(),
            reason: format!("UNKNOWN：{}", reasons.join("；")),
        };
    }
    let positive_count = [s_prem, s_lprem, s_dd]
        .into_iter()
        .flatten()
        .filter(|positive| *positive)
        .count() as u8;
    let profit = positive_count >= 2;
    let strong_signal = !profit
        && prem.is_some_and(|value| value < 0.0)
        && prev_big_dd
            .zip(big_dd)
            .is_some_and(|(previous, current)| current >= previous);
    let strong_reason = if strong_signal {
        "方向=亏钱，prem<0 且 big_loss_count(t) ≥ big_loss_count(t-1)：强否决（含持有）".to_owned()
    } else if !profit {
        "方向=亏钱，但未满足 prem<0 且大面家数不收敛：半否决".to_owned()
    } else {
        "方向=赚钱：方向 veto 为空".to_owned()
    };
    DirectionOutput {
        code: if profit { "PROFIT" } else { "LOSS" }.to_owned(),
        label: if profit { "赚钱" } else { "亏钱" }.to_owned(),
        status: "computed".to_owned(),
        signals,
        positive_count: Some(positive_count),
        strong_signal,
        strong_reason: strong_reason.clone(),
        reason: format!("3 项方向指标中 {positive_count} 项为正（≥2 → 赚钱，否则亏钱）"),
    }
}

fn evaluate_position(rows: &[MarketDailyFact], i: usize, params: &RuleParams) -> PositionOutput {
    let current = rows[i].max_ladder_height.map(|v| v as f64);
    let anchor = rows[..=i]
        .iter()
        .enumerate()
        .rev()
        .find(|(_, row)| is_candidate(row, params))
        .map(|(idx, _)| idx);
    let Some(anchor_idx) = anchor else {
        return PositionOutput {
            code: "UNKNOWN".to_owned(),
            label: "未知".to_owned(),
            status: "unknown".to_owned(),
            ratio: None,
            current,
            peak: None,
            anchor_date: None,
            threshold: params.position_threshold,
            reason: "UNKNOWN：无冰点候选锚点（涨停数 ≤30）".to_owned(),
        };
    };
    let anchor_date = Some(rows[anchor_idx].trade_date.clone());
    let slice = &rows[anchor_idx..=i];
    if slice.iter().any(|row| row.max_ladder_height.is_none()) {
        return PositionOutput {
            code: "UNKNOWN".to_owned(),
            label: "未知".to_owned(),
            status: "unknown".to_owned(),
            ratio: None,
            current,
            peak: None,
            anchor_date,
            threshold: params.position_threshold,
            reason: "UNKNOWN：锚点以来 max_ladder_height 有缺失".to_owned(),
        };
    }
    let peak = slice
        .iter()
        .filter_map(|row| row.max_ladder_height)
        .map(|v| v as f64)
        .fold(0.0_f64, f64::max);
    let Some(ratio) = current.filter(|_| peak > 0.0).map(|value| value / peak) else {
        return PositionOutput {
            code: "UNKNOWN".to_owned(),
            label: "未知".to_owned(),
            status: "unknown".to_owned(),
            ratio: None,
            current,
            peak: Some(peak),
            anchor_date,
            threshold: params.position_threshold,
            reason: "UNKNOWN：当前或周期峰值高度不可用".to_owned(),
        };
    };
    let high = ratio >= params.position_threshold;
    PositionOutput {
        code: if high { "HIGH" } else { "LOW" }.to_owned(),
        label: if high { "高位" } else { "低位" }.to_owned(),
        status: "computed".to_owned(),
        ratio: Some(round4(ratio)),
        current,
        peak: Some(peak),
        anchor_date,
        threshold: params.position_threshold,
        reason: format!(
            "当前最高板 / 冰点锚以来峰值 = {}；{} {}",
            round4(ratio),
            if high { "≥" } else { "<" },
            params.position_threshold
        ),
    }
}

fn evaluate_quadrant(direction: &DirectionOutput, position: &PositionOutput) -> QuadrantOutput {
    if direction.code == "UNKNOWN" || position.code == "UNKNOWN" {
        return QuadrantOutput {
            code: "UNKNOWN".to_owned(),
            label: "未知".to_owned(),
            status: "unknown".to_owned(),
            reason: "方向或位置任一 UNKNOWN → 象限 UNKNOWN，flow 只减不增".to_owned(),
        };
    }
    let (code, label) = match (position.code.as_str(), direction.code.as_str()) {
        ("LOW", "PROFIT") => ("LOW_PROFIT", "低位赚钱"),
        ("HIGH", "PROFIT") => ("HIGH_PROFIT", "高位赚钱"),
        ("HIGH", "LOSS") => ("HIGH_LOSS", "高位亏钱"),
        ("LOW", "LOSS") => ("LOW_LOSS", "低位亏钱"),
        _ => ("UNKNOWN", "未知"),
    };
    QuadrantOutput {
        code: code.to_owned(),
        label: label.to_owned(),
        status: if code == "UNKNOWN" {
            "unknown"
        } else {
            "computed"
        }
        .to_owned(),
        reason: format!("{} × {}", direction.label, position.label),
    }
}

fn phase_label(code: &str) -> &'static str {
    match code {
        "PRE" => "PRE",
        "ICE" => "冰点",
        "REPAIR" => "修复",
        "FERMENT" => "发酵",
        "EBB" => "退潮",
        _ => "未知",
    }
}

fn band_for_phase(code: &str) -> Option<(&'static str, &'static str, f64)> {
    match code {
        "ICE" => Some(("B0", "冻结", 0.0)),
        "REPAIR" => Some(("B1", "试错", 3.0)),
        "FERMENT" => Some(("B2", "确认", 5.0)),
        "EBB" => Some(("B6", "切换", 1.0)),
        _ => None,
    }
}

fn rolling_peak(rows: &[MarketDailyFact], i: usize, window: usize) -> Option<f64> {
    let start = (i + 1).saturating_sub(window);
    let slice = rows.get(start..=i)?;
    if slice.iter().any(|row| row.max_ladder_height.is_none()) {
        return None;
    }
    Some(
        slice
            .iter()
            .filter_map(|row| row.max_ladder_height)
            .map(|v| v as f64)
            .fold(0.0_f64, f64::max),
    )
}

fn hi60_for(rows: &[MarketDailyFact], i: usize, params: &RuleParams) -> Option<bool> {
    let current = rows.get(i)?.max_ladder_height? as f64;
    let peak = rolling_peak(rows, i, params.stage_window)?;
    if peak <= 0.0 {
        return None;
    }
    Some(current / peak >= params.pos_h60_threshold)
}

fn confirm_three(
    rows: &[MarketDailyFact],
    i: usize,
    index: &BTreeMap<String, IndexBar>,
    cluster: Option<&Cluster>,
    params: &RuleParams,
) -> Result<bool, String> {
    let fact = &rows[i];
    if is_candidate(fact, params) {
        return Ok(false);
    }
    let cluster = cluster.ok_or_else(|| "无冰点簇（KP 不可用）".to_owned())?;
    let kp = cluster
        .min_low
        .ok_or_else(|| "冰点簇缺少指数最低价，KP 不可用".to_owned())?;
    let bar = index
        .get(&fact.trade_date)
        .ok_or_else(|| "缺少当日指数日线".to_owned())?;
    let low = bar.low.ok_or_else(|| "指数最低价缺失".to_owned())?;
    let close = bar.close.ok_or_else(|| "指数收盘价缺失".to_owned())?;
    let previous_date = i
        .checked_sub(1)
        .and_then(|idx| rows.get(idx))
        .map(|row| row.trade_date.as_str())
        .ok_or_else(|| "无前一交易日".to_owned())?;
    let previous_close = index
        .get(previous_date)
        .and_then(|bar| bar.close)
        .ok_or_else(|| "前一日指数收盘缺失".to_owned())?;
    if i < 5 {
        return Err("前 5 日成交额样本不足".to_owned());
    }
    let recent: Vec<f64> = rows[i - 5..i]
        .iter()
        .map(|row| row.turnover_wan_yi)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "前 5 日成交额缺失".to_owned())?;
    let turnover = fact
        .turnover_wan_yi
        .ok_or_else(|| "当日成交额缺失".to_owned())?;
    let avg = recent.iter().sum::<f64>() / recent.len() as f64;
    let support_hold = low >= kp;
    let volume_ok = turnover > avg;
    let sentiment_ok = fact.prev_limit_premium.is_some_and(|v| v > 0.0) && close > previous_close;
    Ok(support_hold && volume_ok && sentiment_ok)
}

#[allow(clippy::too_many_lines)]
fn evaluate_phase(
    rows: &[MarketDailyFact],
    i: usize,
    clusters: &[Cluster],
    index: &BTreeMap<String, IndexBar>,
    params: &RuleParams,
) -> (PhaseOutput, Vec<SkippedRule>) {
    let mut phase = "PRE";
    let mut reason = "首个冰点候选前，约束 UNKNOWN（只减不增）".to_owned();
    let mut skipped: Vec<SkippedRule> = Vec::new();
    let mut push_skip = |rule_id: &str, code: &str, detail: String| {
        if !skipped
            .iter()
            .any(|item| item.rule_id == rule_id && item.code == code)
        {
            skipped.push(SkippedRule {
                rule_id: rule_id.to_owned(),
                code: code.to_owned(),
                detail,
            });
        }
    };
    let heights: Vec<Option<bool>> = (0..=i).map(|day| hi60_for(rows, day, params)).collect();
    for day in 0..=i {
        let fact = &rows[day];
        let cand = is_candidate(fact, params);
        let direction = evaluate_direction(rows, day);
        let position = evaluate_position(rows, day, params);
        let quadrant = evaluate_quadrant(&direction, &position);
        let high = heights[day] == Some(true);
        let prev_high = day > 0 && heights[day - 1] == Some(true);
        let prev_direction = if day > 0 {
            Some(evaluate_direction(rows, day - 1))
        } else {
            None
        };
        let prev_position = if day > 0 {
            Some(evaluate_position(rows, day - 1, params))
        } else {
            None
        };
        let prev_quadrant = prev_direction
            .as_ref()
            .zip(prev_position.as_ref())
            .map(|(dir, pos)| evaluate_quadrant(dir, pos));
        let cluster = cluster_at_day(clusters, day, index, rows);
        let zt = fact.limit_up_count;
        let zt_above = zt.is_some_and(|value| value > params.ice_zt_max);

        let (next, next_reason) = match phase {
            "PRE" => {
                if cand {
                    (
                        "ICE",
                        format!(
                            "PRE → 冰点：涨停数 {} ≤ {}",
                            zt.unwrap_or_default(),
                            params.ice_zt_max
                        ),
                    )
                } else {
                    ("PRE", "PRE：尚无冰点候选日，约束 UNKNOWN".to_owned())
                }
            }
            "ICE" => {
                if cand {
                    ("ICE", "冰点保持：候选日（涨停数 ≤ 30）".to_owned())
                } else {
                    let by_direction = direction.code == "PROFIT" && zt_above;
                    match confirm_three(rows, day, index, cluster.as_ref(), params) {
                        Ok(true) => ("REPAIR", "冰点 → 修复：冰点确认三条件成立".to_owned()),
                        Ok(false) if by_direction => (
                            "REPAIR",
                            format!(
                                "冰点 → 修复：方向 UP 且涨停数 {} > {}",
                                zt.unwrap_or_default(),
                                params.ice_zt_max
                            ),
                        ),
                        Ok(false) => (
                            "ICE",
                            "冰点保持：方向非 UP 或涨停数未高于阈值，确认三条件未成立".to_owned(),
                        ),
                        Err(detail) if by_direction => {
                            push_skip("R-M-05", "confirm_three_skipped", detail.clone());
                            (
                                "REPAIR",
                                format!(
                                    "冰点 → 修复：方向 UP 且涨停数高于阈值；确认三条件跳过（{detail}）"
                                ),
                            )
                        }
                        Err(detail) => {
                            push_skip("R-M-05", "confirm_three_skipped", detail.clone());
                            ("ICE", format!("冰点保持：确认三条件无法计算（{detail}）"))
                        }
                    }
                }
            }
            "REPAIR" => {
                let kp = cluster.as_ref().and_then(|value| value.min_low);
                let close = index.get(&fact.trade_date).and_then(|bar| bar.close);
                let index_ready = kp.is_some() && close.is_some();
                let broke_kp = direction.code == "LOSS"
                    && kp.zip(close).is_some_and(|(key, close)| close < key);
                if direction.code == "LOSS" && !index_ready {
                    push_skip(
                        "R-M-05",
                        "repair_ice_index_missing",
                        "修复→冰点 的“指数收盘 < KP”分支缺少指数/簇数据".to_owned(),
                    );
                }
                if cand {
                    ("ICE", "修复 → 冰点：冰点候选日".to_owned())
                } else if broke_kp {
                    (
                        "ICE",
                        format!(
                            "修复 → 冰点：方向 DOWN 且指数收盘 {} < KP {}",
                            close.map(|v| format!("{v:.2}")).unwrap_or_default(),
                            kp.map(|v| format!("{v:.2}")).unwrap_or_default()
                        ),
                    )
                } else if high
                    && prev_high
                    && direction.code == "PROFIT"
                    && prev_direction
                        .as_ref()
                        .is_some_and(|dir| dir.code == "PROFIT")
                {
                    (
                        "FERMENT",
                        "修复 → 发酵：连续 2 日 hi60 且方向 UP".to_owned(),
                    )
                } else {
                    ("REPAIR", "修复保持：未触发转冰点或发酵条件".to_owned())
                }
            }
            "FERMENT" => {
                if cand {
                    ("ICE", "发酵 → 冰点：冰点候选日".to_owned())
                } else if direction.code == "LOSS" {
                    ("EBB", "发酵 → 退潮：方向 DOWN".to_owned())
                } else {
                    ("FERMENT", "发酵保持：非候选日且方向非 DOWN".to_owned())
                }
            }
            "EBB" => {
                if cand {
                    ("ICE", "退潮 → 冰点：冰点候选日".to_owned())
                } else if direction.code == "PROFIT"
                    && prev_direction
                        .as_ref()
                        .is_some_and(|dir| dir.code == "PROFIT")
                    && quadrant.code == "LOW_PROFIT"
                    && prev_quadrant
                        .as_ref()
                        .is_some_and(|quad| quad.code == "LOW_PROFIT")
                {
                    (
                        "REPAIR",
                        "退潮 → 修复：连续 2 日方向 UP 且低位赚钱".to_owned(),
                    )
                } else {
                    ("EBB", "退潮保持：未触发修复条件".to_owned())
                }
            }
            _ => ("PRE", "未知阶段".to_owned()),
        };
        if day == i {
            reason = next_reason;
        }
        phase = next;
    }
    let band = band_for_phase(phase);
    let status = if phase == "PRE" {
        "unknown"
    } else {
        "computed"
    };
    (
        PhaseOutput {
            code: phase.to_owned(),
            label: phase_label(phase).to_owned(),
            status: status.to_owned(),
            band: band.map(|(band, _, _)| band.to_owned()),
            band_label: band.map(|(_, label, _)| label.to_owned()),
            cap_pct: band.map(|(_, _, cap)| cap),
            hi60: hi60_for(rows, i, params),
            stage_window: params.stage_window,
            reason,
        },
        skipped,
    )
}

fn evaluate_veto(direction: &DirectionOutput) -> (VetoOutput, Vec<SkippedRule>) {
    if direction.code == "UNKNOWN" {
        return (
            VetoOutput {
                tier: "none".to_owned(),
                label: "无方向 veto".to_owned(),
                actions: Vec::new(),
                strong_signal: false,
                reason: "方向 UNKNOWN：不产生 veto，但象限未知，flow 只减不增".to_owned(),
            },
            vec![SkippedRule {
                rule_id: "R-E-04".to_owned(),
                code: "unknown_direction".to_owned(),
                detail: "方向 UNKNOWN，未生成方向 veto".to_owned(),
            }],
        );
    }
    if direction.code == "LOSS" && direction.strong_signal {
        return (
            VetoOutput {
                tier: "strong".to_owned(),
                label: "强否决（含持有）".to_owned(),
                actions: ["新增", "加仓", "补仓", "接力", "持有"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                strong_signal: true,
                reason: direction.strong_reason.clone(),
            },
            Vec::new(),
        );
    }
    if direction.code == "LOSS" {
        return (
            VetoOutput {
                tier: "weak".to_owned(),
                label: "半否决（禁新增，可持有）".to_owned(),
                actions: ["新增", "加仓", "补仓", "接力"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                strong_signal: false,
                reason: direction.strong_reason.clone(),
            },
            Vec::new(),
        );
    }
    (
        VetoOutput {
            tier: "none".to_owned(),
            label: "无 veto".to_owned(),
            actions: Vec::new(),
            strong_signal: false,
            reason: "方向=赚钱：veto = ∅".to_owned(),
        },
        Vec::new(),
    )
}

fn evaluate_hheat_gate(fact: &MarketDailyFact, params: &RuleParams) -> GateOutput {
    match fact.broken_rate {
        Some(value) => {
            let failed = value > params.high_broken_rate_pct;
            GateOutput {
                rule_id: "H-HEAT-01",
                name: "高风险硬门：炸板率",
                status: if failed { "triggered" } else { "passed" }.to_owned(),
                value: Some(round2(value)),
                threshold: Some(params.high_broken_rate_pct),
                reason: if failed {
                    format!(
                        "炸板率 {} > {}，硬门触发：仅保留风险降低动作",
                        round2(value),
                        params.high_broken_rate_pct
                    )
                } else {
                    format!(
                        "炸板率 {} ≤ {}，未触发",
                        round2(value),
                        params.high_broken_rate_pct
                    )
                },
                audit: json!({"broken_rate": value, "threshold_pct": params.high_broken_rate_pct}),
            }
        }
        None => GateOutput {
            rule_id: "H-HEAT-01",
            name: "高风险硬门：炸板率",
            status: "skipped".to_owned(),
            value: None,
            threshold: Some(params.high_broken_rate_pct),
            reason: "broken_rate 缺失，硬门不可判定（不得默认通过）".to_owned(),
            audit: json!({"missing": ["broken_rate"]}),
        },
    }
}

fn evaluate_hints(fact: &MarketDailyFact, params: &RuleParams) -> Vec<HintOutput> {
    let h02 = match fact.promotion_2to3 {
        Some(value) => HintOutput {
            rule_id: "H-HEAT-02",
            name: "描述提示：2进3晋级率",
            status: if value == 0.0 { "triggered" } else { "clear" }.to_owned(),
            value: Some(round4(value)),
            threshold: Some(0.0),
            note: "仅描述层提示，不是硬门、不改变动作许可（D35）".to_owned(),
        },
        None => HintOutput {
            rule_id: "H-HEAT-02",
            name: "描述提示：2进3晋级率",
            status: "unknown".to_owned(),
            value: None,
            threshold: Some(0.0),
            note: "promotion_2to3 缺失".to_owned(),
        },
    };
    let breadth = fact
        .up_count
        .zip(fact.down_count)
        .and_then(|(up, down)| (up + down > 0).then_some(up as f64 / (up + down) as f64));
    let h03 = match breadth {
        Some(value) => HintOutput {
            rule_id: "H-HEAT-03",
            name: "描述提示：涨跌家数广度",
            status: if value < params.breadth_min {
                "triggered"
            } else {
                "clear"
            }
            .to_owned(),
            value: Some(round4(value)),
            threshold: Some(params.breadth_min),
            note: "仅描述层提示，不是硬门、不改变动作许可（D35）".to_owned(),
        },
        None => HintOutput {
            rule_id: "H-HEAT-03",
            name: "描述提示：涨跌家数广度",
            status: "unknown".to_owned(),
            value: None,
            threshold: Some(params.breadth_min),
            note: "up_count/down_count 缺失".to_owned(),
        },
    };
    vec![h02, h03]
}

struct DayHeatContext {
    kp: Option<f64>,
    close: Option<f64>,
    prev_close: Option<f64>,
    up: Option<i64>,
    down: Option<i64>,
    zt: Option<i64>,
    dt: Option<i64>,
}

fn evaluate_rm04(
    rows: &[MarketDailyFact],
    i: usize,
    clusters: &[Cluster],
    index: &BTreeMap<String, IndexBar>,
    params: &RuleParams,
) -> (GateOutput, Vec<SkippedRule>) {
    let mut locked = false;
    let mut lock_reason = String::new();
    let mut target_skipped: Option<String> = None;
    let mut target_context = DayHeatContext {
        kp: None,
        close: None,
        prev_close: None,
        up: None,
        down: None,
        zt: None,
        dt: None,
    };
    for day in 0..=i {
        let fact = &rows[day];
        let completed = completed_cluster_at(clusters, day, params);
        let kp = completed.and_then(|cluster| cluster.min_low);
        let close = index.get(&fact.trade_date).and_then(|bar| bar.close);
        let prev_close = day
            .checked_sub(1)
            .and_then(|prev_idx| rows.get(prev_idx))
            .and_then(|prev_row| index.get(&prev_row.trade_date))
            .and_then(|bar| bar.close);
        let context_ready = kp.is_some() && close.is_some() && prev_close.is_some();
        let counts_ready = fact.up_count.is_some()
            && fact.down_count.is_some()
            && fact.limit_up_count.is_some()
            && fact.limit_down_count.is_some();
        if day == i {
            target_context = DayHeatContext {
                kp,
                close,
                prev_close,
                up: fact.up_count,
                down: fact.down_count,
                zt: fact.limit_up_count,
                dt: fact.limit_down_count,
            };
        }
        if !context_ready || !counts_ready {
            if locked {
                // Lock persists while inputs are missing: conservative, no unlock.
                if day == i {
                    target_skipped = Some(if !context_ready {
                        "缺少已完成冰点簇 KP 或指数日线".to_owned()
                    } else {
                        "涨跌家数/涨停跌停家数缺失".to_owned()
                    });
                }
            } else if day == i {
                target_skipped = Some(if completed.is_none() {
                    "无已完成的冰点簇（最后候选日距今 < 4 个交易日），KP 未定".to_owned()
                } else if !context_ready {
                    "缺少上证指数日线（sh000001）或最低/收盘价".to_owned()
                } else {
                    "涨跌家数/涨停跌停家数缺失".to_owned()
                });
            }
            continue;
        }
        let (Some(kp), Some(close), Some(prev_close), Some(up), Some(down), Some(zt), Some(dt)) = (
            kp,
            close,
            prev_close,
            fact.up_count,
            fact.down_count,
            fact.limit_up_count,
            fact.limit_down_count,
        ) else {
            continue;
        };
        let down_ratio = if up + down > 0 {
            down as f64 / (up + down) as f64
        } else {
            0.0
        };
        let breaking = close < kp && prev_close < kp;
        let flood = down_ratio >= (1.0 - params.breadth_min) || dt > zt;
        if !locked && breaking && flood {
            locked = true;
            lock_reason = format!(
                "{} 触发：指数连续 {} 日收盘 < KP {} 且亏钱效应泛滥",
                fact.trade_date,
                params.break_confirm_days,
                round4(kp)
            );
        } else if locked && close >= kp && !flood {
            locked = false;
            lock_reason.clear();
        }
    }
    if let Some(detail) = target_skipped {
        return (
            GateOutput {
                rule_id: "R-M-04",
                name: "系统性风险门：指数走弱锁",
                status: "skipped".to_owned(),
                value: None,
                threshold: None,
                reason: format!("{detail}；硬门不可判定（不得默认通过）"),
                audit: json!({"skipped": detail}),
            },
            vec![SkippedRule {
                rule_id: "R-M-04".to_owned(),
                code: "missing_index_context".to_owned(),
                detail,
            }],
        );
    }
    let ctx = target_context;
    let (Some(kp), Some(close), Some(prev_close), Some(up), Some(down), Some(zt), Some(dt)) = (
        ctx.kp,
        ctx.close,
        ctx.prev_close,
        ctx.up,
        ctx.down,
        ctx.zt,
        ctx.dt,
    ) else {
        return (
            GateOutput {
                rule_id: "R-M-04",
                name: "系统性风险门：指数走弱锁",
                status: "skipped".to_owned(),
                value: None,
                threshold: None,
                reason: "输入缺失，硬门不可判定".to_owned(),
                audit: json!({"skipped": true}),
            },
            vec![SkippedRule {
                rule_id: "R-M-04".to_owned(),
                code: "missing_index_context".to_owned(),
                detail: "输入缺失".to_owned(),
            }],
        );
    };
    let down_ratio = if up + down > 0 {
        down as f64 / (up + down) as f64
    } else {
        0.0
    };
    let audit = json!({
        "kp": round4(kp),
        "close": round4(close),
        "prev_close": round4(prev_close),
        "down_ratio": round4(down_ratio),
        "limit_up": zt,
        "limit_down": dt,
        "locked": locked,
    });
    if locked {
        (
            GateOutput {
                rule_id: "R-M-04",
                name: "系统性风险门：指数走弱锁",
                status: "triggered".to_owned(),
                value: Some(round4(close)),
                threshold: Some(round4(kp)),
                reason: format!(
                    "{lock_reason}；锁定中：仅保留风险降低动作（强制空仓，解除需人工确认）"
                ),
                audit,
            },
            Vec::new(),
        )
    } else {
        (
            GateOutput {
                rule_id: "R-M-04",
                name: "系统性风险门：指数走弱锁",
                status: "passed".to_owned(),
                value: Some(round4(close)),
                threshold: Some(round4(kp)),
                reason: format!(
                    "未触发：收盘 {} / KP {}，亏钱效应未泛滥",
                    round4(close),
                    round4(kp)
                ),
                audit,
            },
            Vec::new(),
        )
    }
}

fn stage_allow_for(phase_code: &str) -> Vec<String> {
    let actions: &[&str] = match phase_code {
        "ICE" => &["卖出"],
        "REPAIR" => &["新增", "持有", "卖出"],
        "FERMENT" => &["新增", "加仓", "补仓", "接力", "持有", "卖出"],
        "EBB" => &["新增", "持有", "卖出"],
        _ => &[],
    };
    actions.iter().map(|action| (*action).to_owned()).collect()
}

fn is_risk_increasing(action: &str) -> bool {
    matches!(action, "新增" | "加仓" | "补仓" | "接力")
}

fn evaluate_action(
    phase: &PhaseOutput,
    direction: &DirectionOutput,
    position: &PositionOutput,
    quadrant: &QuadrantOutput,
    veto: &VetoOutput,
    hheat: &GateOutput,
    rm04: &GateOutput,
) -> ActionOutput {
    let mut unknown_reason: Vec<String> = Vec::new();
    let stage_allow = stage_allow_for(&phase.code);
    let mut allowed = stage_allow.clone();

    if phase.code == "PRE" {
        allowed.clear();
        unknown_reason.push("PRE 阶段无已确认约束（UNKNOWN），只减不增".to_owned());
    } else if (direction.code == "UNKNOWN" || position.code == "UNKNOWN")
        && quadrant.code == "UNKNOWN"
    {
        allowed.retain(|action| !is_risk_increasing(action));
        unknown_reason.push("象限 UNKNOWN：flow 只减不增".to_owned());
    }

    if !veto.actions.is_empty() {
        allowed.retain(|action| !veto.actions.iter().any(|item| item == action));
    }

    if hheat.status == "triggered" || rm04.status == "triggered" {
        let mut triggers = Vec::new();
        if hheat.status == "triggered" {
            triggers.push("H-HEAT-01 硬门触发");
        }
        if rm04.status == "triggered" {
            triggers.push("R-M-04 指数走弱锁触发");
        }
        allowed.retain(|action| action == "卖出");
        unknown_reason.push(format!("{}：仅保留风险降低动作", triggers.join(" + ")));
    }

    if hheat.status == "skipped" || rm04.status == "skipped" {
        allowed.retain(|action| matches!(action.as_str(), "持有" | "卖出"));
        unknown_reason.push("硬门存在 skipped：不新增风险，仅保留持有/卖出".to_owned());
    }

    let mut cap = phase.cap_pct;
    if rm04.status == "triggered" {
        cap = Some(0.0);
    }
    let forbidden = ACTIONS
        .into_iter()
        .filter(|action| !allowed.iter().any(|item| item == action))
        .map(str::to_owned)
        .collect();

    let flow = if phase.code == "PRE" {
        "unknown"
    } else if cap == Some(0.0) {
        "frozen"
    } else if allowed.iter().any(|action| is_risk_increasing(action)) {
        "increase"
    } else if allowed.iter().any(|action| action == "持有") {
        "hold"
    } else if allowed.iter().any(|action| action == "卖出") {
        "decrease"
    } else {
        "none"
    };
    let flow_label = match flow {
        "increase" => "可增",
        "hold" => "可持有",
        "decrease" => "只减",
        "frozen" => "冻结（只减）",
        "unknown" => "未知（只减不增）",
        _ => "无许可",
    };
    let status = if unknown_reason.is_empty() {
        "computed"
    } else {
        "partial"
    };
    let reason = if allowed.is_empty() {
        if phase.code == "PRE" {
            "PRE 阶段约束 UNKNOWN：暂不给出许可".to_owned()
        } else {
            format!(
                "{} 阶段 allow ∧ (¬veto) ∧ (¬硬门) 后无允许动作",
                phase.label
            )
        }
    } else {
        format!(
            "{} 阶段 allow={} ∧ (¬veto) ∧ (¬硬门) → 允许 {}",
            phase.label,
            stage_allow.join("、"),
            allowed.join("、")
        )
    };
    ActionOutput {
        allowed,
        forbidden,
        stage_allow,
        flow: flow.to_owned(),
        flow_label: flow_label.to_owned(),
        cap_pct: cap,
        status: status.to_owned(),
        reason,
        unknown_reason,
    }
}

fn budget_constraints(total_cap_pct: Option<f64>) -> BudgetConstraints {
    BudgetConstraints {
        total_cap_pct,
        single_stock_cap_pct: 30.0,
        single_stock_board_cap_pct: 20.0,
        holdings_min: 3,
        holdings_max: 5,
        same_theme_no_stack: true,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_evidence(
    rows: &[MarketDailyFact],
    i: usize,
    direction: &DirectionOutput,
    position: &PositionOutput,
    phase: &PhaseOutput,
    veto: &VetoOutput,
    hheat: &GateOutput,
    rm04: &GateOutput,
    clusters: &[Cluster],
    index: &BTreeMap<String, IndexBar>,
    params: &RuleParams,
) -> Vec<EvidenceItem> {
    let fact = &rows[i];
    let mut items = vec![
        EvidenceItem {
            rule_id: "R-E-01",
            title: "方向判定".to_owned(),
            fields: vec![
                "prev_limit_premium".to_owned(),
                "prev_lianban_premium".to_owned(),
                "big_loss_count".to_owned(),
            ],
            summary: direction.reason.clone(),
        },
        EvidenceItem {
            rule_id: "R-E-02",
            title: "位置判定".to_owned(),
            fields: vec!["max_ladder_height".to_owned(), "limit_up_count".to_owned()],
            summary: position.reason.clone(),
        },
        EvidenceItem {
            rule_id: "R-M-05",
            title: "M4 四相位状态机".to_owned(),
            fields: vec![
                "limit_up_count".to_owned(),
                "max_ladder_height".to_owned(),
                "prev_limit_premium".to_owned(),
            ],
            summary: format!("{} · {}", phase.label, phase.reason),
        },
        EvidenceItem {
            rule_id: "R-E-04",
            title: "约束合成".to_owned(),
            fields: vec![
                "broken_rate".to_owned(),
                "prev_limit_premium".to_owned(),
                "big_loss_count".to_owned(),
            ],
            summary: format!("{} · veto={}", phase.reason, veto.label),
        },
        EvidenceItem {
            rule_id: "H-HEAT-01",
            title: "高风险硬门".to_owned(),
            fields: vec!["broken_rate".to_owned()],
            summary: hheat.reason.clone(),
        },
        EvidenceItem {
            rule_id: "R-M-04",
            title: "指数走弱锁".to_owned(),
            fields: vec![
                "up_count".to_owned(),
                "down_count".to_owned(),
                "limit_up_count".to_owned(),
                "limit_down_count".to_owned(),
            ],
            summary: rm04.reason.clone(),
        },
    ];
    if let Some(prev) = i.checked_sub(1).and_then(|idx| rows.get(idx)) {
        items.push(EvidenceItem {
            rule_id: "R-E-01",
            title: "前一日对照".to_owned(),
            fields: vec!["big_loss_count".to_owned(), "trade_date".to_owned()],
            summary: format!(
                "上一交易日 {} big_loss_count={}；当日 big_loss_count={}",
                prev.trade_date,
                prev.big_loss_count
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "缺失".to_owned()),
                fact.big_loss_count
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "缺失".to_owned())
            ),
        });
    }
    if let Some(cluster) = cluster_at_day(clusters, i, index, rows) {
        items.push(EvidenceItem {
            rule_id: "R-M-03",
            title: "当前冰点簇".to_owned(),
            fields: vec!["limit_up_count".to_owned(), "index_low".to_owned()],
            summary: format!(
                "候选 {} 日；KP={}",
                cluster.candidates.len(),
                cluster
                    .min_low
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| "缺失".to_owned())
            ),
        });
    }
    if let Some(cluster) = completed_cluster_at(clusters, i, params) {
        items.push(EvidenceItem {
            rule_id: "R-M-04",
            title: "已完成冰点簇 KP（严格完成）".to_owned(),
            fields: vec!["index_low".to_owned()],
            summary: format!(
                "KP={}",
                cluster
                    .min_low
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| "缺失".to_owned())
            ),
        });
    }
    if let Some(bar) = index.get(&fact.trade_date) {
        items.push(EvidenceItem {
            rule_id: "R-M-04",
            title: "上证指数日线".to_owned(),
            fields: vec!["index_low".to_owned(), "index_close".to_owned()],
            summary: format!(
                "{} 指数 low={} close={}",
                bar.trade_date,
                bar.low
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| "缺失".to_owned()),
                bar.close
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| "缺失".to_owned())
            ),
        });
    }
    items
}

fn build_transition(
    previous: Option<&RuleDecision>,
    direction: &DirectionOutput,
    position: &PositionOutput,
    phase: &PhaseOutput,
    quadrant: &QuadrantOutput,
    veto: &VetoOutput,
) -> TransitionOutput {
    let (previous_phase, previous_quadrant, previous_veto_tier) = previous
        .map(|prev| {
            (
                Some(prev.phase.code.clone()),
                Some(prev.quadrant.code.clone()),
                Some(prev.veto.tier.clone()),
            )
        })
        .unwrap_or((None, None, None));
    let mut axis_flip_evidence = Vec::new();
    if let Some(prev) = previous {
        if prev.phase.code != phase.code {
            axis_flip_evidence.push(format!("phase:{}→{}", prev.phase.code, phase.code));
        }
        if prev.direction.code != direction.code {
            axis_flip_evidence.push(format!(
                "direction:{}→{}",
                prev.direction.code, direction.code
            ));
        }
        if prev.position.code != position.code {
            axis_flip_evidence.push(format!("position:{}→{}", prev.position.code, position.code));
        }
        if prev.quadrant.code != quadrant.code {
            axis_flip_evidence.push(format!("quadrant:{}→{}", prev.quadrant.code, quadrant.code));
        }
        if prev.veto.tier != veto.tier {
            axis_flip_evidence.push(format!("veto:{}→{}", prev.veto.tier, veto.tier));
        }
    }
    TransitionOutput {
        changed: !axis_flip_evidence.is_empty(),
        previous_phase,
        previous_quadrant,
        previous_veto_tier,
        axis_flip_evidence,
    }
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn digest_serializable<T: Serialize>(value: &T) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn fact(date: &str) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(80),
            limit_down_count: Some(10),
            broken_count: Some(20),
            broken_rate: Some(20.0),
            promotion_1to2: Some(0.4),
            promotion_2to3: Some(0.35),
            prev_limit_premium: Some(1.9),
            prev_lianban_premium: Some(2.4),
            max_ladder_height: Some(5),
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

    fn with_loss(mut row: MarketDailyFact) -> MarketDailyFact {
        row.prev_limit_premium = Some(-1.2);
        row.prev_lianban_premium = Some(-0.8);
        row
    }

    fn bar(date: &str, low: f64, close: f64) -> IndexBar {
        IndexBar {
            trade_date: date.to_owned(),
            low: Some(low),
            close: Some(close),
        }
    }

    #[test]
    fn missing_candidate_low_keeps_cluster_kp_unknown() {
        let mut cluster = Cluster::new(0, Some(3000.0));
        cluster.push(1, None);
        assert_eq!(cluster.min_low, None);
        cluster.push(2, Some(2000.0));
        assert_eq!(cluster.min_low, None);

        let mut healthy = Cluster::new(0, Some(3000.0));
        healthy.push(1, Some(2950.0));
        assert_eq!(healthy.min_low, Some(2950.0));
    }

    #[test]
    fn direction_and_unknown_quadrant_do_not_fake_facts() {
        let rows = vec![fact("2026-04-01"), fact("2026-04-02")];
        let out = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        assert_eq!(out[0].direction.code, "UNKNOWN");
        assert_eq!(out[0].position.code, "UNKNOWN");
        assert_eq!(out[0].quadrant.code, "UNKNOWN");
        assert_eq!(out[1].direction.code, "PROFIT");
        assert_eq!(out[1].position.code, "UNKNOWN");
        assert_eq!(out[1].quadrant.code, "UNKNOWN");
        assert_eq!(out[1].veto.tier, "none");
        assert!(out[1]
            .action
            .unknown_reason
            .iter()
            .any(|reason| reason.contains("只减不增")));
    }

    #[test]
    fn position_uses_ice_anchor_and_peak_height() {
        let mut first = fact("2026-04-01");
        first.limit_up_count = Some(25);
        first.max_ladder_height = Some(6);
        let mut second = fact("2026-04-02");
        second.limit_up_count = Some(80);
        second.max_ladder_height = Some(3);
        second.prev_limit_premium = Some(1.2);
        second.prev_lianban_premium = Some(1.0);
        second.big_loss_count = Some(30);
        let rows = vec![first, second];
        let out = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        assert_eq!(out[0].position.code, "HIGH");
        assert_eq!(out[1].position.code, "LOW");
        assert_eq!(out[1].position.ratio, Some(0.5));
        assert_eq!(out[1].direction.code, "PROFIT");
        assert_eq!(out[1].quadrant.code, "LOW_PROFIT");
        assert_eq!(out[1].phase.code, "REPAIR");
    }

    #[test]
    fn d38_splits_losing_direction_into_strong_and_weak_veto() {
        let first = fact("2026-04-01");
        let mut strong_row = with_loss(fact("2026-04-02"));
        strong_row.big_loss_count = Some(40); // equal to previous => not converging
        let out =
            evaluate_series(&[first.clone(), strong_row], &[], &RuleParams::default()).unwrap();
        assert_eq!(out[1].direction.code, "LOSS");
        assert_eq!(out[1].veto.tier, "strong");
        assert!(out[1].veto.actions.iter().any(|action| action == "持有"));

        let mut weak_row = with_loss(fact("2026-04-02"));
        weak_row.big_loss_count = Some(30); // below previous 40 => converging
        let out = evaluate_series(&[first, weak_row], &[], &RuleParams::default()).unwrap();
        assert_eq!(out[1].direction.code, "LOSS");
        assert_eq!(out[1].veto.tier, "weak");
        assert!(!out[1].veto.actions.iter().any(|action| action == "持有"));
        assert!(out[1].veto.actions.iter().any(|action| action == "新增"));
    }

    #[test]
    fn unknown_direction_does_not_generate_veto_and_only_reduces_flow() {
        let mut first = fact("2026-04-01");
        first.limit_up_count = Some(25);
        first.max_ladder_height = Some(4);
        let mut second = fact("2026-04-02");
        second.prev_limit_premium = None;
        second.prev_lianban_premium = None;
        second.max_ladder_height = Some(4);
        let out = evaluate_series(&[first, second], &[], &RuleParams::default()).unwrap();
        assert_eq!(out[1].direction.code, "UNKNOWN");
        assert_eq!(out[1].veto.tier, "none");
        assert_eq!(out[1].quadrant.code, "UNKNOWN");
        for action in &out[1].action.allowed {
            assert!(matches!(action.as_str(), "持有" | "卖出"), "{action}");
        }
        assert!(out[1]
            .action
            .unknown_reason
            .iter()
            .any(|reason| reason.contains("只减不增")));
    }

    #[test]
    fn hheat_gate_leaves_only_sell() {
        let mut first = fact("2026-04-01");
        first.limit_up_count = Some(25);
        first.max_ladder_height = Some(3);
        let mut second = fact("2026-04-02");
        second.broken_rate = Some(45.01);
        second.max_ladder_height = Some(3);
        let out = evaluate_series(&[first, second], &[], &RuleParams::default()).unwrap();
        let gate = out[1]
            .gates
            .iter()
            .find(|gate| gate.rule_id == "H-HEAT-01")
            .unwrap();
        assert_eq!(gate.status, "triggered");
        assert_eq!(out[1].action.allowed, vec!["卖出".to_owned()]);
        assert!(out[1].action.forbidden.contains(&"新增".to_owned()));
        let hint = out[1]
            .hints
            .iter()
            .find(|hint| hint.rule_id == "H-HEAT-02")
            .unwrap();
        assert_eq!(hint.status, "clear");
    }

    #[test]
    fn m4_starts_pre_then_ice_then_repairs_on_direction_up_and_zt_above_ice_max() {
        let mut d1 = fact("2026-04-01");
        d1.limit_up_count = Some(25);
        d1.max_ladder_height = Some(2);
        let mut d2 = fact("2026-04-02");
        d2.limit_up_count = Some(25);
        d2.max_ladder_height = Some(2);
        let mut d3 = fact("2026-04-03");
        d3.limit_up_count = Some(60);
        d3.max_ladder_height = Some(3);
        let rows = vec![d1, d2, d3];
        let out = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        assert_eq!(out[0].phase.code, "ICE");
        assert_eq!(out[1].phase.code, "ICE");
        assert_eq!(out[2].direction.code, "PROFIT");
        assert_eq!(out[2].phase.code, "REPAIR");
        assert_eq!(out[2].phase.band.as_deref(), Some("B1"));
        assert_eq!(out[2].phase.cap_pct, Some(3.0));
    }

    #[test]
    fn index_weakness_lock_triggers_and_forces_only_sell() {
        // Cluster candidate days 1,2; cluster completed by lag 4 at day 6.
        let mut days: Vec<MarketDailyFact> = Vec::new();
        for (idx, date) in [
            "2026-01-05",
            "2026-01-06",
            "2026-01-07",
            "2026-01-08",
            "2026-01-09",
            "2026-01-12",
            "2026-01-13",
        ]
        .iter()
        .enumerate()
        {
            let mut row = fact(date);
            row.limit_up_count = Some(if idx <= 1 { 25 } else { 80 });
            row.max_ladder_height = Some(2);
            if idx == 6 {
                row.up_count = Some(500);
                row.down_count = Some(4000);
                row.limit_up_count = Some(80);
                row.limit_down_count = Some(120);
            }
            days.push(row);
        }
        let mut bars = Vec::new();
        for (idx, date) in [
            "2026-01-05",
            "2026-01-06",
            "2026-01-07",
            "2026-01-08",
            "2026-01-09",
            "2026-01-12",
            "2026-01-13",
        ]
        .iter()
        .enumerate()
        {
            // KP is the min low over 2026-01-05..06 = 3000.
            let close = if idx >= 5 { 2950.0 } else { 3050.0 };
            let low = if idx == 0 { 3000.0 } else { 3010.0 };
            bars.push(bar(date, low, close));
        }
        let out = evaluate_series(&days, &bars, &RuleParams::default()).unwrap();
        let gate = out[6]
            .gates
            .iter()
            .find(|gate| gate.rule_id == "R-M-04")
            .unwrap();
        assert_eq!(gate.status, "triggered", "{gate:?}");
        assert_eq!(out[6].action.allowed, vec!["卖出".to_owned()]);
        assert_eq!(out[6].action.cap_pct, Some(0.0));
    }

    #[test]
    fn missing_index_marks_rm04_skipped_and_blocks_new_risk() {
        let mut first = fact("2026-04-01");
        first.limit_up_count = Some(25);
        let rows = vec![first, fact("2026-04-02")];
        let out = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        let gate = out[1]
            .gates
            .iter()
            .find(|gate| gate.rule_id == "R-M-04")
            .unwrap();
        assert_eq!(gate.status, "skipped");
        assert!(out[1]
            .action
            .allowed
            .iter()
            .all(|action| matches!(action.as_str(), "持有" | "卖出")));
    }

    #[test]
    fn digest_is_stable_for_same_input_and_changes_with_facts() {
        let mut rows = vec![fact("2026-04-01"), fact("2026-04-02")];
        let a = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        let b = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        assert_eq!(a[1].facts_digest, b[1].facts_digest);
        assert_eq!(a[1].decision_digest, b[1].decision_digest);
        rows[0].limit_up_count = Some(10);
        let c = evaluate_series(&rows, &[], &RuleParams::default()).unwrap();
        assert_ne!(a[1].facts_digest, c[1].facts_digest);
    }
}
