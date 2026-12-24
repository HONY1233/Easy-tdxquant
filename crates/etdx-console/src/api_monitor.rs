//! Read-only monitoring surface: dataset freshness, run detail, schedule.
//!
//! Everything here reads. Collection already records the facts; these three
//! endpoints exist because until now the only way to ask "is the data actually
//! updating?" was to open the SQLite file with another tool.
//!
//! The freshness model deliberately does **not** trust `status` alone.
//! `status='success'` says the last attempt succeeded, not that the data is
//! current: a daily task that has not run for three days still reads `success`.
//! Freshness therefore needs an anchor (watermark, then last success, then last
//! attempt) and an expectation (how long this dataset family is allowed to lag).

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use etdx_store::{DatasetExpectation, DatasetState, StoreError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::clock::{format_iso_utc, now_epoch, parse_iso_utc};
use crate::collect::Rpc;
use crate::schedule::{next_due, Schedule};
use crate::server::{ApiError, ConsoleState};

/// A run that failed across the whole market can have thousands of bad shards.
/// The detail view only needs enough of them to recognise the pattern.
const MAX_FAILED_SHARDS: usize = 50;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/datasets", get(list_datasets))
        .route("/api/datasets/{dataset}/coverage", get(dataset_coverage))
        .route("/api/runs/{id}", get(run_detail))
        .route("/api/schedule", get(list_schedule))
}

// —— /api/datasets ——

async fn list_datasets(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let measured = tokio::task::spawn_blocking(move || {
        Ok::<_, StoreError>((
            store.list_dataset_states()?,
            store.list_dataset_expectations()?,
        ))
    })
    .await;
    match measured {
        Ok(Ok((states, expectations))) => {
            let now = now_epoch();
            let items: Vec<Value> = states
                .iter()
                .map(|state| {
                    let expectation = expectation_for(&expectations, &state.dataset);
                    dataset_payload(state, expectation, now)
                })
                .collect();
            // The summary counts only rows that were actually measured; a
            // dataset with no history is reported `unknown` rather than being
            // quietly folded into `fresh`.
            let count = |health: &str| {
                items
                    .iter()
                    .filter(|item| item["health"].as_str() == Some(health))
                    .count()
            };
            Json(json!({
                "datasets": items,
                "summary": {
                    "total": items.len(),
                    "fresh": count("fresh"),
                    "stale": count("stale"),
                    "dead": count("dead"),
                    "unknown": count("unknown"),
                },
                "measured_at": format_iso_utc(now),
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Longest matching prefix wins; `default` is the floor.
///
/// The expectations table only ever holds a handful of rows, so a linear scan
/// sorted by prefix length is cheaper than any lookup structure.
pub(crate) fn expectation_for<'a>(
    expectations: &'a [DatasetExpectation],
    dataset: &str,
) -> Option<&'a DatasetExpectation> {
    expectations
        .iter()
        .find(|expectation| {
            expectation.dataset_prefix == "default"
                || dataset.starts_with(&expectation.dataset_prefix)
        })
        .or_else(|| expectations.last())
}

pub(crate) fn dataset_payload(
    state: &DatasetState,
    expectation: Option<&DatasetExpectation>,
    now: i64,
) -> Value {
    let last_success_at = state
        .last_full_at
        .clone()
        .or_else(|| state.last_incremental_at.clone());
    let anchor = state
        .watermark
        .as_deref()
        .and_then(parse_any)
        .or_else(|| last_success_at.as_deref().and_then(parse_iso_utc))
        .or_else(|| state.last_attempt_at.as_deref().and_then(parse_iso_utc));
    let lag_hours = anchor.map(|anchor| (now - anchor).max(0) as f64 / 3600.0);
    let (health, reason) = classify(state, expectation, lag_hours, last_success_at.as_deref());
    json!({
        "dataset": state.dataset,
        "scope_key": state.scope_key,
        "status": state.status,
        "watermark": state.watermark,
        "last_success_at": last_success_at,
        "last_attempt_at": state.last_attempt_at,
        "lag_hours": lag_hours.map(|hours| (hours * 10.0).round() / 10.0),
        "health": health,
        "reason": reason,
        "consecutive_failures": state.consecutive_failures,
        "last_error": state.last_error,
        "rows": state.rows,
        "expectation": expectation.map(|expectation| json!({
            "prefix": expectation.dataset_prefix,
            "max_lag_hours": expectation.max_lag_hours,
            "stale_lag_hours": expectation.stale_lag_hours,
        })),
    })
}

/// Three-way health classification plus the reason, because "dead" without a
/// reason sends the operator to the wrong place.
fn classify(
    state: &DatasetState,
    expectation: Option<&DatasetExpectation>,
    lag_hours: Option<f64>,
    last_success_at: Option<&str>,
) -> (&'static str, &'static str) {
    // A dataset that has never been attempted is not healthy, and it is not
    // dead either: nobody has tried yet. Folding it into `fresh` is what makes
    // a monitoring panel lie.
    if lag_hours.is_none() {
        return ("unknown", "never_attempted");
    }
    if state.consecutive_failures >= 3 {
        return ("dead", "consecutive_failures");
    }
    if last_success_at.is_none() && state.last_attempt_at.is_some() {
        return ("dead", "never_succeeded");
    }
    let Some(expectation) = expectation else {
        return ("unknown", "no_expectation");
    };
    let lag_hours = lag_hours.unwrap_or(f64::MAX);
    if lag_hours > expectation.stale_lag_hours as f64 {
        return ("dead", "lag_exceeded");
    }
    if lag_hours > expectation.max_lag_hours as f64 {
        return ("stale", "lag_exceeded");
    }
    ("fresh", "within_window")
}

/// `parse_iso_utc` requires a time part; watermarks are often a bare date.
fn parse_any(value: &str) -> Option<i64> {
    let value = value.trim();
    parse_iso_utc(value).or_else(|| parse_iso_utc(&format!("{value}T00:00:00Z")))
}

// —— /api/runs/{id} ——

#[derive(Debug, Deserialize)]
struct CoverageQuery {
    code: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

/// Compares stored dates with the exchange calendar.
///
/// Only datasets whose rows carry a day can be checked: K-line series (per
/// code) and news (global). Anything else returns `unsupported` instead of
/// inventing a denominator from row counts.
async fn dataset_coverage(
    State(state): State<Arc<ConsoleState>>,
    Path(dataset): Path<String>,
    Query(query): Query<CoverageQuery>,
) -> Response {
    let Some(from) = query.from.filter(|value| value.len() == 10) else {
        return ApiError::bad_request("from must be YYYY-MM-DD").into_response();
    };
    let Some(to) = query.to.filter(|value| value.len() == 10) else {
        return ApiError::bad_request("to must be YYYY-MM-DD").into_response();
    };
    if from > to {
        return ApiError::bad_request("from must not be after to").into_response();
    }

    let code = query.code.clone();
    let store = state.store_handle();
    let dataset_key = dataset.clone();
    let from_key = from.clone();
    let to_key = to.clone();
    let code_key = code.clone();
    let kind = if dataset_key.starts_with("kline") || dataset_key.contains("bar") {
        let Some(code) = code_key.clone() else {
            return ApiError::bad_request("code is required for K-line coverage").into_response();
        };
        match tokio::task::spawn_blocking(move || {
            store.distinct_kline_dates(&code, &from_key, &to_key)
        })
        .await
        {
            Ok(Ok(dates)) => ("kline", dates),
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        }
    } else if dataset_key.starts_with("news") {
        match tokio::task::spawn_blocking(move || store.distinct_news_dates(&from_key, &to_key))
            .await
        {
            Ok(Ok(dates)) => ("news", dates),
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        }
    } else {
        return ApiError::bad_request(format!(
            "coverage is only defined for kline* and news* datasets, not {dataset_key}"
        ))
        .into_response();
    };

    let expected = state
        .rpc()
        .call(
            "workdays.range",
            json!({ "start": from.clone(), "end": to.clone() }),
        )
        .await;
    let expected = match expected {
        Ok(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect::<Vec<_>>(),
        Ok(other) => {
            return ApiError::internal(format!("workdays.range returned {other}")).into_response();
        }
        Err(error) => {
            return ApiError::internal(format!("workdays.range failed: {error}")).into_response();
        }
    };

    let present: HashSet<String> = kind.1.into_iter().collect();
    let missing = expected
        .iter()
        .filter(|day| !present.contains(*day))
        .cloned()
        .collect::<Vec<_>>();
    Json(json!({
        "dataset": dataset,
        "code": code,
        "from": from,
        "to": to,
        "calendar": "workdays",
        "expected": expected.len(),
        "present": expected.len().saturating_sub(missing.len()),
        "missing": missing,
        "missing_count": missing.len(),
    }))
    .into_response()
}

async fn run_detail(State(state): State<Arc<ConsoleState>>, Path(run_id): Path<i64>) -> Response {
    let store = state.store_handle();
    let measured = tokio::task::spawn_blocking(move || {
        let run = store.get_run(run_id)?;
        let checkpoints = store.list_checkpoints(run_id)?;
        Ok::<_, StoreError>((run, checkpoints))
    })
    .await;
    let (run, checkpoints) = match measured {
        Ok(Ok(values)) => values,
        Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let Some(run) = run else {
        return ApiError::new(
            StatusCode::NOT_FOUND,
            "run_not_found",
            format!("run {run_id} does not exist"),
        )
        .into_response();
    };

    let mut success = 0_usize;
    let mut failed = 0_usize;
    let mut pending = 0_usize;
    let mut running = 0_usize;
    let mut failed_shards: Vec<Value> = Vec::new();
    for checkpoint in &checkpoints {
        match checkpoint.status.as_str() {
            // Collection writes `success` (`done` appears only in store tests
            // and legacy rows); both count as a finished shard.
            "success" | "done" => success += 1,
            "failed" => {
                failed += 1;
                if failed_shards.len() < MAX_FAILED_SHARDS {
                    failed_shards.push(json!({
                        "shard_key": checkpoint.shard_key,
                        // The cursor carries `{"error": ...}` for failed
                        // shards; passing it through is what makes the detail
                        // view actionable instead of just red.
                        "error": checkpoint.cursor.get("error"),
                        "rows": checkpoint.rows,
                        "updated_at": checkpoint.updated_at,
                    }));
                }
            }
            "running" => running += 1,
            _ => pending += 1,
        }
    }

    Json(json!({
        "run": run,
        "shards": {
            "success": success,
            "failed": failed,
            "pending": pending,
            "running": running,
            "recorded": checkpoints.len(),
        },
        "failed_shards": failed_shards,
        "failed_shards_truncated": failed > MAX_FAILED_SHARDS,
    }))
    .into_response()
}

// —— /api/schedule ——

async fn list_schedule(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let registry = state.runs();
    let measured = tokio::task::spawn_blocking(move || {
        Ok::<_, StoreError>((store.list_tasks()?, store.last_started_per_task()?))
    })
    .await;
    let (tasks, last_started) = match measured {
        Ok(Ok(values)) => values,
        Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let now = now_epoch();
    let items: Vec<Value> = tasks
        .into_iter()
        .map(|task| {
            let schedule = Schedule::parse(&task.schedule_kind, task.schedule_expr.as_deref());
            let last = last_started.get(&task.id).map(String::as_str);
            // An unparseable schedule yields null rather than a guessed time:
            // the scheduler itself suppresses those tasks, so inventing a next
            // run here would contradict what the process will actually do.
            let next_run_at = match &schedule {
                Ok(schedule) => next_due(schedule, last, now).map(format_iso_utc),
                Err(_) => None,
            };
            json!({
                "id": task.id,
                "name": task.name,
                "enabled": task.enabled,
                "schedule_kind": task.schedule_kind,
                "schedule_expr": task.schedule_expr,
                "schedule_valid": schedule.is_ok(),
                "last_started_at": last,
                "next_run_at": next_run_at,
                // The registry is the only truth for "is it running now"; the
                // task row has no such column and never will.
                "running": registry.is_task_running(task.id),
            })
        })
        .collect();
    Json(json!({ "tasks": items, "now": format_iso_utc(now) })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(status: &str, last_full: Option<&str>, attempt: Option<&str>) -> DatasetState {
        DatasetState {
            dataset: "kline.daily".to_owned(),
            scope_key: "port:7709".to_owned(),
            status: status.to_owned(),
            last_full_at: last_full.map(str::to_owned),
            last_attempt_at: attempt.map(str::to_owned),
            ..DatasetState::default()
        }
    }

    fn expectation(prefix: &str, max: i64, stale: i64) -> DatasetExpectation {
        DatasetExpectation {
            dataset_prefix: prefix.to_owned(),
            max_lag_hours: max,
            stale_lag_hours: stale,
        }
    }

    #[test]
    fn lag_anchors_on_watermark_before_success_time() {
        let now = parse_iso_utc("2026-11-30T12:00:00Z").unwrap_or_default();
        let mut row = state("success", Some("2026-11-30T10:00:00Z"), None);
        // A bare date watermark is midnight UTC; it must win over last_full_at
        // because it describes the data, not the run.
        row.watermark = Some("2026-11-29".to_owned());
        let payload = dataset_payload(&row, Some(&expectation("kline.", 24, 72)), now);
        assert_eq!(payload["lag_hours"], json!(36.0));
        assert_eq!(payload["health"], json!("stale"));
        assert_eq!(payload["reason"], json!("lag_exceeded"));
    }

    #[test]
    fn failures_alone_can_mark_a_dataset_dead() {
        let now = parse_iso_utc("2026-11-30T12:00:00Z").unwrap_or_default();
        let mut row = state(
            "failed",
            Some("2026-11-30T11:00:00Z"),
            Some("2026-11-30T11:30:00Z"),
        );
        row.consecutive_failures = 3;
        let payload = dataset_payload(&row, Some(&expectation("kline.", 24, 72)), now);
        assert_eq!(payload["health"], json!("dead"));
        assert_eq!(payload["reason"], json!("consecutive_failures"));
    }

    #[test]
    fn a_never_attempted_dataset_is_not_fresh() {
        let now = parse_iso_utc("2026-11-30T12:00:00Z").unwrap_or_default();
        let payload = dataset_payload(
            &state("idle", None, None),
            Some(&expectation("default", 24, 72)),
            now,
        );
        assert_eq!(payload["health"], json!("unknown"));
        assert_eq!(payload["reason"], json!("never_attempted"));
        assert_eq!(payload["lag_hours"], Value::Null);
    }

    #[test]
    fn attempts_without_a_success_are_dead() {
        let now = parse_iso_utc("2026-11-30T12:00:00Z").unwrap_or_default();
        let payload = dataset_payload(
            &state("failed", None, Some("2026-11-30T11:00:00Z")),
            Some(&expectation("default", 24, 72)),
            now,
        );
        assert_eq!(payload["health"], json!("dead"));
        assert_eq!(payload["reason"], json!("never_succeeded"));
    }

    #[test]
    fn longest_prefix_wins_and_default_is_the_floor() {
        let expectations = vec![
            expectation("kline.daily", 12, 36),
            expectation("kline.", 24, 72),
            expectation("default", 48, 96),
        ];
        let picked = expectation_for(&expectations, "kline.daily");
        assert_eq!(picked.map(|value| value.max_lag_hours), Some(12));
        let picked = expectation_for(&expectations, "kline.weekly");
        assert_eq!(picked.map(|value| value.max_lag_hours), Some(24));
        let picked = expectation_for(&expectations, "unknown.dataset");
        assert_eq!(picked.map(|value| value.max_lag_hours), Some(48));
    }
}
