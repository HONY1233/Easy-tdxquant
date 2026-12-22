//! Local deterministic pre-open / post-close briefs (P2 Phase B).
//!
//! Briefs only restate the deterministic rule output and evidence gaps. They
//! never call a model, never touch facts/rules/parameters/gates, and have no
//! recommendation or order language.

use crate::decision::RuleDecision;

pub const BRIEF_DISCLAIMER: &str = "本简报由本地确定性规则生成，仅复述规则输出与证据缺口，不调用外部模型、不预测行情、不构成投资建议、不提供交易指令。";
pub const BRIEF_SOURCE: &str = "local_deterministic";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BriefKind {
    PostClose,
    PreOpen,
}

impl BriefKind {
    pub const ALL: [Self; 2] = [Self::PostClose, Self::PreOpen];

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "post_close" => Some(Self::PostClose),
            "pre_open" => Some(Self::PreOpen),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PostClose => "post_close",
            Self::PreOpen => "pre_open",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PostClose => "盘后复盘简报",
            Self::PreOpen => "盘前简报",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BriefDraft {
    pub title: String,
    pub body: String,
}

fn format_cap(value: Option<f64>) -> String {
    value.map_or_else(
        || "约束 UNKNOWN".to_owned(),
        |cap| {
            if cap == 0.0 {
                "0 成（空仓）".to_owned()
            } else {
                format!("{cap} 成（{}%）", cap * 10.0)
            }
        },
    )
}

fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "无".to_owned()
    } else {
        items.join("、")
    }
}

fn gate_status_label(status: &str) -> &'static str {
    match status {
        "triggered" => "触发",
        "passed" => "通过",
        "skipped" => "跳过（不默认通过）",
        _ => "未知",
    }
}

fn gate_summary(decision: &RuleDecision) -> String {
    if decision.gates.is_empty() {
        return "无硬门记录".to_owned();
    }
    decision
        .gates
        .iter()
        .map(|gate| format!("{} {}", gate.rule_id, gate_status_label(&gate.status)))
        .collect::<Vec<_>>()
        .join("；")
}

fn gaps_summary(decision: &RuleDecision) -> String {
    let mut parts = Vec::new();
    for skipped in &decision.skipped {
        parts.push(format!(
            "{}（{}）：{}",
            skipped.rule_id, skipped.code, skipped.detail
        ));
    }
    if !decision.missing_fields.is_empty() {
        parts.push(format!("缺失字段：{}", decision.missing_fields.join("、")));
    }
    if parts.is_empty() {
        "无 skipped、无缺失字段".to_owned()
    } else {
        parts.join("；")
    }
}

fn rule_state_line(decision: &RuleDecision) -> String {
    let band = match (&decision.phase.band, &decision.phase.band_label) {
        (Some(band), Some(label)) => format!(" {band} {label}"),
        (Some(band), None) => format!(" {band}"),
        _ => " 约束 UNKNOWN".to_owned(),
    };
    format!(
        "{} 处于{}阶段{band}，方向{}，位置{}，象限{}。",
        decision.trade_date,
        decision.phase.label,
        decision.direction.label,
        decision.position.label,
        decision.quadrant.label
    )
}

fn action_lines(decision: &RuleDecision) -> Vec<String> {
    vec![
        format!(
            "允许动作：{}；禁止动作：{}；flow={}（{}）。",
            join_or_none(&decision.action.allowed),
            join_or_none(&decision.action.forbidden),
            decision.action.flow,
            decision.action.flow_label
        ),
        format!(
            "阶段 band cap：{}；约束合成总仓上限：{}。",
            format_cap(decision.phase.cap_pct),
            format_cap(decision.action.cap_pct)
        ),
    ]
}

pub fn draft(kind: BriefKind, brief_date: &str, decision: &RuleDecision) -> BriefDraft {
    let title = match kind {
        BriefKind::PostClose => format!("{} 盘后复盘简报（本地确定性）", decision.trade_date),
        BriefKind::PreOpen => format!(
            "{brief_date} 盘前简报（基准交易日 {}，本地确定性）",
            decision.trade_date
        ),
    };
    let mut lines: Vec<String> = Vec::new();
    match kind {
        BriefKind::PostClose => {
            lines.push(format!("【规则结论】{}", rule_state_line(decision)));
            lines.push(format!(
                "【动作与预算】{}",
                action_lines(decision).join(" ")
            ));
            lines.push(format!(
                "【方向 Veto】{}（{}）。",
                decision.veto.label, decision.veto.reason
            ));
            lines.push(format!("【硬门】{}。", gate_summary(decision)));
            lines.push(format!("【证据缺口】{}。", gaps_summary(decision)));
            lines.push(
                "【人工核对】退潮期、连板断层、题材一日游未编码为判定式；指数走弱锁解除与人工确认要求保持不变。"
                    .to_owned(),
            );
            lines.push(format!(
                "【数据状态】{}；历史样本 {} 个交易日；事实摘要 {}；决策摘要 {}。",
                decision.data_status,
                decision.history_days,
                decision.facts_digest,
                decision.decision_digest
            ));
        }
        BriefKind::PreOpen => {
            lines.push(format!(
                "【基准交易日】盘前简报生成于 {brief_date}，仅基于最近可用基准交易日 {} 的收盘规则输出。",
                decision.trade_date
            ));
            lines.push(format!("【基准规则状态】{}", rule_state_line(decision)));
            lines.push(format!(
                "【关注动作与预算】{}",
                action_lines(decision).join(" ")
            ));
            lines.push(format!(
                "【基准日 Veto】{}（{}）。",
                decision.veto.label, decision.veto.reason
            ));
            lines.push(format!("【基准日硬门】{}。", gate_summary(decision)));
            lines.push(format!("【待核对缺口】{}。", gaps_summary(decision)));
            lines.push(
                "【盘前边界】不预测集合竞价与开盘方向，不修改规则、参数、门控或事实；盘中出现新事实前不改变基准结论。"
                    .to_owned(),
            );
        }
    }
    lines.push(format!("【固定说明】{BRIEF_DISCLAIMER}"));
    BriefDraft {
        title,
        body: lines.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use etdx_store::MarketDailyFact;

    use super::*;

    fn decision() -> RuleDecision {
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
            data_version: "v-test".to_owned(),
            source_run_ids: None,
            available_at: "2026-04-02T07:00:00.000Z".to_owned(),
            captured_at: "2026-04-02T07:01:00.000Z".to_owned(),
        };
        let facts = vec![fact];
        let bars = vec![crate::decision::IndexBar {
            trade_date: "2026-04-02".to_owned(),
            low: Some(3800.0),
            close: Some(3900.0),
        }];
        crate::decision::evaluate_last(&facts, &bars, &crate::decision::RuleParams::default())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn brief_kinds_parse_and_round_trip() {
        for kind in BriefKind::ALL {
            assert_eq!(BriefKind::parse(kind.as_str()), Some(kind));
            assert_ne!(kind.label(), "");
        }
        assert_eq!(BriefKind::parse("unknown"), None);
    }

    #[test]
    fn post_close_and_pre_open_drafts_restate_rules_without_recommendations() {
        let decision = decision();
        let close = draft(BriefKind::PostClose, "2026-04-02", &decision);
        assert_eq!(close.title, "2026-04-02 盘后复盘简报（本地确定性）");
        assert!(close.body.contains("【规则结论】"));
        assert!(close.body.contains("【人工核对】"));
        assert_eq!(format_cap(Some(3.0)), "3 成（30%）");
        assert!(close.body.contains("总仓上限"));
        assert!(close.body.contains(BRIEF_DISCLAIMER));

        let pre = draft(BriefKind::PreOpen, "2026-04-03", &decision);
        assert_eq!(
            pre.title,
            "2026-04-03 盘前简报（基准交易日 2026-04-02，本地确定性）"
        );
        assert!(pre.body.contains("仅基于最近可用基准交易日 2026-04-02"));
        assert!(pre.body.contains("不预测集合竞价与开盘方向"));
        assert!(pre.body.contains(BRIEF_DISCLAIMER));

        for text in [&close.body, &pre.body, &close.title, &pre.title] {
            for forbidden in [
                "建议买入",
                "建议卖出",
                "推荐买入",
                "推荐卖出",
                "目标价",
                "止损",
                "下单",
            ] {
                assert!(!text.contains(forbidden), "{forbidden} found in {text}");
            }
        }
    }
}
