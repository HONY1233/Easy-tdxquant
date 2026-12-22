//! P3 Phase A: local constrained, read-only Q&A over deterministic rule output.
//!
//! This is deliberately not an LLM or open-ended chatbot. It parses a small
//! fixed set of intents (decision summary, veto reason, evidence gaps, gate
//! status, rule lookup) and answers only from stored facts and the rule
//! catalog. No writes, no external model, and no order path exist here.

use etdx_store::Store;
use serde_json::{json, Value};

use crate::api_decision::{evaluate_day, rules_payload, valid_date};
use crate::decision::{RuleDecision, PARAM_VERSION, RULE_VERSION};
use crate::server::ApiError;

pub const QA_BOUNDARY: &str = "本地受限只读问答：只解析固定意图并引用规则目录/已落库决策；不调用外部模型，不改事实/规则/参数/门控，不构成投资建议，不下单。";
pub const QA_DISCLAIMER: &str = "本回答由本地确定性规则与已落库数据生成，仅解释规则输出与证据缺口，不调用外部模型、不预测行情、不构成投资建议、不提供交易指令。";
pub const QUESTION_MAX_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QaIntent {
    Decision,
    Veto,
    Gaps,
    Gates,
    Rule,
    Unsupported,
}

impl QaIntent {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Veto => "veto",
            Self::Gaps => "gaps",
            Self::Gates => "gates",
            Self::Rule => "rule",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedQuestion {
    pub intent: QaIntent,
    pub date: Option<String>,
    pub rule_ids: Vec<String>,
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// Finds the first ASCII `YYYY-MM-DD` token without assuming byte boundaries
/// around Chinese text.
fn extract_date_token(question: &str) -> Option<String> {
    let bytes = question.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    for start in 0..=bytes.len() - 10 {
        let window = &bytes[start..start + 10];
        let shaped = window.iter().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });
        if shaped {
            return std::str::from_utf8(window).ok().map(str::to_owned);
        }
    }
    None
}

fn matched_rule_ids(question: &str, catalog: &Value) -> Vec<String> {
    let upper = question.to_uppercase();
    let mut matched = Vec::new();
    if let Some(rules) = catalog.get("rules").and_then(Value::as_array) {
        for item in rules {
            let Some(rule_id) = item.get("rule_id").and_then(Value::as_str) else {
                continue;
            };
            if upper.contains(rule_id) {
                matched.push(rule_id.to_owned());
            }
        }
    }
    matched
}

fn parse_question(question: &str, catalog: &Value) -> Result<ParsedQuestion, ApiError> {
    let trimmed = question.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("question 不能为空"));
    }
    if trimmed.chars().count() > QUESTION_MAX_CHARS {
        return Err(ApiError::bad_request(format!(
            "question 不能超过 {QUESTION_MAX_CHARS} 个字符"
        )));
    }
    let date = extract_date_token(trimmed)
        .map(|token| valid_date(&token))
        .transpose()?;
    let rule_ids = matched_rule_ids(trimmed, catalog);
    if !rule_ids.is_empty() {
        return Ok(ParsedQuestion {
            intent: QaIntent::Rule,
            date,
            rule_ids,
        });
    }
    let lower = trimmed.to_lowercase();
    let intent = if contains_any(
        &lower,
        &[
            "veto",
            "否决",
            "为什么不能",
            "为什么不可",
            "不能新增",
            "不能加仓",
            "不能补仓",
            "不能接力",
            "不能持有",
        ],
    ) {
        QaIntent::Veto
    } else if contains_any(
        &lower,
        &["缺口", "缺失", "跳过", "skipped", "unknown", "未知"],
    ) {
        QaIntent::Gaps
    } else if contains_any(&lower, &["硬门", "风险门", "gate", "门控"]) {
        QaIntent::Gates
    } else if date.is_some()
        || contains_any(
            &lower,
            &[
                "决策",
                "阶段",
                "方向",
                "位置",
                "象限",
                "仓位",
                "动作",
                "允许",
                "禁止",
                "flow",
                "今天",
                "今日",
                "最新",
                "现在",
                "怎么样",
                "如何",
                "状态",
                "能买",
                "能加仓",
                "能接力",
                "能持有",
                "能卖",
                "卖出",
                "买入",
                "持有",
            ],
        )
    {
        QaIntent::Decision
    } else {
        QaIntent::Unsupported
    };
    Ok(ParsedQuestion {
        intent,
        date,
        rule_ids,
    })
}

fn push_citation(citations: &mut Vec<String>, citation: String) {
    if !citations.contains(&citation) {
        citations.push(citation);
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

fn gaps_text(decision: &RuleDecision) -> String {
    let mut parts = Vec::new();
    if decision.skipped.is_empty() {
        parts.push("无 skipped".to_owned());
    } else {
        for skipped in &decision.skipped {
            parts.push(format!(
                "{}（{}）：{}",
                skipped.rule_id, skipped.code, skipped.detail
            ));
        }
    }
    if decision.missing_fields.is_empty() {
        parts.push("无缺失字段".to_owned());
    } else {
        parts.push(format!("缺失字段：{}", decision.missing_fields.join("、")));
    }
    if !decision.unknown_reason.is_empty() {
        parts.push(format!(
            "未知约束：{}",
            join_or_none(&decision.unknown_reason)
        ));
    }
    parts.join("；")
}

fn gates_text(decision: &RuleDecision) -> String {
    if decision.gates.is_empty() {
        return "无硬门记录".to_owned();
    }
    decision
        .gates
        .iter()
        .map(|gate| {
            format!(
                "{} {}（{}）",
                gate.rule_id,
                gate_status_label(&gate.status),
                gate.reason
            )
        })
        .collect::<Vec<_>>()
        .join("；")
}

fn decision_answer(decision: &RuleDecision) -> String {
    let phase = match (&decision.phase.band, &decision.phase.band_label) {
        (Some(band), Some(label)) => format!("{}（{band} {label}）", decision.phase.label),
        (Some(band), None) => format!("{}（{band}）", decision.phase.label),
        _ => format!("{}（约束 UNKNOWN）", decision.phase.label),
    };
    format!(
        "{} 决策：{}，方向{}，位置{}，象限{}。\n允许动作：{}；禁止动作：{}；flow={}（{}）；总仓上限 {}。\n方向 Veto：{}（{}）。\n硬门：{}。\n证据缺口：{}。\n数据状态：{}。",
        decision.trade_date,
        phase,
        decision.direction.label,
        decision.position.label,
        decision.quadrant.label,
        join_or_none(&decision.action.allowed),
        join_or_none(&decision.action.forbidden),
        decision.action.flow,
        decision.action.flow_label,
        format_cap(decision.action.cap_pct),
        decision.veto.label,
        decision.veto.reason,
        gates_text(decision),
        gaps_text(decision),
        decision.data_status,
    )
}

fn decision_citations(decision: &RuleDecision) -> Vec<String> {
    let mut citations = Vec::new();
    for item in &decision.evidence {
        push_citation(&mut citations, format!("rule:{}", item.rule_id));
    }
    for gate in &decision.gates {
        push_citation(&mut citations, format!("rule:{}", gate.rule_id));
        push_citation(&mut citations, format!("gate:{}", gate.rule_id));
    }
    for skipped in &decision.skipped {
        push_citation(&mut citations, format!("rule:{}", skipped.rule_id));
        push_citation(&mut citations, format!("skipped:{}", skipped.rule_id));
    }
    for field in &decision.missing_fields {
        push_citation(&mut citations, format!("field:{field}"));
    }
    citations
}

fn veto_answer(decision: &RuleDecision) -> String {
    let actions = if decision.veto.actions.is_empty() {
        "无".to_owned()
    } else {
        decision.veto.actions.join("、")
    };
    format!(
        "{} 方向 Veto：{}（tier={}）；否决动作：{}；{}。\n强信号：{}（{}）。\n方向 Veto 只依据方向轴；最终动作仍需合取阶段 allow 与硬门约束。",
        decision.trade_date,
        decision.veto.label,
        decision.veto.tier,
        actions,
        decision.veto.reason,
        if decision.veto.strong_signal {
            "成立"
        } else {
            "未成立"
        },
        decision.direction.strong_reason,
    )
}

fn veto_citations(decision: &RuleDecision) -> Vec<String> {
    let mut citations = vec!["rule:R-E-04".to_owned()];
    for signal in &decision.direction.signals {
        let field = if signal.field == "big_loss_count_change" {
            "big_loss_count"
        } else {
            signal.field
        };
        push_citation(&mut citations, format!("field:{field}"));
    }
    citations
}

fn gaps_answer(decision: &RuleDecision) -> String {
    format!(
        "{} 证据缺口：{}。\n人工红线（退潮期、连板断层、题材一日游）未编码为判定式，需人工核对；跳过/缺失不默认通过，未知约束只减不增。",
        decision.trade_date,
        gaps_text(decision)
    )
}

fn gaps_citations(decision: &RuleDecision) -> Vec<String> {
    let mut citations = Vec::new();
    for skipped in &decision.skipped {
        push_citation(&mut citations, format!("rule:{}", skipped.rule_id));
        push_citation(&mut citations, format!("skipped:{}", skipped.rule_id));
    }
    for field in &decision.missing_fields {
        push_citation(&mut citations, format!("field:{field}"));
    }
    push_citation(&mut citations, "manual:red_lines".to_owned());
    citations
}

fn gates_answer(decision: &RuleDecision) -> String {
    format!(
        "{} 硬门：{}。\n门控口径：triggered 仅保留卖出；R-M-04 触发时总仓上限为 0；skipped 仅保留持有/卖出且不默认通过。",
        decision.trade_date,
        gates_text(decision)
    )
}

fn gates_citations(decision: &RuleDecision) -> Vec<String> {
    let mut citations = Vec::new();
    for gate in &decision.gates {
        push_citation(&mut citations, format!("rule:{}", gate.rule_id));
        push_citation(&mut citations, format!("gate:{}", gate.rule_id));
    }
    citations
}

fn base_payload(
    question: &str,
    intent: QaIntent,
    answer: String,
    mut citations: Vec<String>,
    trade_date: Option<String>,
    rule_ids: Vec<String>,
    decision_digest: Option<String>,
) -> Value {
    citations.sort();
    citations.dedup();
    json!({
        "question": question,
        "intent": intent.as_str(),
        "answer": answer,
        "citations": citations,
        "trade_date": trade_date,
        "rule_ids": rule_ids,
        "rule_version": RULE_VERSION,
        "param_version": PARAM_VERSION,
        "decision_digest": decision_digest,
        "policy": {
            "read_only": true,
            "external_model": false,
            "orders": false,
            "boundary": QA_BOUNDARY,
        },
        "disclaimer": QA_DISCLAIMER,
    })
}

fn unsupported_payload(question: &str) -> Value {
    let answer = "该问题不在本地受限问答支持的固定意图内，未调用外部模型，也不会猜测答案。支持：指定日/最新决策摘要、方向 Veto 原因、证据缺口、硬门状态、规则编号解释（如 R-E-04、R-M-04、H-HEAT-01）。".to_owned();
    base_payload(
        question,
        QaIntent::Unsupported,
        answer,
        Vec::new(),
        None,
        Vec::new(),
        None,
    )
}

fn decision_payload(
    store: &Store,
    question: &str,
    intent: QaIntent,
    target_date: Option<&str>,
) -> Result<Value, ApiError> {
    let day = evaluate_day(store, target_date)?;
    let decision = day.decision;
    let (answer, citations) = match intent {
        QaIntent::Decision => (decision_answer(&decision), decision_citations(&decision)),
        QaIntent::Veto => (veto_answer(&decision), veto_citations(&decision)),
        QaIntent::Gaps => (gaps_answer(&decision), gaps_citations(&decision)),
        QaIntent::Gates => (gates_answer(&decision), gates_citations(&decision)),
        QaIntent::Rule | QaIntent::Unsupported => return Ok(unsupported_payload(question)),
    };
    Ok(base_payload(
        question,
        intent,
        answer,
        citations,
        Some(decision.trade_date.clone()),
        Vec::new(),
        Some(decision.decision_digest),
    ))
}

fn rule_state_line(decision: &RuleDecision, rule_id: &str) -> Option<(String, Vec<String>)> {
    if let Some(gate) = decision.gates.iter().find(|gate| gate.rule_id == rule_id) {
        return Some((
            format!(
                "该日状态：硬门 {}（{}）。",
                gate_status_label(&gate.status),
                gate.reason
            ),
            vec![format!("rule:{rule_id}"), format!("gate:{rule_id}")],
        ));
    }
    if let Some(skipped) = decision
        .skipped
        .iter()
        .find(|skipped| skipped.rule_id == rule_id)
    {
        return Some((
            format!("该日跳过：{}（{}）。", skipped.code, skipped.detail),
            vec![format!("rule:{rule_id}"), format!("skipped:{rule_id}")],
        ));
    }
    if let Some(hint) = decision.hints.iter().find(|hint| hint.rule_id == rule_id) {
        return Some((
            format!("该日描述提示：{}（{}）。", hint.status, hint.note),
            vec![format!("rule:{rule_id}"), format!("hint:{rule_id}")],
        ));
    }
    if let Some(evidence) = decision
        .evidence
        .iter()
        .find(|item| item.rule_id == rule_id)
    {
        return Some((
            format!("该日证据：{} — {}。", evidence.title, evidence.summary),
            vec![format!("rule:{rule_id}")],
        ));
    }
    None
}

fn rule_payload(
    store: &Store,
    question: &str,
    parsed: &ParsedQuestion,
    catalog: &Value,
    target_date: Option<&str>,
) -> Result<Value, ApiError> {
    let (decision, state_note) = match evaluate_day(store, target_date) {
        Ok(day) => (Some(day.decision), None),
        Err(error) => (
            None,
            Some(format!(
                "未读取到决策状态（{}）；以下仅返回规则目录定义。",
                error.message()
            )),
        ),
    };
    let rules = catalog.get("rules").and_then(Value::as_array);
    let mut lines = Vec::new();
    let mut citations = Vec::new();
    for rule_id in &parsed.rule_ids {
        let entry = rules.and_then(|items| {
            items
                .iter()
                .find(|item| item.get("rule_id").and_then(Value::as_str) == Some(rule_id.as_str()))
        });
        if let Some(entry) = entry {
            let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or("—");
            lines.push(format!(
                "{} {}（{} / {}）：{} 缺失行为：{}。",
                rule_id,
                field("name"),
                field("layer"),
                field("status"),
                field("summary"),
                field("missing_behavior"),
            ));
        } else {
            lines.push(format!("未找到规则 {rule_id} 的目录条目。"));
        }
        push_citation(&mut citations, format!("rule:{rule_id}"));
        if let Some(decision) = &decision {
            if let Some((line, state_citations)) = rule_state_line(decision, rule_id) {
                lines.push(line);
                for citation in state_citations {
                    push_citation(&mut citations, citation);
                }
            } else {
                lines.push("该日决策中没有该规则的状态记录。".to_owned());
            }
        }
    }
    if let Some(note) = state_note {
        lines.push(note);
    }
    Ok(base_payload(
        question,
        QaIntent::Rule,
        lines.join("\n"),
        citations,
        decision.as_ref().map(|item| item.trade_date.clone()),
        parsed.rule_ids.clone(),
        decision.map(|item| item.decision_digest),
    ))
}

/// Answer a constrained question with read-only access to stored facts.
pub(crate) fn ask(
    store: &Store,
    raw_question: &str,
    default_date: Option<&str>,
) -> Result<Value, ApiError> {
    let question = raw_question.trim();
    let default_date = default_date
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(valid_date)
        .transpose()?;
    let catalog = rules_payload();
    let parsed = parse_question(question, &catalog)?;
    let target_date = parsed.date.as_deref().or(default_date.as_deref());
    match parsed.intent {
        QaIntent::Unsupported => Ok(unsupported_payload(question)),
        QaIntent::Rule => rule_payload(store, question, &parsed, &catalog, target_date),
        intent => decision_payload(store, question, intent, target_date),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn extracts_dates_from_mixed_chinese_text() {
        assert_eq!(
            extract_date_token("2026-04-02 的决策是什么？"),
            Some("2026-04-02".to_owned())
        );
        assert_eq!(extract_date_token("今天决策是什么？"), None);
        assert_eq!(extract_date_token("2026-4-2 决策"), None);
    }

    #[test]
    fn parses_fixed_intents_and_rule_ids() {
        let catalog = rules_payload();
        let decision = parse_question("2026-04-02 的决策结论是什么？", &catalog).unwrap();
        assert_eq!(decision.intent, QaIntent::Decision);
        assert_eq!(decision.date.as_deref(), Some("2026-04-02"));

        let veto = parse_question("为什么被否决？", &catalog).unwrap();
        assert_eq!(veto.intent, QaIntent::Veto);

        let gaps = parse_question("有哪些证据缺口？", &catalog).unwrap();
        assert_eq!(gaps.intent, QaIntent::Gaps);

        let gates = parse_question("硬门状态如何？", &catalog).unwrap();
        assert_eq!(gates.intent, QaIntent::Gates);

        let rule = parse_question("R-E-04 和 H-HEAT-01 是什么？", &catalog).unwrap();
        assert_eq!(rule.intent, QaIntent::Rule);
        assert_eq!(rule.rule_ids, vec!["R-E-04", "H-HEAT-01"]);

        let unsupported = parse_question("帮我写一首诗", &catalog).unwrap();
        assert_eq!(unsupported.intent, QaIntent::Unsupported);
    }

    #[test]
    fn rejects_empty_oversized_or_invalid_date_questions() {
        let catalog = rules_payload();
        assert!(parse_question("   ", &catalog).is_err());
        let long = "决".repeat(QUESTION_MAX_CHARS + 1);
        assert!(parse_question(&long, &catalog).is_err());
        assert!(parse_question("2026-13-40 的决策", &catalog).is_err());
    }
}
