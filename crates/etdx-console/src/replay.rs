//! Deterministic D40 paper replay / evaluation.
//!
//! This is an analysis-only tool: it reuses the exact deterministic rules on
//! historically available T1 facts and index bars (no future facts), then
//! computes the D40 return metrics over Shanghai Composite T+1 returns. It
//! never reads a model, never mutates rules/facts, and never places orders.

use std::collections::BTreeMap;

use etdx_store::MarketDailyFact;
use serde::Serialize;
use serde_json::{json, Value};

use crate::clock::parse_iso_utc;
use crate::decision::{
    evaluate_series, IndexBar, RuleDecision, RuleParams, ACTIONS, INDEX_CODE, PARAM_VERSION,
    RULE_VERSION,
};

pub const REPLAY_HEADER: &str = "纸面回放 / 自洽性检验，不构成策略收益证明";
pub const REPLAY_DISCLAIMER: &str = "D40：不以跑赢指数作为规则接受标准，不承诺均值 alpha；P1/P2 代理净值差异不构成规则优劣证据；不计成本、滑点、选股。";

const ANNUALIZATION: f64 = 242.0;
const RISK_FREE_RATE: f64 = 0.0;

#[derive(Debug)]
pub enum ReplayError {
    NoData(String),
    NoReturns {
        decisions: usize,
        unavailable: usize,
        missing_index: usize,
        no_next: usize,
    },
    Engine(String),
}

#[derive(Debug, Clone)]
pub struct ReplayComputation {
    pub from_date: String,
    pub to_date: String,
    pub result: Value,
}

#[derive(Debug, Clone)]
struct DecisionPoint {
    trade_date: String,
    decision: RuleDecision,
    next_return: Option<f64>,
}

#[derive(Debug, Clone)]
struct DailyMetric {
    trade_date: String,
    daily_return: f64,
    exposure: f64,
}

#[derive(Debug, Clone, Serialize)]
struct PeriodMetrics {
    days: usize,
    cumulative_return_pct: f64,
    max_drawdown_pct: f64,
    sharpe: Option<f64>,
    avg_exposure_pct: f64,
    flat_days: usize,
}

#[derive(Debug, Clone, Serialize)]
struct MetricReport {
    #[serde(flatten)]
    overall: PeriodMetrics,
    years: BTreeMap<String, PeriodMetrics>,
}

fn cutoff_epoch(date: &str) -> Option<i64> {
    parse_iso_utc(&format!("{date}T07:00:00Z"))
}

fn available_at_epoch(fact: &MarketDailyFact) -> Option<i64> {
    parse_iso_utc(&fact.available_at)
}

fn round2(value: f64) -> f64 {
    let scaled = value * 100.0;
    if !scaled.is_finite() {
        return 0.0;
    }
    let rounded = scaled.round() / 100.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

fn period_metrics(points: &[&DailyMetric]) -> PeriodMetrics {
    let count = points.len();
    if count == 0 {
        return PeriodMetrics {
            days: 0,
            cumulative_return_pct: 0.0,
            max_drawdown_pct: 0.0,
            sharpe: None,
            avg_exposure_pct: 0.0,
            flat_days: 0,
        };
    }
    let mut equity = 1.0_f64;
    let mut peak = 1.0_f64;
    let mut min_drawdown = 0.0_f64;
    let mut exposure_sum = 0.0_f64;
    let mut flat_days = 0usize;
    let mut returns = Vec::with_capacity(count);
    for point in points {
        let daily = point.exposure * point.daily_return;
        returns.push(daily);
        equity *= 1.0 + daily;
        if equity > peak {
            peak = equity;
        }
        if peak > 0.0 {
            let drawdown = equity / peak - 1.0;
            if drawdown < min_drawdown {
                min_drawdown = drawdown;
            }
        }
        exposure_sum += point.exposure;
        if point.exposure.abs() < 1e-12 {
            flat_days += 1;
        }
    }
    let count_f = count as f64;
    let mean = returns.iter().sum::<f64>() / count_f - RISK_FREE_RATE / ANNUALIZATION;
    let sharpe = if count >= 2 {
        let variance = returns
            .iter()
            .map(|value| (value - mean).powi(2))
            .sum::<f64>()
            / (count_f - 1.0);
        let stddev = variance.sqrt();
        if stddev > 1e-12 && stddev.is_finite() {
            Some(round2(mean / stddev * ANNUALIZATION.sqrt()))
        } else {
            None
        }
    } else {
        None
    };
    PeriodMetrics {
        days: count,
        cumulative_return_pct: round2((equity - 1.0) * 100.0),
        max_drawdown_pct: round2(min_drawdown * 100.0),
        sharpe,
        avg_exposure_pct: round2(exposure_sum / count_f * 100.0),
        flat_days,
    }
}

fn metric_report(points: &[DailyMetric]) -> MetricReport {
    let refs: Vec<&DailyMetric> = points.iter().collect();
    let mut by_year: BTreeMap<String, Vec<&DailyMetric>> = BTreeMap::new();
    for point in points {
        let year = point.trade_date.get(0..4).unwrap_or_default().to_owned();
        by_year.entry(year).or_default().push(point);
    }
    let years = by_year
        .into_iter()
        .map(|(year, items)| (year, period_metrics(&items)))
        .collect();
    MetricReport {
        overall: period_metrics(&refs),
        years,
    }
}

fn bump_count(map: &mut BTreeMap<String, usize>, key: &str) {
    *map.entry(key.to_owned()).or_insert(0) += 1;
}

fn bump_nested(map: &mut BTreeMap<String, BTreeMap<String, usize>>, key: &str, sub: &str) {
    *map.entry(key.to_owned())
        .or_default()
        .entry(sub.to_owned())
        .or_insert(0) += 1;
}

fn summarize_decisions(evaluated: &[DecisionPoint]) -> Value {
    let mut phase_counts = BTreeMap::new();
    let mut quadrant_counts = BTreeMap::new();
    let mut veto_tier_counts = BTreeMap::new();
    let mut flow_counts = BTreeMap::new();
    let mut gate_counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    gate_counts.entry("H-HEAT-01".to_owned()).or_default();
    gate_counts.entry("R-M-04".to_owned()).or_default();
    let mut hint_counts: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut allowed_action_days: BTreeMap<String, usize> = ACTIONS
        .into_iter()
        .map(|action| (action.to_owned(), 0usize))
        .collect();
    let mut unknown_action_days = 0usize;
    let mut skipped_rule_counts = BTreeMap::new();
    let mut data_status_counts = BTreeMap::new();
    let mut phase_quadrant_matrix: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut transition_changed_days = 0usize;
    let mut veto_active_days = 0usize;

    for point in evaluated {
        let decision = &point.decision;
        bump_count(&mut phase_counts, &decision.phase.code);
        bump_count(&mut quadrant_counts, &decision.quadrant.code);
        bump_count(&mut veto_tier_counts, &decision.veto.tier);
        bump_count(&mut flow_counts, &decision.action.flow);
        bump_count(&mut data_status_counts, &decision.data_status);
        bump_nested(
            &mut phase_quadrant_matrix,
            &decision.phase.code,
            &decision.quadrant.code,
        );
        for gate in &decision.gates {
            let status_counts = gate_counts.entry(gate.rule_id.to_owned()).or_default();
            *status_counts.entry(gate.status.clone()).or_insert(0) += 1;
        }
        for hint in &decision.hints {
            let status_counts = hint_counts.entry(hint.rule_id.to_owned()).or_default();
            *status_counts.entry(hint.status.clone()).or_insert(0) += 1;
        }
        for action in ACTIONS {
            if decision.action.allowed.iter().any(|item| item == action) {
                if let Some(count) = allowed_action_days.get_mut(action) {
                    *count += 1;
                }
            }
        }
        if !decision.action.unknown_reason.is_empty() {
            unknown_action_days += 1;
        }
        for skipped in &decision.skipped {
            bump_count(&mut skipped_rule_counts, &skipped.rule_id);
        }
        if decision.transition.changed {
            transition_changed_days += 1;
        }
        if decision.veto.tier != "none" {
            veto_active_days += 1;
        }
    }

    json!({
        "phase_counts": phase_counts,
        "quadrant_counts": quadrant_counts,
        "veto_tier_counts": veto_tier_counts,
        "flow_counts": flow_counts,
        "gate_counts": gate_counts,
        "hint_counts": hint_counts,
        "allowed_action_days": allowed_action_days,
        "unknown_action_days": unknown_action_days,
        "skipped_rule_counts": skipped_rule_counts,
        "data_status_counts": data_status_counts,
        "phase_quadrant_matrix": phase_quadrant_matrix,
        "transition_changed_days": transition_changed_days,
        "veto_active_days": veto_active_days,
    })
}

/// Computes the D40 evaluation from available facts. No future fact can enter a
/// decision because each target day evaluates only facts/index bars dated on or
/// before it whose `available_at <= 07:00Z` cutoff; the T+1 index return is only
/// used after the decision is fixed.
pub fn compute_replay(
    facts: &[MarketDailyFact],
    index_bars: &[IndexBar],
    from: Option<&str>,
    to: Option<&str>,
) -> Result<ReplayComputation, ReplayError> {
    if facts.is_empty() {
        return Err(ReplayError::NoData(
            "尚无市场日事实（market_daily_fact），无法纸面回放".to_owned(),
        ));
    }
    let mut ordered = facts.to_vec();
    ordered.sort_by(|a, b| a.trade_date.cmp(&b.trade_date));
    let mut bars = index_bars.to_vec();
    bars.sort_by(|a, b| a.trade_date.cmp(&b.trade_date));
    bars.dedup_by(|a, b| a.trade_date == b.trade_date);

    let target_rows: Vec<&MarketDailyFact> = ordered
        .iter()
        .filter(|row| from.is_none_or(|value| row.trade_date.as_str() >= value))
        .filter(|row| to.is_none_or(|value| row.trade_date.as_str() <= value))
        .collect();
    if target_rows.is_empty() {
        return Err(ReplayError::NoData(
            "回放区间内没有市场日事实，请调整开始/结束日期".to_owned(),
        ));
    }

    let params = RuleParams::default();
    let mut evaluated: Vec<DecisionPoint> = Vec::new();
    let mut unavailable = 0usize;
    let mut missing_index = 0usize;
    let mut no_next = 0usize;

    for target in &target_rows {
        let target = *target;
        let Some(cutoff) = cutoff_epoch(&target.trade_date) else {
            return Err(ReplayError::Engine("无法构造决策时点".to_owned()));
        };
        if available_at_epoch(target).is_none_or(|at| at > cutoff) {
            unavailable += 1;
            continue;
        }
        let prefix: Vec<MarketDailyFact> = ordered
            .iter()
            .filter(|row| row.trade_date.as_str() <= target.trade_date.as_str())
            .filter(|row| available_at_epoch(row).is_some_and(|at| at <= cutoff))
            .cloned()
            .collect();
        let bars_prefix: Vec<IndexBar> = bars
            .iter()
            .filter(|bar| bar.trade_date.as_str() <= target.trade_date.as_str())
            .cloned()
            .collect();
        let decisions =
            evaluate_series(&prefix, &bars_prefix, &params).map_err(ReplayError::Engine)?;
        let Some(decision) = decisions.into_iter().last() else {
            return Err(ReplayError::Engine("规则引擎未返回决策".to_owned()));
        };
        if decision.trade_date != target.trade_date {
            return Err(ReplayError::Engine(format!(
                "规则引擎返回的交易日 {} 与回放目标 {} 不一致",
                decision.trade_date, target.trade_date
            )));
        }

        let current_close = bars
            .iter()
            .find(|bar| bar.trade_date == target.trade_date)
            .and_then(|bar| bar.close)
            .filter(|value| value.is_finite() && *value > 0.0);
        let next_bar = bars
            .iter()
            .find(|bar| bar.trade_date.as_str() > target.trade_date.as_str());
        let next_return = match current_close {
            None => {
                missing_index += 1;
                None
            }
            Some(close) => match next_bar {
                None => {
                    no_next += 1;
                    None
                }
                Some(next) => match next.close.filter(|value| value.is_finite() && *value > 0.0) {
                    Some(next_close) => Some(next_close / close - 1.0),
                    None => {
                        missing_index += 1;
                        None
                    }
                },
            },
        };
        evaluated.push(DecisionPoint {
            trade_date: target.trade_date.clone(),
            decision,
            next_return,
        });
    }

    if evaluated.is_empty() {
        return Err(ReplayError::NoData(format!(
            "回放区间内没有到可用时间的市场日事实（已跳过 {unavailable} 条）"
        )));
    }

    let mut empty_points = Vec::new();
    let mut index_points = Vec::new();
    let mut cap_points = Vec::new();
    let mut overlay_points = Vec::new();
    for point in &evaluated {
        let Some(index_return) = point.next_return else {
            continue;
        };
        let cap_exposure = point
            .decision
            .action
            .cap_pct
            .map_or(0.0, |cap| (cap / 10.0).clamp(0.0, 1.0));
        let overlay_active = point.decision.veto.tier != "none"
            || point
                .decision
                .gates
                .iter()
                .any(|gate| gate.rule_id == "R-M-04" && gate.status == "triggered");
        let overlay_exposure = if overlay_active { 0.0 } else { 1.0 };
        empty_points.push(DailyMetric {
            trade_date: point.trade_date.clone(),
            daily_return: 0.0,
            exposure: 0.0,
        });
        index_points.push(DailyMetric {
            trade_date: point.trade_date.clone(),
            daily_return: index_return,
            exposure: 1.0,
        });
        cap_points.push(DailyMetric {
            trade_date: point.trade_date.clone(),
            daily_return: index_return,
            exposure: cap_exposure,
        });
        overlay_points.push(DailyMetric {
            trade_date: point.trade_date.clone(),
            daily_return: index_return,
            exposure: overlay_exposure,
        });
    }
    if empty_points.is_empty() {
        return Err(ReplayError::NoReturns {
            decisions: evaluated.len(),
            unavailable,
            missing_index,
            no_next,
        });
    }

    let first_date = evaluated
        .first()
        .map(|point| point.trade_date.clone())
        .unwrap_or_default();
    let last_date = evaluated
        .last()
        .map(|point| point.trade_date.clone())
        .unwrap_or_default();
    let summary = summarize_decisions(&evaluated);
    let return_days = empty_points.len();

    let result = json!({
        "header": REPLAY_HEADER,
        "disclaimer": REPLAY_DISCLAIMER,
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "range": {
            "requested_from": from,
            "requested_to": to,
            "first_decision": first_date,
            "last_decision": last_date,
        },
        "counts": {
            "facts_in_range": target_rows.len(),
            "decisions": evaluated.len(),
            "return_days": return_days,
            "unavailable": unavailable,
            "missing_index_bar": missing_index,
            "no_next_return": no_next,
        },
        "summary": summary,
        "evaluation": {
            "methodology": {
                "return_basis": format!("上证指数（{INDEX_CODE}）close-to-close，day i 收盘状态 → 下一交易日收益（T+1）；不计成本、滑点、选股"),
                "modes": {
                    "cap_tenth": "仓位 = 阶段 cap / 10（B 表单位=成；B1 试错 3 成 → 0.30）",
                    "overlay": "暴露 1.0；方向 veto 激活或 R-M-04 指数走弱锁触发时归零（0.0）"
                },
                "metrics": "累计收益（复合）、最大回撤（收盘净值峰谷，负值）、夏普≈（日收益均值/样本标准差 × √242，rf=0）",
                "annualization": ANNUALIZATION,
                "risk_free_rate": RISK_FREE_RATE,
                "year_grouping": "按决策日年份分年",
                "separate_reporting": "cap_tenth 与 overlay 分开报、不混算；空仓与指数持有作为双基准；回放主报触发频率/覆盖/冲突审计/象限分布"
            },
            "baselines": {
                "empty": metric_report(&empty_points),
                "index_hold": metric_report(&index_points)
            },
            "modes": {
                "cap_tenth": metric_report(&cap_points),
                "overlay": metric_report(&overlay_points)
            }
        }
    });
    Ok(ReplayComputation {
        from_date: first_date,
        to_date: last_date,
        result,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn bar(date: &str, close: f64) -> IndexBar {
        IndexBar {
            trade_date: date.to_owned(),
            low: Some(close - 5.0),
            close: Some(close),
        }
    }

    fn fact(date: &str, available_at: &str) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(25),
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
            data_version: "v-replay-test".to_owned(),
            source_run_ids: Some("1".to_owned()),
            available_at: available_at.to_owned(),
            captured_at: available_at.to_owned(),
        }
    }

    fn approx(actual: &Value, expected: f64) {
        let value = actual.as_f64().unwrap();
        assert!((value - expected).abs() < 0.011, "{actual} != {expected}");
    }

    #[test]
    fn metric_report_compounds_drawdown_sharpe_and_splits_years() {
        let points = vec![
            DailyMetric {
                trade_date: "2025-12-31".to_owned(),
                daily_return: 0.10,
                exposure: 0.5,
            },
            DailyMetric {
                trade_date: "2026-01-02".to_owned(),
                daily_return: -0.10,
                exposure: 0.5,
            },
            DailyMetric {
                trade_date: "2026-01-05".to_owned(),
                daily_return: 0.20,
                exposure: 0.0,
            },
        ];
        let report = metric_report(&points);
        assert_eq!(report.overall.days, 3);
        assert!((report.overall.cumulative_return_pct + 0.25).abs() < 1e-9);
        assert!((report.overall.max_drawdown_pct + 5.0).abs() < 1e-9);
        assert!((report.overall.avg_exposure_pct - 33.33).abs() < 1e-9);
        assert_eq!(report.overall.flat_days, 1);
        assert_eq!(report.overall.sharpe, Some(0.0));

        let first = report.years.get("2025").unwrap();
        assert_eq!(first.days, 1);
        assert!((first.cumulative_return_pct - 5.0).abs() < 1e-9);
        assert_eq!(first.sharpe, None);
        let second = report.years.get("2026").unwrap();
        assert_eq!(second.days, 2);
        assert!((second.cumulative_return_pct + 5.0).abs() < 1e-9);
        assert!((second.max_drawdown_pct + 5.0).abs() < 1e-9);
        assert!((second.avg_exposure_pct - 25.0).abs() < 1e-9);
        assert_eq!(second.flat_days, 1);
    }

    #[test]
    fn compute_replay_reports_d40_modes_baselines_and_counts() {
        let facts = vec![
            fact("2025-12-31", "2025-12-31T07:00:00.000Z"),
            fact("2026-01-02", "2026-01-02T07:00:00.000Z"),
            fact("2026-01-05", "2026-01-05T07:00:00.000Z"),
            fact("2026-01-06", "2026-01-06T08:00:00.000Z"),
        ];
        let bars = vec![
            bar("2025-12-31", 100.0),
            bar("2026-01-02", 110.0),
            bar("2026-01-05", 99.0),
            bar("2026-01-06", 99.0),
        ];
        let out = compute_replay(&facts, &bars, None, None).unwrap();
        assert_eq!(out.from_date, "2025-12-31");
        assert_eq!(out.to_date, "2026-01-05");
        assert_eq!(out.result["header"], REPLAY_HEADER);
        assert!(out.result["disclaimer"]
            .as_str()
            .unwrap()
            .contains("不承诺均值 alpha"));
        assert_eq!(out.result["counts"]["facts_in_range"], 4);
        assert_eq!(out.result["counts"]["decisions"], 3);
        assert_eq!(out.result["counts"]["return_days"], 3);
        assert_eq!(out.result["counts"]["unavailable"], 1);
        assert_eq!(out.result["counts"]["missing_index_bar"], 0);
        assert_eq!(out.result["counts"]["no_next_return"], 0);

        approx(
            &out.result["evaluation"]["baselines"]["index_hold"]["cumulative_return_pct"],
            -1.0,
        );
        approx(
            &out.result["evaluation"]["baselines"]["index_hold"]["max_drawdown_pct"],
            -10.0,
        );
        approx(
            &out.result["evaluation"]["baselines"]["empty"]["cumulative_return_pct"],
            0.0,
        );
        assert_eq!(
            out.result["evaluation"]["baselines"]["empty"]["sharpe"],
            Value::Null
        );
        for mode in ["cap_tenth", "overlay"] {
            let report = &out.result["evaluation"]["modes"][mode];
            assert_eq!(report["days"], 3);
            assert!(report["years"].get("2025").is_some());
            assert!(report["years"].get("2026").is_some());
            assert!(report["avg_exposure_pct"].as_f64().unwrap() <= 100.0);
        }
        assert_eq!(
            out.result["summary"]["gate_counts"]["H-HEAT-01"]["passed"],
            3
        );
        assert!(
            out.result["summary"]["allowed_action_days"]["卖出"]
                .as_u64()
                .unwrap()
                <= 3
        );
    }

    #[test]
    fn future_facts_do_not_change_an_earlier_replay_window() {
        let facts = vec![
            fact("2025-12-31", "2025-12-31T07:00:00.000Z"),
            fact("2026-01-02", "2026-01-02T07:00:00.000Z"),
        ];
        let bars = vec![
            bar("2025-12-31", 100.0),
            bar("2026-01-02", 110.0),
            bar("2026-01-05", 99.0),
        ];
        let mut future = fact("2026-01-05", "2026-01-05T07:00:00.000Z");
        future.limit_up_count = Some(999);
        future.broken_rate = Some(99.0);
        future.max_ladder_height = Some(99);
        let mut facts_with_future = facts.clone();
        facts_with_future.push(future);
        let baseline =
            compute_replay(&facts, &bars, Some("2025-12-31"), Some("2026-01-02")).unwrap();
        let with_future = compute_replay(
            &facts_with_future,
            &bars,
            Some("2025-12-31"),
            Some("2026-01-02"),
        )
        .unwrap();
        assert_eq!(baseline.result["summary"], with_future.result["summary"]);
        assert_eq!(
            baseline.result["evaluation"]["modes"],
            with_future.result["evaluation"]["modes"]
        );
        assert_eq!(baseline.result["counts"]["decisions"], 2);
        assert_eq!(baseline.result["counts"]["return_days"], 2);
    }

    #[test]
    fn compute_replay_rejects_missing_facts_or_returns() {
        let facts = vec![fact("2025-12-31", "2025-12-31T07:00:00.000Z")];
        assert!(matches!(
            compute_replay(&[], &[bar("2025-12-31", 100.0)], None, None),
            Err(ReplayError::NoData(_))
        ));
        let no_returns = compute_replay(&facts, &[], None, None);
        assert!(matches!(
            no_returns,
            Err(ReplayError::NoReturns {
                decisions: 1,
                missing_index: 1,
                ..
            })
        ));
        let no_next = compute_replay(&facts, &[bar("2025-12-31", 100.0)], None, None);
        assert!(matches!(
            no_next,
            Err(ReplayError::NoReturns {
                decisions: 1,
                no_next: 1,
                ..
            })
        ));
        let out_of_range = compute_replay(
            &facts,
            &[bar("2025-12-31", 100.0)],
            Some("2026-01-01"),
            None,
        );
        assert!(matches!(out_of_range, Err(ReplayError::NoData(_))));
    }
}
