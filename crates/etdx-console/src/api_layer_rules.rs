//! Read-only API for the formal v1 diagnostic T2–T4 layer rules.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::{
    MarketDailyFact, NewHighLeaderDailyFact, StockLimitDailyFact, Store, ThemeDailyFact,
};
use serde::Deserialize;
use serde_json::json;

use crate::api_decision::{store_error, valid_date};
use crate::clock::parse_iso_utc;
use crate::decision::{self, IndexBar, RuleParams, INDEX_CODE};
use crate::layer_rules::{
    evaluate_layer_rules, LayerRuleParams, MarketContext, LAYER_PARAM_VERSION, LAYER_RULE_VERSION,
};
use crate::server::{ApiError, ConsoleState};

pub const LAYER_RULES_DISCLAIMER: &str = "T2–T4 规则 v1 为正式诊断层：仅展示确定性观察、判定与缺失输入，不参与 P0 动作许可、不改门控/参数、不调用外部模型、不下单；标记 UNKNOWN/disabled/not_enabled 或缺输入的项不代表通过。";

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/decision/layers/rules", get(evaluate))
}

#[derive(Debug, Deserialize)]
struct RuleQuery {
    date: Option<String>,
}

fn cutoff_epoch(date: &str) -> i64 {
    parse_iso_utc(&format!("{date}T07:00:00Z")).unwrap_or(i64::MAX)
}

fn available_by_cutoff(value: &str, cutoff: i64) -> bool {
    parse_iso_utc(value).is_some_and(|epoch| epoch <= cutoff)
}

fn market_context(
    store: &Store,
    date: &str,
    cutoff: i64,
) -> Result<(MarketContext, bool), ApiError> {
    let facts = store
        .list_market_daily_facts(None, Some(date))
        .map_err(store_error)?;
    let visible: Vec<MarketDailyFact> = facts
        .into_iter()
        .filter(|row| available_by_cutoff(&row.available_at, cutoff))
        .collect();
    let target = visible
        .iter()
        .find(|row| row.trade_date == date && row.turnover_wan_yi.is_some());
    let previous = visible
        .iter()
        .rev()
        .find(|row| row.trade_date.as_str() < date && row.turnover_wan_yi.is_some());
    let market = MarketContext {
        turnover_wan_yi: target.and_then(|row| row.turnover_wan_yi),
        previous_turnover_wan_yi: previous.and_then(|row| row.turnover_wan_yi),
        retreat: None,
    };
    let has_t1 = !visible.is_empty();
    if !has_t1 {
        return Ok((market, false));
    }
    let bars: Vec<IndexBar> = store
        .list_index_daily_bars(INDEX_CODE)
        .map_err(store_error)?
        .into_iter()
        .filter(|row| row.trade_date.as_str() <= date)
        .map(|row| IndexBar::from_kline(&row))
        .collect();
    let retreat = decision::evaluate_series(&visible, &bars, &RuleParams::default())
        .ok()
        .and_then(|rows| rows.last().cloned())
        .map(|row| row.phase.code == "EBB");
    Ok((MarketContext { retreat, ..market }, true))
}

struct LoadedLayer {
    themes: Vec<ThemeDailyFact>,
    stock_limits: Vec<StockLimitDailyFact>,
    new_high_leaders: Vec<NewHighLeaderDailyFact>,
    market: MarketContext,
    counts: (usize, usize, usize),
    has_market: bool,
}

fn load_layer(store: &Store, date: &str) -> Result<LoadedLayer, ApiError> {
    let cutoff = cutoff_epoch(date);
    let themes = store
        .list_theme_daily_facts_range(None, Some(date))
        .map_err(store_error)?;
    let stock_limits = store
        .list_stock_limit_daily_facts_range(None, Some(date))
        .map_err(store_error)?;
    let new_high_leaders = store
        .list_new_high_leader_daily_facts_range(None, Some(date))
        .map_err(store_error)?;
    let theme_count = themes
        .iter()
        .filter(|row| available_by_cutoff(&row.available_at, cutoff))
        .count();
    let stock_count = stock_limits
        .iter()
        .filter(|row| available_by_cutoff(&row.available_at, cutoff))
        .count();
    let leader_count = new_high_leaders
        .iter()
        .filter(|row| available_by_cutoff(&row.available_at, cutoff))
        .count();
    let (market, has_market) = market_context(store, date, cutoff)?;
    Ok(LoadedLayer {
        themes,
        stock_limits,
        new_high_leaders,
        market,
        counts: (theme_count, stock_count, leader_count),
        has_market,
    })
}

async fn evaluate(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<RuleQuery>,
) -> Response {
    let requested = match query.date.as_deref() {
        Some(raw) => match valid_date(raw) {
            Ok(date) => Some(date),
            Err(error) => return error.into_response(),
        },
        None => None,
    };
    let store = state.store_handle();
    let store_for_date = Arc::clone(&store);
    let date = match requested {
        Some(date) => date,
        None => {
            let latest = tokio::task::spawn_blocking(move || {
                store_for_date.latest_layer_fact_date().map_err(store_error)
            })
            .await;
            match latest {
                Ok(Ok(Some(date))) => date,
                Ok(Ok(None)) => {
                    return ApiError::new(
                        axum::http::StatusCode::NOT_FOUND,
                        "layer_facts_no_data",
                        "尚无 T2–T4 分层事实",
                    )
                    .with_hint("请先在数据页导入或写入 T2–T4 事实，再查看规则诊断")
                    .into_response();
                }
                Ok(Err(error)) => return error.into_response(),
                Err(error) => {
                    return ApiError::internal(format!("读取分层事实日期失败: {error}"))
                        .into_response();
                }
            }
        }
    };
    let date_for_task = date.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ApiError> {
        let loaded = load_layer(&store, &date_for_task)?;
        let params = LayerRuleParams::default();
        let rules = evaluate_layer_rules(
            &date_for_task,
            &loaded.themes,
            &loaded.stock_limits,
            &loaded.new_high_leaders,
            &loaded.market,
            &params,
        );
        let mut missing_inputs = BTreeSet::new();
        for rule in &rules {
            for input in &rule.missing_inputs {
                missing_inputs.insert(input.clone());
            }
        }
        Ok(json!({
            "source": "local",
            "trade_date": date_for_task,
            "rule_version": LAYER_RULE_VERSION,
            "param_version": LAYER_PARAM_VERSION,
            "diagnostic_only": true,
            "policy": {
                "diagnostic_only": true,
                "affects_rules": false,
                "affects_gates": false,
                "external_model": false,
                "orders": false,
            },
            "inputs": {
                "themes": loaded.counts.0,
                "stock_limits": loaded.counts.1,
                "new_high_leaders": loaded.counts.2,
                "market_context_available": loaded.has_market,
            },
            "rules": rules,
            "missing_inputs": missing_inputs.into_iter().collect::<Vec<_>>(),
            "disclaimer": LAYER_RULES_DISCLAIMER,
        }))
    })
    .await;
    match result {
        Ok(Ok(payload)) => Json(payload).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(error) => ApiError::internal(format!("分层规则评估失败: {error}")).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use etdx_store::{
        MarketDailyFact, NewHighLeaderDailyFact, StockLimitDailyFact, ThemeDailyFact,
    };
    use tower::ServiceExt;

    use super::*;

    fn theme(date: &str, code: &str, limit_up: i64, turnover: f64) -> ThemeDailyFact {
        ThemeDailyFact {
            trade_date: date.to_owned(),
            theme_code: code.to_owned(),
            theme_name: format!("题材{code}"),
            member_count: Some(10),
            limit_up_count: Some(limit_up),
            lianban_count: Some(2),
            highest_ladder_level: Some(3),
            total_seal_amount: Some(1_000_000.0),
            turnover_wan_yi: Some(turnover),
            limit_up_reason: None,
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn stock(date: &str, code: &str, theme: &str, ladder: i64) -> StockLimitDailyFact {
        StockLimitDailyFact {
            trade_date: date.to_owned(),
            code: code.to_owned(),
            theme_code: Some(theme.to_owned()),
            limit_status: "sealed".to_owned(),
            limit_streak: Some(ladder),
            ladder_level: Some(ladder),
            limit_up_count: Some(1),
            seal_amount: Some(1_000_000.0),
            seal_to_float: Some(1.0),
            year_limit_up_days: Some(3),
            alignment: Some("same_day".to_owned()),
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn leader(date: &str, code: &str, name: &str, members: i64) -> NewHighLeaderDailyFact {
        NewHighLeaderDailyFact {
            trade_date: date.to_owned(),
            board_code: code.to_owned(),
            board_name: name.to_owned(),
            new_high_member_count: Some(members),
            turnover_wan_yi: Some(0.2),
            leader_code: Some("sh600001".to_owned()),
            leader_name: Some("示例股".to_owned()),
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn market(date: &str, turnover: f64) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
            up_count: Some(1000),
            down_count: Some(3000),
            limit_up_count: Some(20),
            limit_down_count: Some(5),
            broken_count: Some(10),
            broken_rate: Some(30.0),
            promotion_1to2: Some(0.2),
            promotion_2to3: Some(0.3),
            prev_limit_premium: Some(1.0),
            prev_lianban_premium: Some(2.0),
            max_ladder_height: Some(4),
            big_loss_count: Some(2),
            heat_synthetic: Some(40.0),
            turnover_wan_yi: Some(turnover),
            index_pct: Some(-0.2),
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn state_with(store: Store) -> Arc<ConsoleState> {
        crate::server::test_console_state(Arc::new(store))
    }

    async fn get_rules(state: Arc<ConsoleState>, query: &str) -> (StatusCode, serde_json::Value) {
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/decision/layers/rules{query}"))
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn no_facts_returns_404_for_latest_and_400_for_invalid_date() {
        let state = state_with(Store::open_in_memory().unwrap());
        let (status, body) = get_rules(Arc::clone(&state), "").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "layer_facts_no_data");

        let (status, body) = get_rules(state, "?date=2026-02-30").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    #[tokio::test]
    async fn evaluates_diagnostic_rules_from_imported_facts_without_writes() {
        let store = Store::open_in_memory().unwrap();
        for date in ["2026-04-01", "2026-04-02"] {
            store
                .upsert_theme_daily_fact(&theme(date, "T1", 2, 0.2))
                .unwrap();
            store
                .upsert_theme_daily_fact(&theme(date, "T2", 1, 0.1))
                .unwrap();
            store
                .upsert_new_high_leader_daily_fact(&leader(date, "BK1", "半导体", 8))
                .unwrap();
            store
                .upsert_new_high_leader_daily_fact(&leader(date, "BK2", "医药", 3))
                .unwrap();
            store.upsert_market_daily_fact(&market(date, 1.8)).unwrap();
        }
        store
            .upsert_theme_daily_fact(&theme("2026-04-02", "T1", 5, 0.4))
            .unwrap();
        store
            .upsert_stock_limit_daily_fact(&stock("2026-04-01", "sh600001", "T1", 1))
            .unwrap();
        store
            .upsert_stock_limit_daily_fact(&stock("2026-04-02", "sh600001", "T1", 2))
            .unwrap();
        let store = Arc::new(store);
        let state = crate::server::test_console_state(Arc::clone(&store));

        let (status, body) = get_rules(Arc::clone(&state), "?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "local");
        assert_eq!(body["trade_date"], "2026-04-02");
        assert_eq!(body["diagnostic_only"], true);
        assert_eq!(body["policy"]["affects_rules"], false);
        assert_eq!(body["policy"]["affects_gates"], false);
        assert_eq!(body["policy"]["external_model"], false);
        assert_eq!(body["policy"]["orders"], false);
        assert_eq!(body["rules"].as_array().unwrap().len(), 15);
        let rules = body["rules"].as_array().unwrap();
        let find = |id: &str| rules.iter().find(|rule| rule["rule_id"] == id).unwrap();
        assert_eq!(find("R-L-01")["output"]["primary"]["cluster"], "进攻");
        assert_eq!(find("R-L-02")["status"], "computed");
        assert_eq!(find("R-T-01")["status"], "computed");
        assert_eq!(find("R-S-02")["status"], "computed");
        assert_eq!(
            find("R-S-02")["output"]["themes"][0]["promotion_1to2"]["rate"],
            1.0
        );
        assert_eq!(find("R-T-03")["status"], "disabled");
        assert_eq!(find("R-S-03")["status"], "not_enabled");
        assert!(store.recent_audit(20).unwrap().is_empty());

        let (status, latest) = get_rules(state, "").await;
        assert_eq!(status, StatusCode::OK, "{latest}");
        assert_eq!(latest["trade_date"], "2026-04-02");
    }

    #[tokio::test]
    async fn available_at_cutoff_filters_unavailable_layer_rows() {
        let store = Store::open_in_memory().unwrap();
        let mut late = theme("2026-04-02", "T1", 5, 0.4);
        late.available_at = "2026-04-02T08:00:00Z".to_owned();
        store.upsert_theme_daily_fact(&late).unwrap();
        let state = state_with(store);

        let (status, body) = get_rules(state, "?date=2026-04-02").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["inputs"]["themes"], 0);
        let rules = body["rules"].as_array().unwrap();
        let r_t_01 = rules
            .iter()
            .find(|rule| rule["rule_id"] == "R-T-01")
            .unwrap();
        assert_eq!(r_t_01["status"], "unknown");
    }
}
