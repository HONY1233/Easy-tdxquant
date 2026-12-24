//! Background scheduler: starts tasks whose schedule is due and runs the
//! retention sweep on a fixed cadence.
//!
//! The loop is deliberately single-node and idempotent: a task is only started
//! after the in-process registry claims it, so an overlapping tick cannot
//! double-run the same task.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::api_briefs::generate_scheduled_brief;
use crate::briefs::BriefKind;
use crate::clock::{
    format_iso_utc, now_epoch, parse_iso_utc, shanghai_date, shanghai_seconds_of_day,
};
use crate::collect::{execute_run_controlled_with_context, start_run, Rpc, RunOptions};
use crate::retention::{prune, RetentionPolicy};
use crate::schedule::{is_due, Schedule};
use crate::server::ConsoleState;

const TICK: Duration = Duration::from_secs(30);
const PRUNE_EVERY_SECONDS: i64 = 6 * 3600;
/// How often the daily-backup condition is checked. The backup itself runs at
/// most once per Shanghai day, so this only bounds how late it can start.
const BACKUP_CHECK_SECONDS: i64 = 15 * 60;
/// How often the brief schedule is checked. The brief itself is deduplicated
/// by kind/date/versions, so a restart cannot append a duplicate.
const BRIEF_CHECK_SECONDS: i64 = 60;
/// How often the scheduled T1 fact sync is checked. The sync itself is
/// deduplicated by the persisted trade-date fact, so a retry is safe.
const FACT_SYNC_CHECK_SECONDS: i64 = 300;
/// Upper bound for one scheduled gateway sync attempt.
const FACT_SYNC_TIMEOUT_SECONDS: u64 = 120;

/// Tick interval; `ETDX_CONSOLE_TICK_SECONDS` overrides it for tests and
/// tuning, clamped to 1..=3600 seconds.
fn tick_interval() -> Duration {
    let seconds = std::env::var("ETDX_CONSOLE_TICK_SECONDS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(TICK.as_secs())
        .clamp(1, 3600);
    Duration::from_secs(seconds)
}

pub fn spawn(state: Arc<ConsoleState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(tick_interval());
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_prune = 0_i64;
        let mut last_backup = 0_i64;
        let mut last_brief = 0_i64;
        let mut last_fact_sync = 0_i64;
        let mut reported: HashSet<i64> = HashSet::new();
        loop {
            ticker.tick().await;
            scheduled_tick(&state, &mut reported).await;
            let now = now_epoch();
            if now.saturating_sub(last_prune) >= PRUNE_EVERY_SECONDS {
                last_prune = now;
                prune_sweep(&state).await;
            }
            if now.saturating_sub(last_backup) >= BACKUP_CHECK_SECONDS {
                last_backup = now;
                backup_sweep(&state).await;
            }
            if now.saturating_sub(last_fact_sync) >= FACT_SYNC_CHECK_SECONDS {
                last_fact_sync = now;
                fact_sync_sweep(&state).await;
            }
            if now.saturating_sub(last_brief) >= BRIEF_CHECK_SECONDS {
                last_brief = now;
                brief_sweep(&state).await;
            }
        }
    })
}

/// One scheduler pass; exposed for tests. `reported` de-duplicates invalid
/// schedule audit entries so a bad expression is logged once per process.
pub async fn scheduled_tick(state: &Arc<ConsoleState>, reported: &mut HashSet<i64>) {
    let store = state.store_handle();
    let tasks = match tokio::task::spawn_blocking(move || store.list_tasks()).await {
        Ok(Ok(tasks)) => tasks,
        _ => return,
    };
    for task in tasks {
        if !task.enabled {
            continue;
        }
        let schedule = match Schedule::parse(&task.schedule_kind, task.schedule_expr.as_deref()) {
            Ok(schedule) => schedule,
            Err(error) => {
                // An invalid expression must be visible, not silently skipped,
                // but only once per task per process.
                if reported.insert(task.id) {
                    let store = state.store_handle();
                    let target = format!("collection_tasks/{}", task.id);
                    let message = error.to_string();
                    let _ = tokio::task::spawn_blocking(move || {
                        store.append_audit(
                            "system",
                            "schedule.invalid",
                            &target,
                            &json!({ "error": message }),
                            None,
                        )
                    })
                    .await;
                }
                continue;
            }
        };
        if schedule == Schedule::Manual {
            continue;
        }
        if state.runs().is_task_running(task.id) {
            continue;
        }
        let store = state.store_handle();
        let task_id = task.id;
        let last =
            match tokio::task::spawn_blocking(move || store.latest_run_started_at(task_id)).await {
                Ok(Ok(last)) => last,
                _ => None,
            };
        if !is_due(&schedule, last.as_deref(), now_epoch()) {
            continue;
        }
        if !state.runs().claim_task(task.id) {
            continue;
        }
        let store = state.store_handle();
        let run_id = match start_run(
            &store,
            &task,
            &RunOptions {
                trigger: "schedule".to_owned(),
                resumed_from: None,
            },
        )
        .await
        {
            Ok(run_id) => run_id,
            Err(_) => {
                state.runs().release_task(task.id);
                continue;
            }
        };
        // Use the registry's shared flags so `POST /api/runs/{id}/pause`
        // reaches scheduled runs too. The old private flag made pause return
        // 202 while the scheduler kept going.
        let (flag, pause) = state.runs().register_run_flags(run_id);
        let background = Arc::clone(state);
        let pending = task.clone();
        tokio::spawn(async move {
            let store = Arc::clone(&background.store_handle());
            // Gated handle: a scheduled run must not outbid a manual one.
            let gateway = background.rpc();
            let sector_context = background.sector_context();
            let _ = execute_run_controlled_with_context(
                store,
                gateway,
                pending.clone(),
                run_id,
                flag,
                pause,
                None,
                Some(sector_context),
            )
            .await;
            background.runs().finish_run(run_id);
            background.runs().release_task(pending.id);
        });
    }
}

fn weekday_from_date(date: &str) -> Option<i64> {
    let epoch = parse_iso_utc(&format!("{date}T00:00:00Z"))?;
    let days = epoch.div_euclid(86_400);
    Some((days + 4).rem_euclid(7))
}

async fn brief_sweep(state: &Arc<ConsoleState>) {
    brief_sweep_at(state, now_epoch()).await;
}

/// One brief scheduling pass at an explicit timestamp, exposed for tests.
pub(crate) async fn brief_sweep_at(state: &Arc<ConsoleState>, now: i64) {
    let store = state.store_handle();
    let post_enabled =
        crate::api_settings::effective_bool(&store, "decision.brief.post_close_enabled");
    let pre_enabled =
        crate::api_settings::effective_bool(&store, "decision.brief.pre_open_enabled");
    if !post_enabled && !pre_enabled {
        return;
    }
    let today = shanghai_date(now);
    let Some(weekday) = weekday_from_date(&today) else {
        return;
    };
    // Local scheduler has no exchange holiday calendar; skip weekends only.
    if weekday == 0 || weekday == 6 {
        return;
    }
    let hour = shanghai_seconds_of_day(now) / 3600;
    let post_hour = i64::from(crate::api_settings::effective_int(
        &store,
        "decision.brief.post_close_hour",
        16,
    ));
    let pre_hour = i64::from(crate::api_settings::effective_int(
        &store,
        "decision.brief.pre_open_hour",
        8,
    ));
    let mut due = Vec::new();
    if post_enabled && hour >= post_hour {
        due.push(BriefKind::PostClose);
    }
    // Pre-open is morning-only: do not emit a "pre-open" brief after 15:00.
    if pre_enabled && hour >= pre_hour && hour < 15 {
        due.push(BriefKind::PreOpen);
    }
    for kind in due {
        let store = state.store_handle();
        let today_owned = today.clone();
        let now_iso = format_iso_utc(now);
        let service = state.llm().clone();
        let outcome = tokio::task::spawn_blocking(move || {
            generate_scheduled_brief(&store, &service, kind, &today_owned, &now_iso)
        })
        .await;
        match outcome {
            Ok(Ok(Some(creation))) if creation.created => {
                let brief_id = creation.brief.id;
                let target = format!("decision_briefs/{brief_id}");
                let detail = json!({
                    "brief_id": brief_id,
                    "kind": creation.brief.kind,
                    "brief_date": creation.brief.brief_date,
                    "decision_trade_date": creation.brief.decision_trade_date,
                    "provider": creation.brief.provider,
                    "fallback": creation.fallback,
                    "trigger": "schedule",
                });
                let store = state.store_handle();
                let _ = tokio::task::spawn_blocking(move || {
                    store.append_audit("system", "decision.brief.create", &target, &detail, None)
                })
                .await;
            }
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                eprintln!("etdx console: scheduled brief skipped: {}", error.message())
            }
            Err(error) => eprintln!("etdx console: scheduled brief task failed: {error}"),
        }
    }
}

async fn fact_sync_sweep(state: &Arc<ConsoleState>) {
    fact_sync_sweep_at(state, now_epoch()).await;
}

struct FactSyncClaim<'a>(&'a ConsoleState);

impl Drop for FactSyncClaim<'_> {
    fn drop(&mut self) {
        self.0.finish_fact_sync();
    }
}

/// One scheduled T1 fact sync pass at an explicit timestamp, exposed for tests.
pub(crate) async fn fact_sync_sweep_at(state: &Arc<ConsoleState>, now: i64) {
    let rpc = state.rpc();
    fact_sync_sweep_at_with_rpc(state, &rpc, now).await;
}

pub(crate) async fn fact_sync_sweep_at_with_rpc<R: Rpc>(
    state: &Arc<ConsoleState>,
    rpc: &R,
    now: i64,
) {
    let store = state.store_handle();
    if !crate::api_settings::effective_bool(&store, "decision.fact.sync_enabled") {
        return;
    }
    let today = shanghai_date(now);
    let Some(weekday) = weekday_from_date(&today) else {
        return;
    };
    // Same local-only calendar as briefs: holidays fall through to the gateway
    // gate and persisted fact dedupe.
    if weekday == 0 || weekday == 6 {
        return;
    }
    let hour = shanghai_seconds_of_day(now) / 3600;
    let target_hour = i64::from(crate::api_settings::effective_int(
        &store,
        "decision.fact.sync_hour",
        16,
    ));
    if hour < target_hour {
        return;
    }
    if !state.try_claim_fact_sync() {
        return;
    }
    let _claim = FactSyncClaim(state.as_ref());
    let outcome = tokio::time::timeout(
        Duration::from_secs(FACT_SYNC_TIMEOUT_SECONDS),
        crate::facts_sync::scheduled_sync_with(state.as_ref(), rpc, now),
    )
    .await;
    match outcome {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            eprintln!(
                "etdx console: scheduled fact sync skipped: {}",
                error.message()
            );
        }
        Err(_) => eprintln!(
            "etdx console: scheduled fact sync skipped: timed out after {FACT_SYNC_TIMEOUT_SECONDS}s"
        ),
    }
}

async fn prune_sweep(state: &Arc<ConsoleState>) {
    let store = state.store_handle();
    let policy =
        match tokio::task::spawn_blocking(move || RetentionPolicy::from_settings(&store)).await {
            Ok(Ok(policy)) => policy,
            _ => return,
        };
    let Ok(report) = prune(&state.store_handle(), policy).await else {
        return;
    };
    let store = state.store_handle();
    let _ = tokio::task::spawn_blocking(move || {
        store.append_audit(
            "system",
            "maintenance.prune",
            "retention",
            &json!({ "report": report, "mode": "scheduled" }),
            None,
        )
    })
    .await;
}

/// Creates today's automatic backup when enabled and due.
///
/// The filename carries the Shanghai date, so "already done today" is a file
/// existence check rather than extra process state that a restart would lose.
async fn backup_sweep(state: &Arc<ConsoleState>) {
    let store = state.store_handle();
    if !crate::api_settings::effective_bool(&store, "backup.enabled") {
        return;
    }
    let hour = setting_i64(&store, "backup.hour", 2).clamp(0, 23);
    let keep = setting_i64(&store, "backup.keep", 5).clamp(1, 30) as usize;
    let now = now_epoch();
    if crate::clock::shanghai_seconds_of_day(now) < hour * 3600 {
        return;
    }
    let date = crate::clock::shanghai_date(now);
    let directory = crate::api_ops::backups_dir(store.path());
    let target = directory.join(format!("auto-{date}.db"));
    if target.exists() {
        return;
    }
    let write_to = target.clone();
    let written = tokio::task::spawn_blocking(move || store.backup_to(&write_to)).await;
    match written {
        Ok(Ok(())) => {
            prune_auto_backups(&directory, keep);
            let store = state.store_handle();
            let target_text = target.display().to_string();
            let detail = json!({ "auto": true, "keep": keep });
            let _ = tokio::task::spawn_blocking(move || {
                store.append_audit("system", "db.backup", &target_text, &detail, None)
            })
            .await;
        }
        Ok(Err(error)) => eprintln!("etdx console: auto backup failed: {error}"),
        Err(error) => eprintln!("etdx console: auto backup task failed: {error}"),
    }
}

fn setting_i64(store: &etdx_store::Store, key: &str, fallback: i64) -> i64 {
    store
        .get_setting(key)
        .ok()
        .flatten()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(fallback)
}

/// Keeps the newest `keep` automatic backups. Manual backups are never touched.
fn prune_auto_backups(directory: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut automatic: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("auto-") && name.ends_with(".db"))
        })
        .collect();
    automatic.sort();
    while automatic.len() > keep {
        let oldest = automatic.remove(0);
        let _ = std::fs::remove_file(oldest);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use etdx_store::{MarketDailyFact, Store};

    use super::*;

    struct CountingRpc {
        calls: std::sync::Mutex<Vec<String>>,
    }

    impl Rpc for CountingRpc {
        fn call(&self, method: &str, _params: serde_json::Value) -> crate::collect::RpcFuture<'_> {
            self.calls.lock().unwrap().push(method.to_owned());
            Box::pin(async { Err("gateway offline".to_owned()) })
        }
    }

    fn enabled_fact_store() -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .set_setting("decision.fact.sync_enabled", "true")
            .unwrap();
        store.set_setting("decision.fact.sync_hour", "16").unwrap();
        store
    }

    #[tokio::test]
    async fn fact_sync_sweep_respects_setting_schedule_and_failure_boundary() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = CountingRpc {
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let due = parse_iso_utc("2026-04-02T08:00:00Z").unwrap();
        fact_sync_sweep_at_with_rpc(&state, &rpc, due).await;
        assert!(rpc.calls.lock().unwrap().is_empty());

        let store = enabled_fact_store();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = CountingRpc {
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let before_hour = parse_iso_utc("2026-04-02T07:30:00Z").unwrap();
        fact_sync_sweep_at_with_rpc(&state, &rpc, before_hour).await;
        let weekend = parse_iso_utc("2026-04-04T08:00:00Z").unwrap();
        fact_sync_sweep_at_with_rpc(&state, &rpc, weekend).await;
        assert!(rpc.calls.lock().unwrap().is_empty());

        fact_sync_sweep_at_with_rpc(&state, &rpc, due).await;
        assert!(!rpc.calls.lock().unwrap().is_empty());
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
        let entries = store.recent_audit(20).unwrap();
        assert!(!entries
            .iter()
            .any(|entry| entry.action == "decision.fact.sync"));
        // The in-flight claim is released after failure, so a later retry runs.
        let calls_before = rpc.calls.lock().unwrap().len();
        fact_sync_sweep_at_with_rpc(&state, &rpc, due).await;
        assert!(rpc.calls.lock().unwrap().len() > calls_before);
    }

    #[tokio::test]
    async fn fact_sync_sweep_skips_open_session_without_calling_gateway() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .set_setting("decision.fact.sync_enabled", "true")
            .unwrap();
        store.set_setting("decision.fact.sync_hour", "9").unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));
        let rpc = CountingRpc {
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let open_now = parse_iso_utc("2026-04-02T02:00:00Z").unwrap();
        fact_sync_sweep_at_with_rpc(&state, &rpc, open_now).await;
        assert!(rpc.calls.lock().unwrap().is_empty());
        assert!(store
            .list_market_daily_facts(None, None)
            .unwrap()
            .is_empty());
    }

    fn fact(date: &str) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: date.to_owned(),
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
            data_version: "v-scheduler-test".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00.000Z"),
            captured_at: format!("{date}T07:01:00.000Z"),
        }
    }

    #[tokio::test]
    async fn brief_sweep_generates_due_post_close_and_pre_open_once() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.upsert_market_daily_fact(&fact("2026-04-02")).unwrap();
        for (key, value) in [
            ("decision.brief.post_close_enabled", "true"),
            ("decision.brief.post_close_hour", "16"),
            ("decision.brief.pre_open_enabled", "true"),
            ("decision.brief.pre_open_hour", "8"),
        ] {
            store.set_setting(key, value).unwrap();
        }
        let state = crate::server::test_console_state(store);

        // 15:00 Shanghai on 2026-04-02: post-close not due yet, pre-open is morning-only.
        let before_due = parse_iso_utc("2026-04-02T07:00:00Z").unwrap();
        brief_sweep_at(&state, before_due).await;
        let store = state.store_handle();
        assert_eq!(store.list_decision_briefs(None, 10).unwrap().len(), 0);

        // 16:00 Shanghai on 2026-04-02 (Thursday): post-close uses today's fact.
        let post_due = parse_iso_utc("2026-04-02T08:00:00Z").unwrap();
        brief_sweep_at(&state, post_due).await;
        brief_sweep_at(&state, post_due).await;
        let post = store.list_decision_briefs(Some("post_close"), 10).unwrap();
        assert_eq!(post.len(), 1);
        assert_eq!(post[0].brief_date, "2026-04-02");
        assert_eq!(post[0].decision_trade_date, "2026-04-02");

        // 08:00 Shanghai on 2026-04-03 (Friday): pre-open uses latest available base day.
        let pre_due = parse_iso_utc("2026-04-03T00:00:00Z").unwrap();
        brief_sweep_at(&state, pre_due).await;
        brief_sweep_at(&state, pre_due).await;
        let pre = store.list_decision_briefs(Some("pre_open"), 10).unwrap();
        assert_eq!(pre.len(), 1);
        assert_eq!(pre[0].brief_date, "2026-04-03");
        assert_eq!(pre[0].decision_trade_date, "2026-04-02");

        // Saturday is skipped (no exchange-holiday calendar; weekends only).
        let weekend = parse_iso_utc("2026-04-04T00:00:00Z").unwrap();
        brief_sweep_at(&state, weekend).await;
        assert_eq!(store.list_decision_briefs(None, 10).unwrap().len(), 2);
    }
}
