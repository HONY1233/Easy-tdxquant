//! Local, deterministic explanation layer for P1 Phase A.
//!
//! This is deliberately *not* an LLM call: it turns a deterministic decision
//! into a structured explanation report with claims, explicit citations and a
//! policy/citation validator. It reads only the decision and its evidence. A
//! future model provider can replace `explain` behind the same append-only
//! bundle contract, but it must keep this boundary: no fact writes, no rule or
//! parameter changes, no gate overrides and no orders.

use std::collections::BTreeSet;

use etdx_store::{
    NewResearchBundle, NewResearchClaim, NewResearchReport, NewResearchRun, NewResearchStep,
    NewResearchToolCall,
};
use serde_json::{json, Value};

use crate::decision::RuleDecision;

pub const LOCAL_PROVIDER: &str = "local_explainer";

pub const DISCLAIMER: &str = "本稿仅解释确定性规则输出与证据缺口，不修改规则、参数、门控或事实，不构成投资建议，不提供下单指令。";

/// Phrases that turn an explanation claim into a recommendation or execution
/// instruction. The local explainer never emits them; the validator enforces
/// that a future provider cannot smuggle them through claims either.
const FORBIDDEN_CLAIM_PHRASES: &[&str] = &[
    "建议买入",
    "建议卖出",
    "建议加仓",
    "建议减仓",
    "建议清仓",
    "推荐买入",
    "推荐卖出",
    "目标价",
    "止损",
    "止盈",
    "下单",
    "委托买入",
    "委托卖出",
    "必涨",
    "稳赚",
];

#[derive(Debug, Clone)]
pub struct DraftStep {
    pub seq: i64,
    pub kind: &'static str,
    pub status: &'static str,
    pub summary: String,
}

#[derive(Debug, Clone)]
pub struct DraftClaim {
    pub seq: i64,
    pub claim_type: &'static str,
    pub text: String,
    pub citations: Vec<String>,
    pub verdict: &'static str,
}

#[derive(Debug, Clone)]
pub struct DraftToolCall {
    pub seq: i64,
    pub tool: &'static str,
    pub args: Value,
    pub result_digest: Option<String>,
    pub status: &'static str,
}

#[derive(Debug, Clone)]
pub struct ResearchDraft {
    pub title: String,
    pub summary: String,
    pub body: String,
    pub disclaimer: String,
    pub steps: Vec<DraftStep>,
    pub claims: Vec<DraftClaim>,
    pub tool_calls: Vec<DraftToolCall>,
    pub supported_claims: usize,
    pub rejected_claims: usize,
}

/// Replace the local provider with a model-backed one only after the model
/// adapter is configured out-of-band (ignored `.env`), never through this API.
pub fn explain(
    decision: &RuleDecision,
    index_bars: usize,
    evaluated_rows: usize,
    excluded_unavailable: usize,
) -> ResearchDraft {
    let valid = valid_citations(decision);
    let mut raw_claims = Vec::new();
    let phase = &decision.phase;
    let band = match (&phase.band, &phase.band_label) {
        (Some(band), Some(label)) => format!(" {band} {label}"),
        (Some(band), None) => format!(" {band}"),
        _ => " 约束 UNKNOWN".to_owned(),
    };
    let cap = format_cap(decision.action.cap_pct);
    let allowed = join_or_none(&decision.action.allowed);
    let forbidden = join_or_none(&decision.action.forbidden);
    let date = decision.trade_date.as_str();

    raw_claims.push((
        "observation",
        format!(
            "规则判定：{date} 处于{}阶段{band}（总仓上限 {cap}），方向{}，位置{}，象限{}。",
            phase.label, decision.direction.label, decision.position.label, decision.quadrant.label
        ),
        citation_list(&[
            "rule:R-E-01",
            "rule:R-E-02",
            "rule:R-M-05",
            "field:limit_up_count",
            "field:max_ladder_height",
        ]),
    ));
    raw_claims.push((
        "rule_explanation",
        format!(
            "约束合成：flow={}，允许动作 {}；禁止动作 {}；总仓上限 {cap}。",
            decision.action.flow_label, allowed, forbidden
        ),
        citation_list(&[
            "rule:R-E-04",
            "rule:R-M-05",
            "gate:H-HEAT-01",
            "gate:R-M-04",
        ]),
    ));
    raw_claims.push((
        "rule_explanation",
        format!(
            "方向 veto：{}；{}",
            decision.veto.label, decision.veto.reason
        ),
        citation_list(&[
            "rule:R-E-04",
            "field:prev_limit_premium",
            "field:prev_lianban_premium",
            "field:big_loss_count",
        ]),
    ));

    let mut gap_parts: Vec<String> = Vec::new();
    let mut gap_citations: Vec<String> = Vec::new();
    for item in &decision.skipped {
        gap_parts.push(format!(
            "{}（{}）：{}",
            item.rule_id, item.code, item.detail
        ));
        gap_citations.push(format!("skipped:{}", item.rule_id));
    }
    if !decision.missing_fields.is_empty() {
        gap_parts.push(format!("缺失字段：{}", decision.missing_fields.join("、")));
        for field in &decision.missing_fields {
            gap_citations.push(format!("field:{field}"));
        }
    }
    if !decision.action.unknown_reason.is_empty() {
        gap_parts.push(format!(
            "动作收窄：{}",
            decision.action.unknown_reason.join("；")
        ));
    }
    if gap_parts.is_empty() {
        raw_claims.push((
            "counter_review",
            "证据缺口：本次无 skipped、无缺失字段、无未知轴或额外收窄。".to_owned(),
            citation_list(&["rule:R-E-04", "rule:R-M-05"]),
        ));
    } else {
        gap_citations.sort();
        gap_citations.dedup();
        raw_claims.push((
            "counter_review",
            format!(
                "证据缺口与未判定项：{}。skipped 不默认通过，相关动作已按保守口径收窄。",
                gap_parts.join("；")
            ),
            gap_citations,
        ));
    }

    raw_claims.push((
        "checklist",
        "人工核对项：退潮期、连板断层、题材一日游未编码为判定式，本次不生成通过/告警结论；指数走弱锁解除与人工确认要求保持不变。".to_owned(),
        citation_list(&["manual:red_lines", "rule:R-M-04"]),
    ));
    raw_claims.push((
        "observation",
        format!(
            "事实状态：{}；参与规则计算的交易日 {} 个；本次载入 {} 条，剔除未到可用时间 {} 条；上证指数日线 {} 条。",
            decision.data_status,
            decision.history_days,
            evaluated_rows,
            excluded_unavailable,
            index_bars
        ),
        citation_list(&["field:available_at", "gate:R-M-04"]),
    ));

    let mut claims = Vec::with_capacity(raw_claims.len());
    for (index, (claim_type, text, citations)) in raw_claims.into_iter().enumerate() {
        let verdict = validate_claim(&text, &citations, &valid);
        claims.push(DraftClaim {
            seq: index as i64 + 1,
            claim_type,
            text,
            citations,
            verdict,
        });
    }
    let supported_claims = claims
        .iter()
        .filter(|claim| claim.verdict == "supported")
        .count();
    let rejected_claims = claims.len() - supported_claims;

    let summary = format!(
        "{date}：{}阶段{band}，方向{}、位置{}、象限{}；{}，允许 {}，禁止 {}；硬门 {}/{} 通过，跳过/未知 {} 条。",
        phase.label,
        decision.direction.label,
        decision.position.label,
        decision.quadrant.label,
        decision.action.flow_label,
        allowed,
        forbidden,
        decision
            .gates
            .iter()
            .filter(|gate| gate.status == "passed")
            .count(),
        decision.gates.len(),
        decision.skipped.len()
    );

    let mut body = String::new();
    body.push_str(&summary);
    body.push('\n');
    body.push('\n');
    body.push_str("【规则解释与证据】\n");
    for claim in &claims {
        if claim.verdict == "supported" {
            body.push_str(&format!(
                "{}. [{}] {}\n",
                claim.seq,
                claim_type_label(claim.claim_type),
                claim.text
            ));
        }
    }
    if rejected_claims > 0 {
        body.push_str(&format!(
            "\n[校验] {rejected_claims} 条声明未通过引用/政策校验，已从正文剔除。\n"
        ));
    }
    body.push('\n');
    body.push_str("【边界】\n");
    body.push_str(DISCLAIMER);
    body.push('\n');

    let title = format!("{date} 规则解释稿（本地离线）");
    let steps = vec![
        DraftStep {
            seq: 1,
            kind: "load_decision",
            status: "succeeded",
            summary: "读取交易日决策、规则版本与事实/决策摘要".to_owned(),
        },
        DraftStep {
            seq: 2,
            kind: "collect_evidence",
            status: "succeeded",
            summary: "整理规则证据、硬门状态、跳过项与字段缺口".to_owned(),
        },
        DraftStep {
            seq: 3,
            kind: "draft_explanation",
            status: "succeeded",
            summary: "生成结构化解释声明与正文（本地离线，不调用外部模型）".to_owned(),
        },
        DraftStep {
            seq: 4,
            kind: "validate_claims",
            status: if rejected_claims == 0 {
                "succeeded"
            } else {
                "partial"
            },
            summary: format!(
                "引用与政策校验：{supported_claims}/{} 条 supported，{rejected_claims} 条被剔除",
                claims.len()
            ),
        },
    ];
    let tool_calls = vec![
        DraftToolCall {
            seq: 1,
            tool: "decision.read",
            args: json!({"trade_date": date, "source": "deterministic_decision_api"}),
            result_digest: Some(decision.decision_digest.clone()),
            status: "succeeded",
        },
        DraftToolCall {
            seq: 2,
            tool: "facts.snapshot",
            args: json!({"trade_date": date, "scope": "as_available_only"}),
            result_digest: Some(decision.facts_digest.clone()),
            status: "succeeded",
        },
    ];

    ResearchDraft {
        title,
        summary,
        body,
        disclaimer: DISCLAIMER.to_owned(),
        steps,
        claims,
        tool_calls,
        supported_claims,
        rejected_claims,
    }
}

fn citation_list(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn format_cap(value: Option<f64>) -> String {
    value.map_or_else(
        || "未知".to_owned(),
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

fn claim_type_label(claim_type: &str) -> &'static str {
    match claim_type {
        "observation" => "观察",
        "rule_explanation" => "规则解释",
        "counter_review" => "反方复核",
        "checklist" => "核对清单",
        _ => "声明",
    }
}

/// Citations allowed for one decision: known rules/evidence, gate statuses,
/// skipped branches, fact fields and the explicit manual red-line marker.
fn valid_citations(decision: &RuleDecision) -> BTreeSet<String> {
    let mut valid = BTreeSet::new();
    for item in &decision.evidence {
        valid.insert(format!("rule:{}", item.rule_id));
    }
    for gate in &decision.gates {
        valid.insert(format!("rule:{}", gate.rule_id));
        valid.insert(format!("gate:{}", gate.rule_id));
    }
    for hint in &decision.hints {
        valid.insert(format!("rule:{}", hint.rule_id));
        valid.insert(format!("hint:{}", hint.rule_id));
    }
    for skipped in &decision.skipped {
        valid.insert(format!("rule:{}", skipped.rule_id));
        valid.insert(format!("skipped:{}", skipped.rule_id));
    }
    if let Ok(Value::Object(map)) = serde_json::to_value(&decision.fact) {
        for key in map.keys() {
            valid.insert(format!("field:{key}"));
        }
    }
    valid.insert("manual:red_lines".to_owned());
    valid
}

/// A claim is supported only when it has at least one citation, every citation
/// is resolvable inside this decision, and its text contains no policy-banned
/// recommendation/execution phrase.
pub fn validate_claim(text: &str, citations: &[String], valid: &BTreeSet<String>) -> &'static str {
    if citations.is_empty() {
        return "unsupported";
    }
    if citations.iter().any(|citation| !valid.contains(citation)) {
        return "unsupported";
    }
    if !policy_allows(text) {
        return "unsupported";
    }
    "supported"
}

pub fn policy_allows(text: &str) -> bool {
    let normalized = text.to_ascii_lowercase();
    !FORBIDDEN_CLAIM_PHRASES
        .iter()
        .any(|phrase| text.contains(phrase) || normalized.contains(phrase))
}

/// Convert a draft into the insert-only store bundle.
pub fn build_bundle(
    decision: &RuleDecision,
    draft: &ResearchDraft,
    idempotency_key: Option<String>,
    now: &str,
) -> Result<NewResearchBundle, String> {
    let claims = draft
        .claims
        .iter()
        .map(|claim| {
            Ok(NewResearchClaim {
                seq: claim.seq,
                claim_type: claim.claim_type.to_owned(),
                text: claim.text.clone(),
                citations_json: serde_json::to_string(&claim.citations)
                    .map_err(|error| error.to_string())?,
                verdict: claim.verdict.to_owned(),
                created_at: now.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let steps = draft
        .steps
        .iter()
        .map(|step| NewResearchStep {
            seq: step.seq,
            kind: step.kind.to_owned(),
            status: step.status.to_owned(),
            summary: step.summary.clone(),
            created_at: now.to_owned(),
        })
        .collect();
    let tool_calls = draft
        .tool_calls
        .iter()
        .map(|call| {
            Ok(NewResearchToolCall {
                seq: call.seq,
                tool: call.tool.to_owned(),
                args_json: serde_json::to_string(&call.args).map_err(|error| error.to_string())?,
                result_digest: call.result_digest.clone(),
                status: call.status.to_owned(),
                error: None,
                created_at: now.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(NewResearchBundle {
        run: NewResearchRun {
            trade_date: decision.trade_date.clone(),
            decision_digest: decision.decision_digest.clone(),
            facts_digest: decision.facts_digest.clone(),
            rule_version: decision.rule_version.to_owned(),
            param_version: decision.param_version.to_owned(),
            provider: LOCAL_PROVIDER.to_owned(),
            status: "succeeded".to_owned(),
            idempotency_key,
            error: None,
            created_at: now.to_owned(),
            finished_at: Some(now.to_owned()),
        },
        steps,
        report: NewResearchReport {
            trade_date: decision.trade_date.clone(),
            decision_digest: decision.decision_digest.clone(),
            title: draft.title.clone(),
            summary: draft.summary.clone(),
            body: draft.body.clone(),
            disclaimer: draft.disclaimer.clone(),
            created_at: now.to_owned(),
        },
        claims,
        tool_calls,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::decision::{evaluate_series, RuleParams};
    use etdx_store::MarketDailyFact;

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

    fn sample_decision() -> RuleDecision {
        let rows = vec![fact("2026-04-01", 25), fact("2026-04-02", 60)];
        evaluate_series(&rows, &[], &RuleParams::default())
            .unwrap()
            .pop()
            .unwrap()
    }

    #[test]
    fn local_explainer_claims_have_resolvable_citations_and_pass_policy() {
        let decision = sample_decision();
        let valid = valid_citations(&decision);
        let draft = explain(&decision, 0, 2, 0);
        assert!(draft.supported_claims >= 5);
        assert_eq!(draft.rejected_claims, 0);
        assert!(draft.summary.contains("修复"));
        assert!(draft.summary.contains("高位赚钱"));
        assert!(draft.body.contains("不提供下单指令"));
        assert!(draft.body.contains("R-M-04"));
        for claim in &draft.claims {
            assert_eq!(claim.verdict, "supported", "{}", claim.text);
            assert!(!claim.citations.is_empty());
            for citation in &claim.citations {
                assert!(valid.contains(citation), "unresolved citation {citation}");
            }
            assert!(policy_allows(&claim.text), "{}", claim.text);
        }
        let bundle = build_bundle(
            &decision,
            &draft,
            Some("key-1".to_owned()),
            "2026-04-02T07:10:00.000Z",
        )
        .unwrap();
        assert_eq!(bundle.run.status, "succeeded");
        assert_eq!(bundle.run.provider, LOCAL_PROVIDER);
        assert_eq!(bundle.claims.len(), draft.claims.len());
        assert_eq!(bundle.tool_calls.len(), 2);
    }

    #[test]
    fn validator_rejects_unknown_citation_and_recommendation_language() {
        let decision = sample_decision();
        let valid = valid_citations(&decision);
        assert_eq!(validate_claim("无引用声明", &[], &valid), "unsupported");
        assert_eq!(
            validate_claim("未知引用", &["rule:R-NOT-EXIST".to_owned()], &valid),
            "unsupported"
        );
        assert_eq!(
            validate_claim("建议买入该股", &["rule:R-E-01".to_owned()], &valid),
            "unsupported"
        );
        assert_eq!(
            validate_claim("目标价 20 元", &["rule:R-E-01".to_owned()], &valid),
            "unsupported"
        );
        assert_eq!(
            validate_claim("方向为赚钱", &["rule:R-E-01".to_owned()], &valid),
            "supported"
        );
        assert!(policy_allows("本稿不构成投资建议"));
        assert!(!policy_allows("这里给出止损位"));
    }
}
