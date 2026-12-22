//! P3 Phase B: local deterministic rule-event alerts.
//!
//! Alerts are derived read-only from one rule decision (and its built-in
//! previous-day transition). They are not recommendations, not stored, and
//! never trigger orders. Delivery is limited to the console page and an
//! opt-in browser Notification while the page is open.

use serde::Serialize;

use crate::decision::RuleDecision;

pub const ALERTS_BOUNDARY: &str = "本地规则事件提醒：只用确定性规则输出与前一交易日切换信息派生事件；不调用外部模型，不改事实/规则/参数/门控，不构成投资建议，不下单。";
pub const ALERTS_DISCLAIMER: &str = "本提醒由本地确定性规则只读派生，仅提示规则事件与证据缺口，不调用外部模型、不预测行情、不构成投资建议、不提供交易指令；页面关闭后不会推送。";
pub const SEVERITY_CRITICAL: &str = "critical";
pub const SEVERITY_WARNING: &str = "warning";
pub const SEVERITY_INFO: &str = "info";

#[derive(Debug, Clone, Serialize)]
pub struct DecisionAlert {
    pub code: &'static str,
    pub severity: &'static str,
    pub title: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<&'static str>,
    pub citations: Vec<String>,
}

fn make_alert(
    code: &'static str,
    severity: &'static str,
    title: String,
    body: String,
    rule_id: Option<&'static str>,
    mut citations: Vec<String>,
) -> DecisionAlert {
    citations.sort();
    citations.dedup();
    DecisionAlert {
        code,
        severity,
        title,
        body,
        rule_id,
        citations,
    }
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

fn phase_code_label(code: &str) -> String {
    match code {
        "PRE" => "PRE".to_owned(),
        "ICE" => "冰点".to_owned(),
        "REPAIR" => "修复".to_owned(),
        "FERMENT" => "发酵".to_owned(),
        "EBB" => "退潮".to_owned(),
        other => other.to_owned(),
    }
}

fn quadrant_label(code: &str) -> String {
    match code {
        "LOW_PROFIT" => "低位赚钱".to_owned(),
        "HIGH_PROFIT" => "高位赚钱".to_owned(),
        "HIGH_LOSS" => "高位亏钱".to_owned(),
        "LOW_LOSS" => "低位亏钱".to_owned(),
        "UNKNOWN" => "未知".to_owned(),
        other => other.to_owned(),
    }
}

fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "无".to_owned()
    } else {
        items.join("、")
    }
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        SEVERITY_CRITICAL => 0,
        SEVERITY_WARNING => 1,
        _ => 2,
    }
}

/// Derive deterministic alerts for one decision. The result is sorted with
/// critical first, then warning, then informational events.
pub fn derive_alerts(decision: &RuleDecision) -> Vec<DecisionAlert> {
    let mut alerts = Vec::new();

    for gate in &decision.gates {
        let citations = vec![
            format!("rule:{}", gate.rule_id),
            format!("gate:{}", gate.rule_id),
        ];
        match gate.status.as_str() {
            "triggered" => alerts.push(make_alert(
                "gate_triggered",
                SEVERITY_CRITICAL,
                format!("硬门触发：{} {}", gate.rule_id, gate.name),
                format!(
                    "{}。触发时仅保留风险降低动作；R-M-04 触发时总仓上限为 0，不默认通过。",
                    gate.reason
                ),
                Some(gate.rule_id),
                citations,
            )),
            "skipped" => alerts.push(make_alert(
                "gate_skipped",
                SEVERITY_WARNING,
                format!("硬门跳过：{} {}", gate.rule_id, gate.name),
                format!(
                    "{}。skipped 不默认通过，动作仅保留持有/卖出且不新增风险。",
                    gate.reason
                ),
                Some(gate.rule_id),
                citations,
            )),
            _ => {}
        }
    }

    if decision.veto.tier != "none" {
        let severity = if decision.veto.tier == "strong" {
            SEVERITY_CRITICAL
        } else {
            SEVERITY_WARNING
        };
        alerts.push(make_alert(
            "veto_active",
            severity,
            format!("方向 Veto：{}", decision.veto.label),
            format!(
                "{}。否决动作：{}；卖出永不被 veto；最终动作仍需合取阶段 allow 与硬门。",
                decision.veto.reason,
                join_or_none(&decision.veto.actions)
            ),
            Some("R-E-04"),
            vec!["rule:R-E-04".to_owned()],
        ));
    } else if decision
        .transition
        .previous_veto_tier
        .as_deref()
        .is_some_and(|previous| previous != "none")
    {
        alerts.push(make_alert(
            "veto_released",
            SEVERITY_INFO,
            "方向 Veto 解除".to_owned(),
            "前一交易日存在方向 Veto，当日方向 veto 为空；最终动作仍需合取阶段 allow 与硬门。"
                .to_owned(),
            Some("R-E-04"),
            vec!["rule:R-E-04".to_owned()],
        ));
    }

    if let Some(previous) = decision.transition.previous_phase.as_deref() {
        if previous != decision.phase.code {
            let band = match (&decision.phase.band, &decision.phase.band_label) {
                (Some(band), Some(label)) => format!("{band} {label}"),
                (Some(band), None) => band.clone(),
                _ => "约束 UNKNOWN".to_owned(),
            };
            alerts.push(make_alert(
                "phase_changed",
                SEVERITY_INFO,
                format!(
                    "阶段切换：{} → {}",
                    phase_code_label(previous),
                    decision.phase.label
                ),
                format!(
                    "前一交易日阶段为 {}，当日为 {}（{}，阶段 cap {}）。{}",
                    phase_code_label(previous),
                    decision.phase.label,
                    band,
                    format_cap(decision.phase.cap_pct),
                    decision.phase.reason
                ),
                Some("R-M-05"),
                vec!["rule:R-M-05".to_owned(), "rule:R-E-05".to_owned()],
            ));
        }
    }

    if let Some(previous) = decision.transition.previous_quadrant.as_deref() {
        if previous != decision.quadrant.code {
            alerts.push(make_alert(
                "quadrant_changed",
                SEVERITY_INFO,
                format!(
                    "象限切换：{} → {}",
                    quadrant_label(previous),
                    decision.quadrant.label
                ),
                format!(
                    "前一交易日象限为 {}，当日为 {}。{}",
                    quadrant_label(previous),
                    decision.quadrant.label,
                    decision.quadrant.reason
                ),
                Some("R-E-03"),
                vec!["rule:R-E-03".to_owned(), "rule:R-E-05".to_owned()],
            ));
        }
    }

    if decision.phase.status == "unknown" {
        alerts.push(make_alert(
            "stage_unknown",
            SEVERITY_WARNING,
            "阶段约束 UNKNOWN".to_owned(),
            format!(
                "当前阶段 {}：{}。只减不增，不给出新增许可。",
                decision.phase.label, decision.phase.reason
            ),
            Some("R-M-05"),
            vec!["rule:R-M-05".to_owned()],
        ));
    }

    if decision.data_status != "complete" || !decision.missing_fields.is_empty() {
        let citations = decision
            .missing_fields
            .iter()
            .map(|field| format!("field:{field}"))
            .collect();
        let title = if decision.missing_fields.is_empty() {
            format!("数据状态：{}", decision.data_status)
        } else {
            format!("数据不完整：缺失 {} 个字段", decision.missing_fields.len())
        };
        let body = if decision.missing_fields.is_empty() {
            "数据状态非 complete；相关规则按 UNKNOWN/skipped 处理，不默认补零或通过。".to_owned()
        } else {
            format!(
                "缺失字段：{}；相关规则按 UNKNOWN/skipped 处理，不默认补零或通过。",
                decision.missing_fields.join("、")
            )
        };
        alerts.push(make_alert(
            "data_incomplete",
            SEVERITY_WARNING,
            title,
            body,
            None,
            citations,
        ));
    }

    alerts.sort_by_key(|alert| severity_rank(alert.severity));
    alerts
}

pub fn severity_counts(alerts: &[DecisionAlert]) -> (usize, usize, usize) {
    let mut critical = 0;
    let mut warning = 0;
    let mut info = 0;
    for alert in alerts {
        match alert.severity {
            SEVERITY_CRITICAL => critical += 1,
            SEVERITY_WARNING => warning += 1,
            _ => info += 1,
        }
    }
    (critical, warning, info)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn fixture() -> RuleDecision {
        let fact = etdx_store::MarketDailyFact {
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
            data_version: "v-alert-test".to_owned(),
            source_run_ids: None,
            available_at: "2026-04-02T07:00:00.000Z".to_owned(),
            captured_at: "2026-04-02T07:01:00.000Z".to_owned(),
        };
        let bars = vec![crate::decision::IndexBar {
            trade_date: "2026-04-02".to_owned(),
            low: Some(3800.0),
            close: Some(3900.0),
        }];
        crate::decision::evaluate_last(&[fact], &bars, &crate::decision::RuleParams::default())
            .unwrap()
            .unwrap()
    }

    fn quiet_decision() -> RuleDecision {
        let mut decision = fixture();
        decision.phase.code = "REPAIR".to_owned();
        decision.phase.label = "修复".to_owned();
        decision.phase.status = "computed".to_owned();
        decision.phase.band = Some("B1".to_owned());
        decision.phase.band_label = Some("试错".to_owned());
        decision.phase.cap_pct = Some(3.0);
        decision.phase.reason = "修复保持".to_owned();
        decision.quadrant.code = "LOW_PROFIT".to_owned();
        decision.quadrant.label = "低位赚钱".to_owned();
        decision.veto.tier = "none".to_owned();
        decision.veto.label = "无 veto".to_owned();
        decision.veto.actions = Vec::new();
        decision.gates.clear();
        decision.missing_fields.clear();
        decision.data_status = "complete".to_owned();
        decision.transition.previous_phase = Some("REPAIR".to_owned());
        decision.transition.previous_quadrant = Some("LOW_PROFIT".to_owned());
        decision.transition.previous_veto_tier = Some("none".to_owned());
        decision
    }

    fn codes(alerts: &[DecisionAlert]) -> Vec<&'static str> {
        alerts.iter().map(|alert| alert.code).collect()
    }

    #[test]
    fn quiet_day_without_changes_or_gates_has_no_alerts() {
        let alerts = derive_alerts(&quiet_decision());
        assert!(alerts.is_empty());
        assert_eq!(severity_counts(&alerts), (0, 0, 0));
    }

    #[test]
    fn derives_changes_warnings_and_orders_critical_first() {
        let mut decision = quiet_decision();
        decision.transition.previous_phase = Some("ICE".to_owned());
        decision.transition.previous_quadrant = Some("HIGH_LOSS".to_owned());
        decision.transition.previous_veto_tier = Some("none".to_owned());
        decision.veto.tier = "strong".to_owned();
        decision.veto.label = "强否决".to_owned();
        decision.veto.actions = vec!["新增".to_owned(), "加仓".to_owned()];
        decision.veto.reason = "方向=亏钱且约束强".to_owned();
        decision.gates = vec![
            crate::decision::GateOutput {
                rule_id: "H-HEAT-01",
                name: "高风险硬门：炸板率",
                status: "triggered".to_owned(),
                value: Some(55.0),
                threshold: Some(45.0),
                reason: "炸板率 55 > 45，触发".to_owned(),
                audit: serde_json::json!({}),
            },
            crate::decision::GateOutput {
                rule_id: "R-M-04",
                name: "系统性风险门：指数走弱锁",
                status: "skipped".to_owned(),
                value: None,
                threshold: None,
                reason: "缺少已完成的冰点簇 KP".to_owned(),
                audit: serde_json::json!({}),
            },
        ];
        decision.missing_fields = vec!["turnover_wan_yi".to_owned()];
        decision.data_status = "partial".to_owned();

        let alerts = derive_alerts(&decision);
        let found = codes(&alerts);
        for expected in [
            "gate_triggered",
            "veto_active",
            "phase_changed",
            "quadrant_changed",
            "gate_skipped",
            "data_incomplete",
        ] {
            assert!(found.contains(&expected), "missing {expected}: {found:?}");
        }
        assert_eq!(alerts[0].severity, SEVERITY_CRITICAL);
        assert_eq!(alerts[alerts.len() - 1].severity, SEVERITY_INFO);
        assert_eq!(severity_counts(&alerts), (2, 2, 2));
        let phase = alerts
            .iter()
            .find(|alert| alert.code == "phase_changed")
            .unwrap();
        assert!(phase.title.contains("冰点 → 修复"));
        assert!(phase.citations.contains(&"rule:R-E-05".to_owned()));
        let data = alerts
            .iter()
            .find(|alert| alert.code == "data_incomplete")
            .unwrap();
        assert!(data.citations.contains(&"field:turnover_wan_yi".to_owned()));
    }

    #[test]
    fn derives_stage_unknown_and_veto_release() {
        let mut decision = quiet_decision();
        decision.transition.previous_veto_tier = Some("weak".to_owned());
        decision.phase.status = "unknown".to_owned();
        decision.phase.code = "PRE".to_owned();
        decision.phase.label = "PRE".to_owned();
        decision.phase.band = None;
        decision.phase.band_label = None;
        decision.phase.cap_pct = None;
        decision.phase.reason = "尚无冰点候选日".to_owned();
        decision.transition.previous_phase = Some("PRE".to_owned());

        let alerts = derive_alerts(&decision);
        let found = codes(&alerts);
        assert!(found.contains(&"stage_unknown"));
        assert!(found.contains(&"veto_released"));
        assert!(!found.contains(&"veto_active"));
    }
}
