//! Retention policy: how long raw payloads, snapshots, news, audit entries and
//! change-log rows survive before they are pruned.
//!
//! `days < 0` disables a category (`-1` means "keep forever"); `days == 0`
//! prunes everything older than now, which is only useful in tests and for a
//! deliberate reset.

use std::sync::Arc;

use etdx_store::{Store, StoreError};
use serde::Serialize;

use crate::clock::{format_iso_utc, now_epoch, shanghai_date};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RetentionPolicy {
    pub raw_days: i64,
    pub snapshot_days: i64,
    pub news_days: i64,
    pub audit_days: i64,
    pub change_keep: i64,
    /// Market-detail windows, added in v8. They were absent until then, which
    /// is why `trade_ticks` grew without bound: 3.8 GB per full-market day.
    ///
    /// `-1` keeps everything, which is the default for ticks on purpose. The
    /// measured recommendation is 5 days, but a first `prune` that silently
    /// deletes history is not a safe default — the operator opts in.
    pub ticks_days: i64,
    pub ticks_days_watch: i64,
    pub minutes_days: i64,
    pub klines_days: i64,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            raw_days: 7,
            snapshot_days: 30,
            news_days: 365,
            audit_days: 90,
            change_keep: 10_000,
            ticks_days: -1,
            ticks_days_watch: 60,
            minutes_days: 365,
            klines_days: -1,
        }
    }
}

impl RetentionPolicy {
    /// Reads `<key>` settings, falling back to the defaults on absence or junk.
    pub fn from_settings(store: &Store) -> Result<Self, StoreError> {
        let mut policy = Self::default();
        if let Some(value) = read_i64(store, "data.retention.raw_days")? {
            policy.raw_days = value;
        }
        if let Some(value) = read_i64(store, "data.retention.snapshot_days")? {
            policy.snapshot_days = value;
        }
        if let Some(value) = read_i64(store, "data.retention.news_days")? {
            policy.news_days = value;
        }
        if let Some(value) = read_i64(store, "data.retention.audit_days")? {
            policy.audit_days = value;
        }
        if let Some(value) = read_i64(store, "data.retention.change_keep")? {
            policy.change_keep = value;
        }
        if let Some(value) = read_i64(store, "data.retention.ticks_days")? {
            policy.ticks_days = value;
        }
        if let Some(value) = read_i64(store, "data.retention.ticks_days_watch")? {
            policy.ticks_days_watch = value;
        }
        if let Some(value) = read_i64(store, "data.retention.minutes_days")? {
            policy.minutes_days = value;
        }
        if let Some(value) = read_i64(store, "data.retention.klines_days")? {
            policy.klines_days = value;
        }
        Ok(policy)
    }
}

fn read_i64(store: &Store, key: &str) -> Result<Option<i64>, StoreError> {
    match store.get_setting(key)? {
        Some(value) => Ok(value.trim().parse().ok()),
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct RetentionReport {
    pub payloads: usize,
    pub snapshots: usize,
    pub news_articles: usize,
    pub news_bodies: usize,
    pub audit: usize,
    pub changes: usize,
    pub ticks: usize,
    pub minutes: usize,
    pub klines: usize,
    /// Rows removed by per-task `retention_days`, summed across tasks and
    /// tables. Task cleanup is independent of the global windows above.
    pub task_rows: usize,
    pub vacuumed: bool,
    /// `false` means the file will not shrink: `auto_vacuum` is off, so
    /// `incremental_vacuum` reclaims nothing. Reported instead of assumed.
    pub auto_vacuum: bool,
}

/// Async wrapper: the store is synchronous, so pruning runs off the runtime.
pub async fn prune(
    store: &Arc<Store>,
    policy: RetentionPolicy,
) -> Result<RetentionReport, StoreError> {
    let store = Arc::clone(store);
    let now = now_epoch();
    tokio::task::spawn_blocking(move || prune_blocking(&store, policy, now))
        .await
        .map_err(|error| StoreError::Invalid(error.to_string()))?
}

pub fn prune_blocking(
    store: &Store,
    policy: RetentionPolicy,
    now: i64,
) -> Result<RetentionReport, StoreError> {
    let mut report = RetentionReport::default();
    if policy.raw_days >= 0 {
        report.payloads = store.prune_payloads_before(&cutoff(now, policy.raw_days))?;
    }
    if policy.snapshot_days >= 0 {
        report.snapshots =
            store.prune_quote_snapshots_before(&cutoff(now, policy.snapshot_days))?;
    }
    if policy.news_days >= 0 {
        let before = cutoff(now, policy.news_days);
        report.news_articles = store.prune_news_before(&before)?;
        report.news_bodies = store.prune_news_bodies_before(&before)?;
    }
    if policy.audit_days >= 0 {
        report.audit = store.prune_audit_before(&cutoff(now, policy.audit_days))?;
    }
    if policy.change_keep > 0 {
        report.changes = store.prune_change_log_keep(policy.change_keep)?;
    }
    // Market detail. `trade_date` is a Shanghai trading date, not a UTC
    // timestamp, so the cutoff is a date rather than an ISO instant.
    if policy.ticks_days >= 0 {
        let market = cutoff_date(now, policy.ticks_days);
        let watch = cutoff_date(now, policy.ticks_days_watch.max(0));
        report.ticks = store.prune_ticks_before(&market, &watch)?;
    }
    if policy.minutes_days >= 0 {
        report.minutes = store.prune_minutes_before(&cutoff_date(now, policy.minutes_days))?;
    }
    if policy.klines_days >= 0 {
        report.klines = store.prune_klines_before(&cutoff_date(now, policy.klines_days))?;
    }
    // Per-task windows apply to rows last written by that task's runs. A
    // task's window can only narrow its own rows; watch-list ticks stay on
    // the longer of the task and global watch windows.
    for task in store.list_tasks()? {
        let Some(days) = task.retention_days else {
            continue;
        };
        if days < 0 {
            continue;
        }
        let fetched_before = cutoff(now, days);
        let date_before = cutoff_date(now, days);
        let watch_before = cutoff_date(now, days.max(policy.ticks_days_watch.max(0)));
        report.task_rows +=
            store.prune_task_data_before(task.id, &fetched_before, &date_before, &watch_before)?;
    }
    // Only incremental mode can reclaim; on mode 0 this call is a no-op and
    // saying otherwise would hide the fact that the file is still growing.
    report.auto_vacuum = store.auto_vacuum_mode()? == 2;
    store.incremental_vacuum()?;
    report.vacuumed = true;
    Ok(report)
}

fn cutoff(now: i64, days: i64) -> String {
    format_iso_utc(now.saturating_sub(days.saturating_mul(86_400)))
}

/// Shanghai `YYYY-MM-DD` cutoff, for tables keyed by trading date.
fn cutoff_date(now: i64, days: i64) -> String {
    shanghai_date(now.saturating_sub(days.saturating_mul(86_400)))
}

#[cfg(test)]
mod tests {
    use etdx_store::{CollectionMode, KlineRow, NewPayload, NewTask, RunStart, Store, TickRow};
    use serde_json::json;

    use super::*;

    fn store() -> Arc<Store> {
        match Store::open_in_memory() {
            Ok(store) => Arc::new(store),
            Err(error) => panic!("open store: {error}"),
        }
    }

    fn create_task(store: &Store, name: &str, retention_days: Option<i64>) -> i64 {
        let mut task = NewTask::new(
            name,
            7709,
            "tick.trade",
            "trades.get",
            json!({}),
            CollectionMode::Full,
        );
        task.retention_days = retention_days;
        match store.create_task(&task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        }
    }

    fn start_run(store: &Store, task_id: i64) -> i64 {
        let start = RunStart {
            task_id,
            trigger: "console",
            mode: CollectionMode::Full,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        };
        match store.begin_run(&start, None) {
            Ok(id) => id,
            Err(error) => panic!("begin run: {error}"),
        }
    }

    fn policy_without_global_windows() -> RetentionPolicy {
        RetentionPolicy {
            raw_days: -1,
            snapshot_days: -1,
            news_days: -1,
            audit_days: -1,
            change_keep: 0,
            ticks_days: -1,
            minutes_days: -1,
            klines_days: -1,
            ..RetentionPolicy::default()
        }
    }

    #[test]
    fn zero_days_prunes_everything_older_than_now() {
        let store = store();
        if let Err(error) = store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "quote.snapshot",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &json!({"last": 12.3}),
        }) {
            panic!("seed payload: {error}");
        }
        if let Err(error) = store.append_audit("tester", "test", "target", &json!({}), None) {
            panic!("seed audit: {error}");
        }
        let policy = RetentionPolicy {
            raw_days: 0,
            audit_days: 0,
            ..RetentionPolicy::default()
        };
        // One second past "now" so rows written this second fall inside the
        // cutoff; the store compares timestamps with a strict `<`.
        let report = match prune_blocking(&store, policy, now_epoch() + 1) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        assert_eq!(report.payloads, 1);
        assert_eq!(report.audit, 1);
        assert!(report.vacuumed);
        assert_eq!(store.count_payloads().unwrap_or(-1), 0);
    }

    #[test]
    fn generous_windows_keep_recent_rows() {
        let store = store();
        if let Err(error) = store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "quote.snapshot",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &json!({"last": 12.3}),
        }) {
            panic!("seed payload: {error}");
        }
        let report = match prune_blocking(&store, RetentionPolicy::default(), now_epoch()) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        assert_eq!(report.payloads, 0);
        assert_eq!(store.count_payloads().unwrap_or(-1), 1);
    }

    #[test]
    fn change_log_keeps_the_newest_entries() {
        let store = store();
        for index in 0..3 {
            if let Err(error) = store.append_change(
                "quote.snapshot",
                "sz000001",
                "upsert",
                &format!("row-{index}"),
                &json!({ "index": index }),
            ) {
                panic!("seed change: {error}");
            }
        }
        let policy = RetentionPolicy {
            change_keep: 1,
            raw_days: -1,
            snapshot_days: -1,
            news_days: -1,
            audit_days: -1,
            ..RetentionPolicy::default()
        };
        let report = match prune_blocking(&store, policy, now_epoch()) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        assert_eq!(report.changes, 2);
        assert_eq!(store.latest_change_seq().unwrap_or(-1), 3);
    }

    #[test]
    fn settings_override_defaults() {
        let store = store();
        if let Err(error) = store.set_setting("data.retention.audit_days", "5") {
            panic!("set setting: {error}");
        }
        if let Err(error) = store.set_setting("data.retention.change_keep", "junk") {
            panic!("set setting: {error}");
        }
        let policy = match RetentionPolicy::from_settings(&store) {
            Ok(policy) => policy,
            Err(error) => panic!("policy: {error}"),
        };
        assert_eq!(policy.audit_days, 5);
        assert_eq!(policy.change_keep, RetentionPolicy::default().change_keep);
        assert_eq!(policy.raw_days, 7);
    }

    #[test]
    fn ticks_prune_keeps_the_watch_list_on_the_longer_window() {
        use etdx_store::TickRow;

        let store = store();
        let dates = ["2026-11-27", "2026-11-28", "2026-11-29", "2026-11-30"];
        let rows: Vec<TickRow> = ["sz000001", "sh600000"]
            .iter()
            .flat_map(|code| {
                dates.iter().enumerate().map(move |(index, date)| TickRow {
                    code: (*code).to_owned(),
                    trade_date: (*date).to_owned(),
                    seq: index as i64,
                    time: Some("09:30".to_owned()),
                    price: Some(12.3),
                    volume: Some(100.0),
                    side: Some("buy".to_owned()),
                })
            })
            .collect();
        if let Err(error) = store.write_batch(|batch| batch.upsert_ticks(&rows, None)) {
            panic!("seed ticks: {error}");
        }
        if let Err(error) = store.add_watch_code("sh600000", None) {
            panic!("watch code: {error}");
        }

        // now = 2026-11-30T12:00Z => Shanghai 2026-11-30. A 1-day market window
        // cuts at 2026-11-29, a 10-day watch window keeps everything seeded.
        let now = crate::clock::parse_iso_utc("2026-11-30T12:00:00Z").unwrap_or_default();
        let policy = RetentionPolicy {
            ticks_days: 1,
            ticks_days_watch: 10,
            raw_days: -1,
            snapshot_days: -1,
            news_days: -1,
            audit_days: -1,
            change_keep: 0,
            ..RetentionPolicy::default()
        };
        let report = match prune_blocking(&store, policy, now) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        // Two of four days go for the market code; the watched code keeps all.
        assert_eq!(report.ticks, 2);
        let market = store
            .list_ticks(Some("sz000001"), None, 100, 0)
            .unwrap_or_default();
        assert_eq!(market.len(), 2);
        assert!(market
            .iter()
            .all(|row| row.trade_date.as_str() >= "2026-11-29"));
        let watched = store
            .list_ticks(Some("sh600000"), None, 100, 0)
            .unwrap_or_default();
        assert_eq!(watched.len(), 4);
    }

    #[test]
    fn ticks_are_kept_when_the_window_is_disabled() {
        use etdx_store::TickRow;

        let store = store();
        let rows = vec![TickRow {
            code: "sz000001".to_owned(),
            trade_date: "2020-01-02".to_owned(),
            seq: 0,
            time: None,
            price: Some(1.0),
            volume: Some(1.0),
            side: None,
        }];
        if let Err(error) = store.write_batch(|batch| batch.upsert_ticks(&rows, None)) {
            panic!("seed ticks: {error}");
        }
        // The default is -1: no window, nothing deleted. This is the guard
        // against a migration quietly deleting history on first boot.
        let report = match prune_blocking(&store, RetentionPolicy::default(), now_epoch()) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        assert_eq!(report.ticks, 0);
        assert_eq!(
            store
                .list_ticks(Some("sz000001"), None, 10, 0)
                .unwrap_or_default()
                .len(),
            1
        );
    }

    /// The kline window used to be unusable, and nothing noticed because the
    /// default is `-1`. The delete targeted `kline_bars`, which is a *view*
    /// over `kline_bars_v2`; SQLite refuses to modify a view, so enabling this
    /// window made `prune` return an error and skip the vacuum after it.
    ///
    /// `v2` is `WITHOUT ROWID`, so the fix also cannot use `rowid` to chunk —
    /// that is the second half of what this covers.
    #[test]
    fn enabling_the_kline_window_deletes_and_still_vacuums() {
        let store = store();
        if let Err(error) = store.upsert_kline(
            "sz000001",
            "tdx",
            "day",
            "none",
            "2020-01-02",
            Some(1.0),
            Some(1.0),
            Some(1.0),
            Some(1.0),
            Some(1.0),
            Some(1.0),
            None,
        ) {
            panic!("seed kline: {error}");
        }
        let policy = RetentionPolicy {
            klines_days: 0,
            ..RetentionPolicy::default()
        };
        let report = match prune_blocking(&store, policy, now_epoch() + 1) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        assert_eq!(report.klines, 1);
        assert!(
            report.vacuumed,
            "a failing kline delete used to abort the prune before the vacuum"
        );
    }
    #[test]
    fn task_retention_prunes_only_rows_written_by_that_task() {
        let store = store();
        let short_task = create_task(&store, "short", Some(0));
        let long_task = create_task(&store, "long", None);
        let short_run = start_run(&store, short_task);
        let long_run = start_run(&store, long_task);

        for (code, run_id, dataset) in [
            ("000001", short_run, "quote.snapshot"),
            ("000002", long_run, "quote.snapshot"),
        ] {
            if let Err(error) = store.upsert_payload(&NewPayload {
                run_id: Some(run_id),
                port: 7709,
                dataset,
                code,
                trade_date: "2026-12-18",
                params_hash: "hash",
                payload: &json!({"last": 12.3}),
            }) {
                panic!("seed payload: {error}");
            }
        }
        let short_ticks = vec![TickRow {
            code: "000001".to_owned(),
            trade_date: "2026-12-18".to_owned(),
            seq: 0,
            time: None,
            price: Some(1.0),
            volume: Some(1.0),
            side: None,
        }];
        let long_ticks = vec![TickRow {
            code: "000002".to_owned(),
            trade_date: "2026-12-18".to_owned(),
            seq: 0,
            time: None,
            price: Some(1.0),
            volume: Some(1.0),
            side: None,
        }];
        if let Err(error) = store.write_batch(|batch| {
            batch.upsert_ticks(&short_ticks, Some(short_run))?;
            batch.upsert_ticks(&long_ticks, Some(long_run))
        }) {
            panic!("seed ticks: {error}");
        }
        let kline = KlineRow {
            code: "000001".to_owned(),
            source: "tdx".to_owned(),
            period: "day".to_owned(),
            adjust: "none".to_owned(),
            trade_date: "2026-12-18".to_owned(),
            open: Some(1.0),
            high: Some(1.0),
            low: Some(1.0),
            close: Some(1.0),
            volume: Some(1.0),
            amount: Some(1.0),
        };
        if let Err(error) =
            store.write_batch(|batch| batch.upsert_klines(&[kline], Some(short_run)))
        {
            panic!("seed kline: {error}");
        }

        let report = match prune_blocking(
            &store,
            policy_without_global_windows(),
            now_epoch().saturating_add(1),
        ) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        assert_eq!(report.payloads, 0);
        assert_eq!(report.ticks, 0);
        assert_eq!(report.klines, 0);
        assert_eq!(report.task_rows, 3);
        assert_eq!(store.count_payloads().unwrap_or(-1), 1);
        assert_eq!(store.count_klines().unwrap_or(-1), 0);
        assert_eq!(
            store
                .list_ticks(Some("000001"), None, 10, 0)
                .unwrap_or_default()
                .len(),
            0
        );
        assert_eq!(
            store
                .list_ticks(Some("000002"), None, 10, 0)
                .unwrap_or_default()
                .len(),
            1
        );
    }

    #[test]
    fn task_retention_keeps_recent_rows_and_watch_ticks() {
        let store = store();
        let task = create_task(&store, "window", Some(30));
        let run = start_run(&store, task);
        if let Err(error) = store.add_watch_code("000002", None) {
            panic!("watch code: {error}");
        }
        if let Err(error) = store.upsert_payload(&NewPayload {
            run_id: Some(run),
            port: 7709,
            dataset: "tick.trade",
            code: "000001",
            trade_date: "2026-12-19",
            params_hash: "hash",
            payload: &json!({"ok": true}),
        }) {
            panic!("seed payload: {error}");
        }
        let ticks = vec![
            TickRow {
                code: "000001".to_owned(),
                trade_date: "2026-11-01".to_owned(),
                seq: 0,
                time: None,
                price: Some(1.0),
                volume: Some(1.0),
                side: None,
            },
            TickRow {
                code: "000001".to_owned(),
                trade_date: "2026-12-18".to_owned(),
                seq: 1,
                time: None,
                price: Some(1.0),
                volume: Some(1.0),
                side: None,
            },
            TickRow {
                code: "000002".to_owned(),
                trade_date: "2026-10-25".to_owned(),
                seq: 0,
                time: None,
                price: Some(1.0),
                volume: Some(1.0),
                side: None,
            },
        ];
        if let Err(error) = store.write_batch(|batch| batch.upsert_ticks(&ticks, Some(run))) {
            panic!("seed ticks: {error}");
        }
        let now = crate::clock::parse_iso_utc("2026-12-19T12:00:00Z").unwrap_or_default();
        let report = match prune_blocking(&store, policy_without_global_windows(), now) {
            Ok(report) => report,
            Err(error) => panic!("prune: {error}"),
        };
        // Only the old non-watch tick expires; the recent tick, the watched
        // tick inside the longer watch window, and today's payload stay.
        assert_eq!(report.task_rows, 1);
        assert_eq!(store.count_payloads().unwrap_or(-1), 1);
        let market = store
            .list_ticks(Some("000001"), None, 10, 0)
            .unwrap_or_default();
        assert_eq!(market.len(), 1);
        assert_eq!(market[0].trade_date, "2026-12-18");
        let watched = store
            .list_ticks(Some("000002"), None, 10, 0)
            .unwrap_or_default();
        assert_eq!(watched.len(), 1);
    }
}
