//! Read-only workbench readiness gates.
//!
//! G1–G5 describe what the local data and decision chain can honestly support
//! right now. Every gate is derived from stored state and existing read-only
//! evaluators; this endpoint never writes, never calls the network, and never
//! upgrades a partial input into a ready gate.

use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::Store;
use serde_json::{json, Value};

use crate::api_decision::{evaluate_day, store_error};
use crate::api_monitor::{dataset_payload, expectation_for};
use crate::clock::{format_iso_utc, now_epoch};
use crate::decision::{INDEX_CODE, RULE_VERSION};
use crate::server::{ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/workbench/gates", get(gates))
}

async fn gates(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || gates_payload(&store)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

fn action(label: &str, route: &str) -> Value {
    json!({ "label": label, "route": route })
}

#[allow(clippy::too_many_arguments)]
fn gate(
    id: &str,
    name: &str,
    status: &str,
    readiness: impl Into<String>,
    gap: Option<String>,
    missing: Vec<String>,
    upstream: &[&str],
    action_value: Option<Value>,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "status": status,
        "readiness": readiness.into(),
        "gap": gap,
        "missing": missing,
        "upstream": upstream,
        "action": action_value,
    })
}

fn gated_gate(id: &str, name: &str, upstream: &[&str], readiness: &str, gap: String) -> Value {
    gate(
        id,
        name,
        "gated",
        readiness,
        Some(gap),
        upstream.iter().map(|item| (*item).to_owned()).collect(),
        upstream,
        None,
    )
}

fn g1_payload(store: &Store, now: i64) -> Result<(Value, &'static str, String), ApiError> {
    if store.probe_writable().is_err() {
        let gap = "数据库当前不可写，采集结果无法落库".to_owned();
        return Ok((
            gate(
                "G1",
                "数据就绪",
                "blocked",
                "数据库不可写",
                Some(gap.clone()),
                vec!["db_writable".to_owned()],
                &[],
                Some(action("检查设置", "/settings")),
            ),
            "blocked",
            gap,
        ));
    }
    let states = store.list_dataset_states().map_err(store_error)?;
    let expectations = store.list_dataset_expectations().map_err(store_error)?;
    let mut fresh = 0usize;
    let mut stale = 0usize;
    let mut dead = 0usize;
    let mut unknown = 0usize;
    for state in &states {
        let expectation = expectation_for(&expectations, &state.dataset);
        let payload = dataset_payload(state, expectation, now);
        match payload["health"].as_str() {
            Some("fresh") => fresh += 1,
            Some("stale") => stale += 1,
            Some("dead") => dead += 1,
            _ => unknown += 1,
        }
    }
    let total = states.len();
    let readiness = if total == 0 {
        "暂无数据集健康记录".to_owned()
    } else {
        format!("{fresh}/{total} 数据集正常")
    };
    if total == 0 {
        let gap = "还没有登记数据集健康记录，先在采集页运行或配置采集".to_owned();
        return Ok((
            gate(
                "G1",
                "数据就绪",
                "unknown",
                readiness,
                Some(gap.clone()),
                vec!["dataset_health".to_owned()],
                &[],
                Some(action("去采集", "/collect")),
            ),
            "unknown",
            gap,
        ));
    }
    if dead > 0 {
        let gap = format!("{dead} 个数据集连续失败，先处理采集故障");
        return Ok((
            gate(
                "G1",
                "数据就绪",
                "blocked",
                readiness,
                Some(gap.clone()),
                vec!["dead_datasets".to_owned()],
                &[],
                Some(action("查看采集", "/collect")),
            ),
            "blocked",
            gap,
        ));
    }
    if stale > 0 || unknown > 0 {
        let mut parts = Vec::new();
        if stale > 0 {
            parts.push(format!("{stale} 个陈旧"));
        }
        if unknown > 0 {
            parts.push(format!("{unknown} 个尚未采集"));
        }
        let gap = format!("{}；陈旧或未采集的数据不能当作已就绪", parts.join("，"));
        return Ok((
            gate(
                "G1",
                "数据就绪",
                "partial",
                readiness,
                Some(gap.clone()),
                ["stale_datasets", "unknown_datasets"]
                    .into_iter()
                    .filter(|item| match *item {
                        "stale_datasets" => stale > 0,
                        _ => unknown > 0,
                    })
                    .map(str::to_owned)
                    .collect(),
                &[],
                Some(action("查看采集", "/collect")),
            ),
            "partial",
            gap,
        ));
    }
    Ok((
        gate(
            "G1",
            "数据就绪",
            "ready",
            readiness,
            None,
            Vec::new(),
            &[],
            Some(action("查看数据", "/data")),
        ),
        "ready",
        String::new(),
    ))
}

fn g2_payload(
    store: &Store,
    g1_status: &str,
    g1_gap: &str,
) -> Result<(Value, &'static str, Option<String>), ApiError> {
    let facts = store
        .list_market_daily_facts(None, None)
        .map_err(store_error)?;
    let bars = store
        .list_index_daily_bars(INDEX_CODE)
        .map_err(store_error)?;
    let layer_dates = store
        .list_layer_fact_dates(None, None)
        .map_err(store_error)?;
    let latest = facts.last();
    let latest_date = latest.map(|row| row.trade_date.clone());
    let core_missing: Vec<String> = latest
        .map(|row| {
            row.missing_core_fields()
                .into_iter()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let readiness = format!(
        "T1 {} 条 · 指数 {} 条 · 分层 {} 日",
        facts.len(),
        bars.len(),
        layer_dates.len()
    );
    if g1_status != "ready" {
        let gap = if g1_gap.is_empty() {
            "等待 G1 数据就绪".to_owned()
        } else {
            format!("等待 G1 数据就绪：{g1_gap}")
        };
        let value = gated_gate("G2", "事实对齐", &["G1"], &readiness, gap);
        return Ok((value, "gated", latest_date));
    }
    if latest.is_none() {
        let value = gate(
            "G2",
            "事实对齐",
            "blocked",
            readiness,
            Some("尚无 T1 市场日事实，收盘汇总或本地导入后才可决策".to_owned()),
            vec!["market_daily_fact".to_owned()],
            &["G1"],
            Some(action("去补事实", "/decision?tab=data")),
        );
        return Ok((value, "blocked", latest_date));
    }
    if !core_missing.is_empty() {
        let preview = core_missing.join(" / ");
        let value = gate(
            "G2",
            "事实对齐",
            "blocked",
            readiness,
            Some(format!("最新 T1 事实缺核心字段：{preview}")),
            core_missing,
            &["G1"],
            Some(action("去补事实", "/decision?tab=data")),
        );
        return Ok((value, "blocked", latest_date));
    }
    let mut missing = Vec::new();
    let mut gaps = Vec::new();
    if bars.is_empty() {
        missing.push("index_daily_bars".to_owned());
        gaps.push("上证指数日线缺失，指数相关硬门会标记跳过");
    }
    if layer_dates.is_empty() {
        missing.push("layer_facts".to_owned());
        gaps.push("T2–T4 分层事实尚未导入，诊断规则只能标记 UNKNOWN");
    }
    if !gaps.is_empty() {
        let value = gate(
            "G2",
            "事实对齐",
            "partial",
            readiness,
            Some(gaps.join("；")),
            missing,
            &["G1"],
            Some(action("补事实", "/decision?tab=data")),
        );
        return Ok((value, "partial", latest_date));
    }
    let value = gate(
        "G2",
        "事实对齐",
        "ready",
        readiness,
        None,
        Vec::new(),
        &["G1"],
        Some(action("查看决策", "/decision")),
    );
    Ok((value, "ready", latest_date))
}

fn g3_payload(
    store: &Store,
    g2_status: &str,
    g2_gap: &str,
    latest_date: Option<String>,
) -> Result<(Value, &'static str, Option<String>), ApiError> {
    if g2_status == "gated" || g2_status == "blocked" {
        let gap = if g2_gap.is_empty() {
            "等待 G2 事实对齐".to_owned()
        } else {
            format!("等待 G2 事实对齐：{g2_gap}")
        };
        return Ok((
            gated_gate("G3", "规则判定", &["G2"], "尚未计算", gap),
            "gated",
            latest_date,
        ));
    }
    match evaluate_day(store, None) {
        Ok(day) => {
            let decision = &day.decision;
            let decision_date = Some(decision.trade_date.clone());
            let readiness = format!(
                "{} · {} · {}",
                decision.trade_date, decision.phase.label, decision.direction.label
            );
            let mut missing = Vec::new();
            let mut gaps = Vec::new();
            if decision.data_status != "complete" {
                missing.extend(decision.missing_fields.iter().cloned());
                gaps.push(format!(
                    "T1 事实不完整，规则判定为 {}",
                    decision.data_status
                ));
            }
            if !day.index_available() {
                missing.push("index_daily_bars".to_owned());
                gaps.push("指数上下文缺失，相关硬门为 skipped".to_owned());
            }
            let status = if decision.data_status == "complete" && day.index_available() {
                "ready"
            } else {
                "partial"
            };
            let gap = if gaps.is_empty() {
                None
            } else {
                Some(gaps.join("；"))
            };
            Ok((
                gate(
                    "G3",
                    "规则判定",
                    status,
                    readiness,
                    gap,
                    missing,
                    &["G2"],
                    Some(action("查看今日规则", "/decision")),
                ),
                status,
                decision_date,
            ))
        }
        Err(error) => Ok((
            gate(
                "G3",
                "规则判定",
                "blocked",
                "规则计算失败",
                Some(error.message().to_owned()),
                vec!["decision".to_owned()],
                &["G2"],
                Some(action("查看决策台", "/decision")),
            ),
            "blocked",
            latest_date,
        )),
    }
}

fn g4_payload(
    store: &Store,
    g3_status: &str,
    decision_date: Option<&str>,
) -> Result<Value, ApiError> {
    if g3_status == "gated" || g3_status == "blocked" {
        return Ok(gated_gate(
            "G4",
            "解释与复核",
            &["G3"],
            "尚未生成",
            "等待 G3 规则判定就绪".to_owned(),
        ));
    }
    let runs = store
        .list_research_runs(decision_date, 50)
        .map_err(|error| ApiError::internal(format!("读取研判记录失败：{error}")))?;
    let succeeded = runs.iter().filter(|run| run.status == "succeeded").count();
    let failed = runs.iter().filter(|run| run.status == "failed").count();
    let readiness = if runs.is_empty() {
        "当前交易日尚无研判".to_owned()
    } else {
        format!("{} 份研判 · {} 份成功", runs.len(), succeeded)
    };
    if succeeded > 0 {
        return Ok(gate(
            "G4",
            "解释与复核",
            "ready",
            readiness,
            None,
            Vec::new(),
            &["G3"],
            Some(action("查看研判", "/decision?tab=research")),
        ));
    }
    let gaps = if failed > 0 {
        format!("当前交易日有 {failed} 份研判失败，可查看错误后重试")
    } else {
        "当前交易日尚无研判报告；P1 解释为可选手动触发，不影响 P0 规则判定".to_owned()
    };
    Ok(gate(
        "G4",
        "解释与复核",
        "partial",
        readiness,
        Some(gaps),
        vec!["research_run".to_owned()],
        &["G3"],
        Some(action("去研判", "/decision?tab=research")),
    ))
}

fn g5_payload(store: &Store, g3_status: &str) -> Result<Value, ApiError> {
    if g3_status == "gated" || g3_status == "blocked" {
        return Ok(gated_gate(
            "G5",
            "复盘与留痕",
            &["G3"],
            "尚无留痕",
            "等待 G3 规则判定就绪".to_owned(),
        ));
    }
    let replays = store
        .list_decision_replays(50)
        .map_err(|error| ApiError::internal(format!("读取回放记录失败：{error}")))?;
    let briefs = store
        .list_decision_briefs(None, 50)
        .map_err(|error| ApiError::internal(format!("读取简报记录失败：{error}")))?;
    let readiness = format!("回放 {} · 简报 {}", replays.len(), briefs.len());
    if replays.is_empty() && briefs.is_empty() {
        return Ok(gate(
            "G5",
            "复盘与留痕",
            "partial",
            readiness,
            Some("尚无回放或简报留痕；可在决策台历史/研判页手动生成".to_owned()),
            vec!["replay".to_owned(), "brief".to_owned()],
            &["G3"],
            Some(action("查看历史", "/decision?tab=history")),
        ));
    }
    Ok(gate(
        "G5",
        "复盘与留痕",
        "ready",
        readiness,
        None,
        Vec::new(),
        &["G3"],
        Some(action("查看历史", "/decision?tab=history")),
    ))
}

pub(crate) fn gates_payload(store: &Store) -> Result<Value, ApiError> {
    let now = now_epoch();
    let (g1, g1_status, g1_gap) = g1_payload(store, now)?;
    let (g2, g2_status, latest_date) = g2_payload(store, g1_status, &g1_gap)?;
    // G3's gated reason mirrors exactly what G2 shows to the operator.
    let g2_gap = g2["gap"].as_str().unwrap_or_default();
    let (g3, g3_status, decision_date) = g3_payload(store, g2_status, g2_gap, latest_date.clone())?;
    let g4 = g4_payload(store, g3_status, decision_date.as_deref())?;
    let g5 = g5_payload(store, g3_status)?;
    Ok(json!({
        "source": "local",
        "generated_at": format_iso_utc(now),
        "trade_date": latest_date,
        "rule_version": RULE_VERSION,
        "gates": [g1, g2, g3, g4, g5],
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx_store::{DatasetState, MarketDailyFact, ThemeDailyFact};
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

    fn fresh_state(dataset: &str) -> DatasetState {
        let now = format_iso_utc(now_epoch());
        DatasetState {
            dataset: dataset.to_owned(),
            scope_key: "default".to_owned(),
            watermark: Some(now.clone()),
            last_full_at: Some(now.clone()),
            last_attempt_at: Some(now),
            status: "success".to_owned(),
            ..DatasetState::default()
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
    async fn empty_store_gates_are_honest_and_downstream_is_gated() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(store.clone());
        let (status, body) = call(state, "/api/workbench/gates").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "local");
        let gates = body["gates"].as_array().unwrap();
        assert_eq!(gates.len(), 5);
        assert_eq!(gates[0]["id"], "G1");
        assert_eq!(gates[0]["status"], "unknown");
        assert_eq!(gates[1]["id"], "G2");
        assert_eq!(gates[1]["status"], "gated");
        assert_eq!(gates[2]["id"], "G3");
        assert_eq!(gates[2]["status"], "gated");
        assert_eq!(gates[3]["id"], "G4");
        assert_eq!(gates[3]["status"], "gated");
        assert_eq!(gates[4]["id"], "G5");
        assert_eq!(gates[4]["status"], "gated");
        assert!(gates[1]["gap"].as_str().unwrap().contains("G1"));
        assert_eq!(gates[3]["action"], Value::Null);
        assert!(store.recent_audit(10).unwrap().is_empty());
    }

    #[tokio::test]
    async fn ready_data_chain_requires_index_and_layer_then_unlocks_g3() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_dataset_state(&fresh_state("kline.daily"))
            .unwrap();
        store
            .upsert_market_daily_fact(&fact("2026-04-01", 25))
            .unwrap();
        store
            .upsert_market_daily_fact(&fact("2026-04-02", 60))
            .unwrap();
        let state = crate::server::test_console_state(store.clone());

        let (status, body) = call(state.clone(), "/api/workbench/gates").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let gates = body["gates"].as_array().unwrap();
        assert_eq!(gates[0]["status"], "ready");
        assert_eq!(gates[1]["status"], "partial");
        assert_eq!(
            gates[1]["missing"],
            json!(["index_daily_bars", "layer_facts"])
        );
        assert_eq!(gates[2]["status"], "partial");
        assert_eq!(gates[2]["readiness"], "2026-04-02 · 修复 · 赚钱");
        assert_eq!(gates[3]["status"], "partial");
        assert_eq!(gates[4]["status"], "partial");

        store
            .upsert_kline(
                INDEX_CODE,
                "index",
                "day",
                "none",
                "2026-04-02",
                Some(3300.0),
                Some(3350.0),
                Some(3280.0),
                Some(3320.0),
                None,
                None,
                None,
            )
            .unwrap();
        store
            .upsert_theme_daily_fact(&ThemeDailyFact {
                trade_date: "2026-04-02".to_owned(),
                theme_code: "T001".to_owned(),
                theme_name: "算力".to_owned(),
                member_count: Some(30),
                limit_up_count: Some(6),
                lianban_count: Some(2),
                highest_ladder_level: Some(4),
                total_seal_amount: Some(1_000_000_000.0),
                turnover_wan_yi: Some(0.2),
                limit_up_reason: None,
                data_version: "v-test".to_owned(),
                source_run_ids: None,
                available_at: "2026-04-02T07:00:00.000Z".to_owned(),
                captured_at: "2026-04-02T07:01:00.000Z".to_owned(),
            })
            .unwrap();
        let (status, after) = call(state, "/api/workbench/gates").await;
        assert_eq!(status, StatusCode::OK, "{after}");
        assert_eq!(after["rule_version"], RULE_VERSION);
        let gates = after["gates"].as_array().unwrap();
        assert_eq!(gates[0]["status"], "ready");
        assert_eq!(gates[1]["status"], "ready");
        assert_eq!(gates[2]["status"], "ready");
        assert_eq!(gates[3]["status"], "partial");
        assert_eq!(gates[4]["status"], "partial");
    }
}
