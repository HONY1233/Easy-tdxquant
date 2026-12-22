//! P3 Phase C: local manual paper portfolio checks.
//!
//! Paper positions are user-maintained hypothetical weights. They never feed
//! facts, rules, decisions, gates or orders. The only rule linkage is a
//! read-only comparison against the day's deterministic action cap, plus the
//! displayed single-stock constant as a non-authoritative warning.

use etdx_store::PaperPosition;
use serde::Serialize;

use crate::decision::RuleDecision;

pub const PAPER_BOUNDARY: &str = "本地纸面组合：手工维护假设权重，只对照确定性规则动作总仓上限与展示约束；不构成投资建议，不写事实/规则/参数/门控，不执行交易或下单。";
pub const PAPER_DISCLAIMER: &str = "本地纸面组合仅用于人工记录与规则口径核对，不代表真实持仓、策略收益证明或交易指令；不调用外部模型、不连接券商、不自动下单。";

#[derive(Debug, Clone, Serialize)]
pub struct PaperCheck {
    pub code: &'static str,
    pub severity: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperSummary {
    pub position_count: usize,
    pub total_weight_pct: f64,
    pub rule_cap_tenth: Option<f64>,
    pub rule_cap_pct: Option<f64>,
    pub status: &'static str,
    pub over_by_pct: f64,
    pub checks: Vec<PaperCheck>,
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn position_label(position: &PaperPosition) -> String {
    if position.name.trim().is_empty() {
        position.code.clone()
    } else {
        format!("{}（{}）", position.name, position.code)
    }
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        "critical" => 0,
        "warning" => 1,
        _ => 2,
    }
}

pub fn summarize(decision: &RuleDecision, positions: &[PaperPosition]) -> PaperSummary {
    let total_weight_pct = round2(positions.iter().map(|position| position.weight_pct).sum());
    let rule_cap_pct = decision.action.cap_pct.map(|cap| round2(cap * 10.0));
    let mut checks = Vec::new();
    let mut status = "empty";
    let mut over_by_pct = 0.0;

    if !positions.is_empty() {
        match rule_cap_pct {
            None => {
                status = "cap_unknown";
                checks.push(PaperCheck {
                    code: "cap_unknown",
                    severity: "warning",
                    message:
                        "当日动作约束总仓上限 UNKNOWN，纸面组合无法校验总权重是否超过规则 cap。"
                            .to_owned(),
                });
            }
            Some(cap_pct) => {
                if total_weight_pct > cap_pct + 0.0001 {
                    status = "over_cap";
                    over_by_pct = round2(total_weight_pct - cap_pct);
                    let cap_tenth = decision.action.cap_pct.unwrap_or_default();
                    checks.push(PaperCheck {
                        code: "over_cap",
                        severity: "critical",
                        message: format!(
                            "纸面总权重 {total_weight_pct}% 超过当日动作允许总仓上限 {cap_pct}%（{cap_tenth} 成）。"
                        ),
                    });
                } else {
                    status = "within_cap";
                }
            }
        }

        let single_limit = decision.constraints.single_stock_cap_pct;
        for position in positions {
            if position.weight_pct > single_limit + 0.0001 {
                checks.push(PaperCheck {
                    code: "single_stock_cap_exceeded",
                    severity: "warning",
                    message: format!(
                        "单票 {} 权重 {}% 超过展示常量 {}%（单票上限尚未接入规则引擎动作许可）。",
                        position_label(position),
                        position.weight_pct,
                        single_limit
                    ),
                });
            }
        }
    }

    checks.sort_by_key(|check| severity_rank(check.severity));
    PaperSummary {
        position_count: positions.len(),
        total_weight_pct,
        rule_cap_tenth: decision.action.cap_pct,
        rule_cap_pct,
        status,
        over_by_pct,
        checks,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use etdx_store::MarketDailyFact;

    use super::*;

    fn decision_with_cap(cap: Option<f64>) -> RuleDecision {
        let fact = MarketDailyFact {
            trade_date: "2026-04-02".to_owned(),
            up_count: Some(3000),
            down_count: Some(2000),
            limit_up_count: Some(60),
            limit_down_count: Some(10),
            broken_count: Some(20),
            broken_rate: Some(20.0),
            promotion_1to2: Some(0.4),
            promotion_2to3: Some(0.35),
            prev_limit_premium: Some(1.9),
            prev_lianban_premium: Some(2.4),
            max_ladder_height: Some(6),
            big_loss_count: Some(40),
            heat_synthetic: Some(65.0),
            turnover_wan_yi: Some(1.8),
            index_pct: Some(0.6),
            data_version: "v-paper-test".to_owned(),
            source_run_ids: None,
            available_at: "2026-04-02T07:00:00.000Z".to_owned(),
            captured_at: "2026-04-02T07:01:00.000Z".to_owned(),
        };
        let mut decision =
            crate::decision::evaluate_last(&[fact], &[], &crate::decision::RuleParams::default())
                .unwrap()
                .unwrap();
        decision.action.cap_pct = cap;
        decision
    }

    fn position(code: &str, weight_pct: f64) -> PaperPosition {
        PaperPosition {
            id: 1,
            trade_date: "2026-04-02".to_owned(),
            code: code.to_owned(),
            name: String::new(),
            theme: String::new(),
            weight_pct,
            note: String::new(),
            created_at: "2026-04-02T08:00:00.000Z".to_owned(),
            updated_at: "2026-04-02T08:00:00.000Z".to_owned(),
        }
    }

    #[test]
    fn empty_portfolio_is_reported_without_checks() {
        let summary = summarize(&decision_with_cap(Some(3.0)), &[]);
        assert_eq!(summary.status, "empty");
        assert_eq!(summary.position_count, 0);
        assert_eq!(summary.total_weight_pct, 0.0);
        assert_eq!(summary.rule_cap_pct, Some(30.0));
        assert!(summary.checks.is_empty());
    }

    #[test]
    fn within_and_over_cap_compare_against_the_rule_action_cap() {
        let within = summarize(
            &decision_with_cap(Some(3.0)),
            &[position("sh600519", 20.0), position("sz000001", 10.0)],
        );
        assert_eq!(within.status, "within_cap");
        assert_eq!(within.total_weight_pct, 30.0);
        assert_eq!(within.over_by_pct, 0.0);
        assert!(within.checks.is_empty());

        let over = summarize(
            &decision_with_cap(Some(3.0)),
            &[position("sh600519", 20.0), position("sz000001", 15.0)],
        );
        assert_eq!(over.status, "over_cap");
        assert_eq!(over.over_by_pct, 5.0);
        assert_eq!(over.checks[0].code, "over_cap");
        assert_eq!(over.checks[0].severity, "critical");
        assert!(over.checks[0].message.contains("35%"));
        assert!(over.checks[0].message.contains("30%"));
    }

    #[test]
    fn single_stock_display_constant_warns_without_changing_cap_status() {
        let mut high = position("sh600519", 32.0);
        high.name = "贵州茅台".to_owned();
        let summary = summarize(
            &decision_with_cap(Some(5.0)),
            &[high, position("sz000001", 3.0)],
        );
        assert_eq!(summary.status, "within_cap");
        assert_eq!(summary.checks.len(), 1);
        assert_eq!(summary.checks[0].code, "single_stock_cap_exceeded");
        assert!(summary.checks[0].message.contains("贵州茅台（sh600519）"));
        assert!(summary.checks[0].message.contains("32%"));
        assert!(summary.checks[0].message.contains("30%"));
    }

    #[test]
    fn unknown_cap_is_never_treated_as_passed() {
        let summary = summarize(&decision_with_cap(None), &[position("sh600519", 10.0)]);
        assert_eq!(summary.status, "cap_unknown");
        assert_eq!(summary.rule_cap_pct, None);
        assert_eq!(summary.checks[0].code, "cap_unknown");
        assert_eq!(summary.checks[0].severity, "warning");
    }
}
