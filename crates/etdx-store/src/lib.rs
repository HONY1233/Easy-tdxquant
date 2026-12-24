//! SQLite persistence for the Easy-tdxquant local console.
//!
//! The store owns one serialized writer connection plus a small pool of
//! read-only connections. Multi-table writes go through
//! [`Store::write_batch`] so a shard commits as one unit; callers should invoke
//! the store from `spawn_blocking` in async code and keep transactions short.

pub mod batch;
pub mod compress;
pub mod data_query;
pub mod error;
pub mod maintenance;
pub mod model;
pub mod schema;
mod sector;
mod sector_news;
#[cfg(test)]
mod sector_tests;
mod store;

pub use batch::{Batch, NewPayload};
pub use compress::{ENC_PLAIN, ENC_ZLIB};
pub use error::StoreError;
pub use maintenance::{CompressProgress, PageStats, PayloadStats, TableFootprint};
pub use model::{
    sector_alias_key, SectorAliasRow, SectorCatalogFilter, SectorCatalogRow, SectorCounts,
    SectorDetailRow, SectorFlowPoint, SectorFlowRow, SectorFlowScope, SectorFlowSeries,
    SectorMemberRow, SectorMembershipRow, SectorNewsKind, SectorNewsMatch, SectorNewsTerm,
    SectorNewsTermKind, SectorOverviewQuery, SectorOverviewRow, SectorScope, SectorSeries,
    SectorSeriesPoint, SectorSnapshotRow, SectorWatchRow,
};
pub use model::{
    AuditEntry, CapitalChangeRow, ChangeEntry, Checkpoint, Classification, ClassifyRule,
    ClassifyTarget, CninfoAnnouncementFilter, CninfoAnnouncementRow, CninfoCompanyProfileRow,
    CninfoCompanyRow, CninfoDataCenterRecordRow, CninfoDataCenterSyncRow, CninfoDocumentCacheEntry,
    CninfoIrmQuestionFilter, CninfoIrmQuestionRow, CninfoUpsertStats, CollectionMode,
    CollectionTask, CoverageBar, DatasetExpectation, DatasetState, DecisionBrief, DecisionReplay,
    F10Row, FinancialArchiveRow, FinancialReportRow, FinancialSnapshotRow, KlineRow, KlineVersion,
    LlmCallLog, LlmUsage, MarketDailyFact, McpCallRow, McpToolState, MinuteRow, NewDecisionBrief,
    NewDecisionReplay, NewHighLeaderDailyFact, NewLlmCallLog, NewPaperPosition, NewResearchBundle,
    NewResearchClaim, NewResearchReport, NewResearchRun, NewResearchStep, NewResearchToolCall,
    NewTask, NewsArticle, NewsArticleInput, NewsBody, NewsChannel, NewsMediaCacheEntry,
    PaperPosition, PaperPositionUpdate, PayloadRow, QuoteSnapshotRow, ResearchClaim,
    ResearchReport, ResearchRun, ResearchStep, ResearchToolCall, RunStart, RunStatus, RunSummary,
    StockAllotmentDateRow, StockAllotmentDetailRow, StockBondHolderRow,
    StockBusinessCompositionRow, StockBuybackRow, StockCapitalChangeRow, StockControllerRow,
    StockDetailBodyRow, StockDividendRow, StockF10RawRow, StockFinanceDiagnosisRow,
    StockFinanceReviewRow, StockFinancialMetricRow, StockFinancialPeriodRow,
    StockFinancialStatementRow, StockGuaranteeRow, StockIndexChangeRow, StockInstitutionRow,
    StockInstitutionTypeRow, StockLimitDailyFact, StockNewsCacheRow, StockNorthboundHoldingRow,
    StockOverallRatingRow, StockProfileRow, StockProfitForecastActualRow, StockProfitForecastRow,
    StockResearchReportRow, StockRestrictedDetailRow, StockRestrictedListingRow,
    StockShareCapitalRow, StockShareholderChangePlanRow, StockShareholderChangeRow,
    StockShareholderCountRow, StockShareholderRankingRow, StockSupervisionMeasureRow,
    StockTopCirculatingSnapshotRow, StockTopShareholderRow, StockValuationSnapshotRow,
    StockViolationRow, SymbolDataset, ThemeDailyFact, TickRow,
};
pub use store::{Result, Store};

/// The read entry point a backtest or replay must use.
///
/// A trait rather than a convention: as long as business code holds a `Store` it
/// can always call `list_klines` and get today's values for a historical date.
/// Handing a replay engine a `PointInTimeReader` removes that option, which is
/// the only version of "no look-ahead bias" that survives a refactor.
pub trait PointInTimeReader {
    fn bars_as_of(&self, code: &str, trade_date: &str, as_of: &str) -> Result<Option<KlineRow>>;
}

impl PointInTimeReader for Store {
    /// Defaults to the daily forward-adjusted series, which is what equity
    /// research reads. Other periods go through `Store::kline_as_of` directly.
    fn bars_as_of(&self, code: &str, trade_date: &str, as_of: &str) -> Result<Option<KlineRow>> {
        self.kline_as_of(code, "day", "qfq", trade_date, as_of)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::*;

    fn store() -> Store {
        match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("open in-memory store: {error}"),
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_nanos(),
            Err(_) => 0,
        };
        std::env::temp_dir().join(format!("etdx-store-{}-{nanos}-{name}", std::process::id()))
    }

    #[test]
    fn migration_is_idempotent_and_seeds_settings() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        assert_eq!(store.get_setting("console.port")?, Some("8787".to_owned()));
        assert_eq!(
            store.get_setting("data.retention.raw_days")?,
            Some("7".to_owned())
        );
        assert_eq!(
            store.get_setting("data.retention.news_days")?,
            Some("365".to_owned())
        );
        assert_eq!(store.get_setting("data.retention.news_body_days")?, None);

        store.set_setting("console.port", "8790")?;
        assert_eq!(store.get_setting("console.port")?, Some("8790".to_owned()));
        store.migrate()?;
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        Ok(())
    }

    #[test]
    fn financial_and_capital_tables_upsert_idempotently() -> Result<()> {
        let store = store();
        store.upsert_financial_snapshot(
            &FinancialSnapshotRow {
                code: "sz000001".to_owned(),
                updated_date: "2026-08-15".to_owned(),
                ipo_date: Some("1991-04-03".to_owned()),
                eps: Some(1.24),
                bvps: Some(24.56),
                total_assets: Some(6_028_785_152_000.0),
                net_assets: Some(556_700_992_000.0),
                revenue: Some(103_100_000_000.0),
                net_profit: Some(39_186_000_000.0),
                operating_profit: Some(46_847_000_000.0),
                total_shares: Some(19_405_918_750.0),
                float_shares: Some(19_405_685_000.0),
                shareholders: Some(406_492),
                province_code: Some(18),
                industry_code: Some(1),
            },
            None,
        )?;
        store.upsert_financial_snapshot(
            &FinancialSnapshotRow {
                code: "sz000001".to_owned(),
                updated_date: "2026-08-15".to_owned(),
                ipo_date: Some("1991-04-03".to_owned()),
                eps: Some(1.30),
                bvps: Some(24.56),
                total_assets: Some(6_028_785_152_000.0),
                net_assets: Some(556_700_992_000.0),
                revenue: Some(103_100_000_000.0),
                net_profit: Some(39_186_000_000.0),
                operating_profit: Some(46_847_000_000.0),
                total_shares: Some(19_405_918_750.0),
                float_shares: Some(19_405_685_000.0),
                shareholders: Some(406_492),
                province_code: Some(18),
                industry_code: Some(1),
            },
            None,
        )?;
        assert_eq!(store.count_financial_snapshots()?, 1);
        let snapshots = store.list_financial_snapshots(Some("sz000001"), 10, 0)?;
        assert_eq!(snapshots[0].eps, Some(1.30));

        store.upsert_capital_change(
            &CapitalChangeRow {
                code: "sz000001".to_owned(),
                change_date: "1990-03-01".to_owned(),
                category: 1,
                category_name: Some("除权除息".to_owned()),
                c1: Some(0.0),
                c2: Some(3.56),
                c3: Some(0.0),
                c4: Some(1.0),
            },
            None,
        )?;
        store.upsert_capital_change(
            &CapitalChangeRow {
                code: "sz000001".to_owned(),
                change_date: "1990-03-01".to_owned(),
                category: 1,
                category_name: Some("除权除息".to_owned()),
                c1: Some(0.0),
                c2: Some(3.60),
                c3: Some(0.0),
                c4: Some(1.0),
            },
            None,
        )?;
        assert_eq!(store.count_capital_changes()?, 1);
        let changes = store.list_capital_changes(Some("sz000001"), 10, 0)?;
        assert_eq!(changes[0].c2, Some(3.60));
        Ok(())
    }

    #[test]
    fn last_run_started_reports_the_newest_run() -> Result<()> {
        let store = store();
        let task = NewTask::new(
            "probe",
            7709,
            "quote.snapshot",
            "quotes.get_snapshots",
            json!({"codes": ["sz000001"]}),
            CollectionMode::Incremental,
        );
        let task_id = store.create_task(&task)?;
        assert_eq!(store.last_run_started(task_id)?, None);
        let first = store.start_run(&RunStart {
            task_id,
            trigger: "console",
            mode: CollectionMode::Incremental,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;
        store.finish_run(first, RunStatus::Success, 1, 10, None, None)?;
        let second = store.start_run(&RunStart {
            task_id,
            trigger: "schedule",
            mode: CollectionMode::Incremental,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;
        store.finish_run(second, RunStatus::Success, 2, 20, None, None)?;
        let latest = store.last_run_started(task_id)?;
        assert!(latest.is_some(), "started_at must be recorded");
        assert_eq!(store.last_run_started(task_id + 1)?, None);
        Ok(())
    }

    #[test]
    fn financial_reports_and_archives_round_trip() -> Result<()> {
        let store = store();
        let fields = [1.5_f64, 2.5, 3.5];
        store.upsert_financial_report(
            "000001",
            0,
            "2026-09-30",
            3,
            &fields,
            "gpcw20260930.zip",
            "2026-11-29T00:00:00.000Z",
            None,
        )?;
        store.upsert_financial_report(
            "000001",
            0,
            "2026-09-30",
            3,
            &[9.5_f64, 2.5, 3.5],
            "gpcw20260930.zip",
            "2026-11-29T00:00:00.000Z",
            None,
        )?;
        assert_eq!(store.count_financial_reports()?, 1);
        let rows = store.list_financial_reports(Some("000001"), None, 10, 0)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].report_date, "2026-09-30");
        assert_eq!(rows[0].field_count, 3);
        let stored =
            store.get_financial_report_fields("000001", "2026-09-30", "gpcw20260930.zip")?;
        assert_eq!(stored, Some(vec![9.5, 2.5, 3.5]));

        store.record_financial_archive(
            "gpcw20260930.zip",
            1,
            1,
            Some(3),
            "success",
            None,
            "2026-11-29T00:00:00.000Z",
        )?;
        store.record_financial_archive(
            "gpcw20260930.zip",
            1,
            1,
            Some(3),
            "failed",
            Some("synthetic"),
            "2026-11-29T01:00:00.000Z",
        )?;
        let archives = store.list_financial_archives(10)?;
        assert_eq!(archives.len(), 1);
        assert_eq!(archives[0].status, "failed");
        assert_eq!(archives[0].error.as_deref(), Some("synthetic"));
        Ok(())
    }

    #[test]
    fn tasks_round_trip_and_toggle() -> Result<()> {
        let store = store();
        let mut task = NewTask::new(
            "daily kline",
            7709,
            "kline",
            "bars.kline",
            json!({"code": "sz000001"}),
            CollectionMode::Incremental,
        );
        task.overlap_days = 3;
        task.watermark_type = Some("trade_date".to_owned());
        let id = store.create_task(&task)?;

        let loaded = store.get_task(id)?;
        let loaded = match loaded {
            Some(task) => task,
            None => panic!("task must exist"),
        };
        assert_eq!(loaded.name, "daily kline");
        assert_eq!(loaded.port, 7709);
        assert_eq!(loaded.mode, CollectionMode::Incremental);
        assert_eq!(loaded.params["code"], "sz000001");
        assert!(loaded.enabled);

        store.set_task_enabled(id, false)?;
        let loaded = store.get_task(id)?;
        assert_eq!(loaded.map(|task| task.enabled), Some(false));
        assert_eq!(store.list_tasks()?.len(), 1);
        Ok(())
    }

    #[test]
    fn runs_checkpoints_and_watermarks_are_persisted() -> Result<()> {
        let store = store();
        let task = NewTask::new(
            "backfill",
            7709,
            "kline",
            "bars.kline",
            json!({}),
            CollectionMode::Full,
        );
        let task_id = store.create_task(&task)?;
        let run_id = store.start_run(&RunStart {
            task_id,
            trigger: "manual",
            mode: CollectionMode::Full,
            range_start: Some("2026-01-01"),
            range_end: Some("2026-11-28"),
            watermark_before: None,
            resumed_from: None,
        })?;
        store.save_checkpoint(run_id, "shard-1", &json!({"page": 3}), "running", 300)?;
        store.save_checkpoint(run_id, "shard-1", &json!({"page": 4}), "done", 400)?;

        let checkpoints = store.list_checkpoints(run_id)?;
        assert_eq!(checkpoints.len(), 1);
        assert_eq!(checkpoints[0].cursor["page"], 4);
        assert_eq!(checkpoints[0].status, "done");

        store.advance_watermark("kline", "sz000001:day:qfq", "2026-11-27", run_id)?;
        let state = store.get_dataset_state("kline", "sz000001:day:qfq")?;
        let state = match state {
            Some(state) => state,
            None => panic!("dataset state must exist"),
        };
        assert_eq!(state.watermark.as_deref(), Some("2026-11-27"));
        assert_eq!(state.status, "success");
        assert_eq!(state.last_run_id, Some(run_id));

        store.mark_full("kline", "sz000001:day:qfq", run_id, 25)?;
        let state = match store.get_dataset_state("kline", "sz000001:day:qfq")? {
            Some(state) => state,
            None => panic!("dataset state must exist"),
        };
        assert!(state.last_full_at.is_some());
        assert_eq!(state.rows, 25);

        store.finish_run(
            run_id,
            RunStatus::Success,
            400,
            8192,
            None,
            Some("2026-11-27"),
        )?;
        Ok(())
    }

    #[test]
    fn watermark_never_moves_backwards_and_pause_is_not_a_failure() -> Result<()> {
        let store = store();
        let task = NewTask::new(
            "watermark",
            7709,
            "kline",
            "bars.get",
            json!({}),
            CollectionMode::Incremental,
        );
        let task_id = store.create_task(&task)?;
        let run_id = store.start_run(&RunStart {
            task_id,
            trigger: "manual",
            mode: CollectionMode::Incremental,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;

        store.advance_watermark("kline", "port:7709", "2026-11-27", run_id)?;
        // A backfill of an older range must not rewind the incremental cursor.
        store.advance_watermark("kline", "port:7709", "2026-11-20", run_id)?;
        let state = store
            .get_dataset_state("kline", "port:7709")?
            .unwrap_or_else(|| panic!("state must exist"));
        assert_eq!(state.watermark.as_deref(), Some("2026-11-27"));

        // Even a full upsert with an older watermark keeps the newer value.
        let mut stale = state.clone();
        stale.watermark = Some("2026-11-01".to_owned());
        store.upsert_dataset_state(&stale)?;
        let state = store
            .get_dataset_state("kline", "port:7709")?
            .unwrap_or_else(|| panic!("state must exist"));
        assert_eq!(state.watermark.as_deref(), Some("2026-11-27"));

        store.mark_dataset_paused("kline", "port:7709", run_id)?;
        let state = store
            .get_dataset_state("kline", "port:7709")?
            .unwrap_or_else(|| panic!("state must exist"));
        assert_eq!(state.status, "paused");
        assert_eq!(state.consecutive_failures, 0);
        assert_eq!(state.watermark.as_deref(), Some("2026-11-27"));
        Ok(())
    }

    #[test]
    fn coverage_lists_distinct_kline_days_in_range() -> Result<()> {
        let store = store();
        let mut first = bar(12.3);
        first.trade_date = "2026-11-27".to_owned();
        let mut second = bar(12.4);
        second.trade_date = "2026-11-28".to_owned();
        let mut outside = bar(12.5);
        outside.trade_date = "2026-12-01".to_owned();
        store.write_batch(|batch| batch.upsert_klines(&[first, second, outside], Some(1)))?;
        assert_eq!(
            store.distinct_kline_dates("sz000001", "2026-11-01", "2026-11-30")?,
            vec!["2026-11-27".to_owned(), "2026-11-28".to_owned()]
        );
        assert!(store
            .distinct_kline_dates("sh600000", "2026-11-01", "2026-11-30")?
            .is_empty());
        Ok(())
    }

    /// A daily bar, for the bitemporal tests.
    fn bar(close: f64) -> KlineRow {
        KlineRow {
            code: "sz000001".to_owned(),
            source: "tdx".to_owned(),
            period: "day".to_owned(),
            adjust: "qfq".to_owned(),
            trade_date: "2026-11-28".to_owned(),
            open: Some(12.0),
            high: Some(12.5),
            low: Some(11.9),
            close: Some(close),
            volume: Some(1_000.0),
            amount: Some(12_300.0),
        }
    }

    #[test]
    fn identical_rewrites_do_not_create_a_new_bar_version() -> Result<()> {
        let store = store();
        store.write_batch(|batch| batch.upsert_klines(&[bar(12.3)], Some(1)))?;
        store.write_batch(|batch| batch.upsert_klines(&[bar(12.3)], Some(2)))?;
        let history = store.kline_history("sz000001", "2026-11-28")?;
        // This is the property that keeps a nightly full re-collection from
        // doubling the table: same values means the same version, only the
        // run that last confirmed it changes.
        assert_eq!(history.len(), 1, "unchanged values must not open a version");
        assert_eq!(history[0].known_to, None);
        assert_eq!(history[0].run_id, Some(2));

        // The view over the table still answers the ordinary read path.
        let rows = store.list_klines(Some("sz000001"), Some("day"), 10, 0)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].close, Some(12.3));
        Ok(())
    }

    #[test]
    fn a_revision_closes_the_old_version_and_as_of_sees_the_right_one() -> Result<()> {
        let store = store();
        store.write_batch(|batch| batch.upsert_klines(&[bar(12.3)], Some(1)))?;
        let original = store.kline_history("sz000001", "2026-11-28")?;
        assert_eq!(original.len(), 1);
        let first_known_from = original[0].known_from.clone();

        store.write_batch(|batch| batch.upsert_klines(&[bar(13.7)], Some(2)))?;
        let history = store.kline_history("sz000001", "2026-11-28")?;
        assert_eq!(history.len(), 2, "a changed value must open a version");
        let current = history
            .iter()
            .find(|version| version.known_to.is_none())
            .unwrap_or_else(|| panic!("one version must still be open"));
        assert_eq!(current.close, Some(13.7));
        let closed = history
            .iter()
            .find(|version| version.known_to.is_some())
            .unwrap_or_else(|| panic!("the superseded version must be closed"));
        assert_eq!(closed.close, Some(12.3));
        // strictly ordered version chain, even inside one millisecond
        assert!(
            current.known_from > closed.known_from,
            "version chain out of order: current={} closed={}",
            current.known_from,
            closed.known_from
        );

        // As of the moment the original became known, the original is what the
        // backtest must see — this is the entire point of the columns.
        let past = store.kline_as_of("sz000001", "day", "qfq", "2026-11-28", &first_known_from)?;
        assert_eq!(past.and_then(|row| row.close), Some(12.3));
        // And now it sees the revision.
        let now = store.kline_as_of(
            "sz000001",
            "day",
            "qfq",
            "2026-11-28",
            "2030-01-01T00:00:00Z",
        )?;
        assert_eq!(now.and_then(|row| row.close), Some(13.7));

        // The trait is the entry point a replay engine should hold.
        let via_trait =
            PointInTimeReader::bars_as_of(&store, "sz000001", "2026-11-28", &first_known_from)?;
        assert_eq!(via_trait.and_then(|row| row.close), Some(12.3));
        Ok(())
    }

    #[test]
    fn task_update_keeps_enabled_and_delete_cascades_runs() -> Result<()> {
        let store = store();
        let mut task = NewTask::new(
            "edit me",
            7709,
            "kline",
            "bars.kline",
            json!({"code": "sz000001"}),
            CollectionMode::Incremental,
        );
        task.overlap_days = 3;
        let id = store.create_task(&task)?;
        store.set_task_enabled(id, false)?;
        let run_id = store.start_run(&RunStart {
            task_id: id,
            trigger: "manual",
            mode: CollectionMode::Incremental,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;

        let mut edited = NewTask::new(
            "edited",
            7709,
            "quotes",
            "quotes.snapshot",
            json!({"codes": ["sz000001"]}),
            CollectionMode::Full,
        );
        edited.shard_size = 50;
        edited.schedule_kind = "daily".to_owned();
        edited.schedule_expr = Some("09:30".to_owned());
        store.update_task(id, &edited)?;

        let loaded = match store.get_task(id)? {
            Some(task) => task,
            None => panic!("task must exist"),
        };
        assert_eq!(loaded.name, "edited");
        assert_eq!(loaded.dataset, "quotes");
        assert_eq!(loaded.mode, CollectionMode::Full);
        assert_eq!(loaded.shard_size, 50);
        assert_eq!(loaded.schedule_expr.as_deref(), Some("09:30"));
        // An edit must not silently re-enable a paused task.
        assert!(!loaded.enabled);

        // Deleting the task removes its run history through the cascade.
        assert!(store.delete_task(id)?);
        assert!(store.get_task(id)?.is_none());
        assert!(store.recent_runs(10)?.iter().all(|run| run.id != run_id));
        assert!(!store.delete_task(id)?);
        Ok(())
    }

    #[test]
    fn run_progress_heartbeat_updates_running_rows_only() -> Result<()> {
        let store = store();
        let task = NewTask::new(
            "heartbeat",
            7709,
            "kline",
            "bars.kline",
            json!({}),
            CollectionMode::Full,
        );
        let task_id = store.create_task(&task)?;
        let run_id = store.start_run(&RunStart {
            task_id,
            trigger: "manual",
            mode: CollectionMode::Full,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;

        store.touch_run_progress(run_id, 2, 120, 4096)?;
        let running = match store
            .recent_runs(5)?
            .into_iter()
            .find(|run| run.id == run_id)
        {
            Some(run) => run,
            None => panic!("run must exist"),
        };
        assert_eq!(running.status, "running");
        assert_eq!(running.pages, 2);
        assert_eq!(running.rows, 120);

        store.finish_run(run_id, RunStatus::Success, 200, 8192, None, None)?;
        // A heartbeat arriving after completion must not overwrite the totals.
        store.touch_run_progress(run_id, 9, 999, 999_999)?;
        let finished = match store
            .recent_runs(5)?
            .into_iter()
            .find(|run| run.id == run_id)
        {
            Some(run) => run,
            None => panic!("run must exist"),
        };
        assert_eq!(finished.rows, 200);
        assert_eq!(finished.pages, 2);
        Ok(())
    }

    /// Builds a payload shaped like a real gateway response: heavy key
    /// repetition, which is what makes the measured 15-25x ratio real rather
    /// than a property of the test.
    ///
    /// Integers only, on purpose. serde_json does not round-trip every f64
    /// bit-exactly (`11.120000000000001` comes back as `11.12`), and that is a
    /// property of the JSON layer the compression sits under — asserting
    /// byte equality on floats would test serde_json, not the compressor. The
    /// float case is covered separately by comparing compressed and plain
    /// reads against each other.
    fn bulky_payload(points: usize) -> serde_json::Value {
        let series: Vec<serde_json::Value> = (0..points)
            .map(|i| {
                json!({
                    "price": 1000 + i,
                    "volume": 100 + i,
                    "amount": 1000 + i * 10,
                })
            })
            .collect();
        json!({ "code": "sz000001", "period": "day", "points": series })
    }

    #[test]
    fn large_payload_is_compressed_and_reads_back_identical() -> Result<()> {
        let store = store();
        let payload = bulky_payload(400);
        let expected = serde_json::to_string(&payload)?;
        assert!(
            expected.len() > crate::compress::DEFAULT_MIN_BYTES,
            "test payload must clear the compression threshold, got {}",
            expected.len()
        );
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "kline.daily",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &payload,
        })?;

        // The value read back is the contract: compression is an on-disk
        // detail, so anything that survives a round trip through
        // `get_payload` byte-for-byte is correct regardless of the format.
        //
        // Compared as bytes rather than as `Value`: `Value` equality also asks
        // whether `10.0` and `10` are the same number, which is a question
        // about serde_json, not about whether the stored bytes survived.
        let restored = match store.get_payload(1)? {
            Some(value) => value,
            None => panic!("payload 1 must exist"),
        };
        let restored_text = serde_json::to_string(&restored)?;
        if restored_text != expected {
            let pos = restored_text
                .bytes()
                .zip(expected.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            let start = pos.saturating_sub(40);
            let window = |text: &str| text.chars().skip(start).take(90).collect::<String>();
            panic!(
                "round trip changed the payload at byte {pos}\n  stored: ...{}...\n  raw:    ...{}...",
                window(&restored_text),
                window(&expected)
            );
        }

        let stats = store.payload_stats()?;
        assert_eq!(stats.rows, 1);
        assert_eq!(stats.compressed_rows, 1, "large payload was not compressed");
        assert_eq!(stats.pending_rows, 0);
        assert!(
            stats.packed_bytes < stats.logical_bytes,
            "compressed size {} must be below logical {}",
            stats.packed_bytes,
            stats.logical_bytes
        );
        Ok(())
    }

    #[test]
    fn compression_is_transparent_for_float_payloads_too() -> Result<()> {
        let store = store();
        // Floats with no exact binary representation — the case serde_json
        // cannot round-trip bit-exactly. Whatever it does to them, it must do
        // exactly the same thing to a compressed row and a plain one, because
        // the compressor is supposed to be invisible to the read path.
        let points: Vec<serde_json::Value> = (0..300)
            .map(|i| {
                json!({
                    "price": 10.0 + f64::from(i) * 0.01,
                    "volume": 100 + i,
                })
            })
            .collect();
        let payload = json!({ "code": "sz000001", "points": points });
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "kline.daily",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &payload,
        })?;
        assert_eq!(store.payload_stats()?.compressed_rows, 1);
        let compressed = store.get_payload(1)?;

        // Same row, decompressed: this is the real rollback action, not a flag
        // reset, so it is also what proves the stored blob is faithful.
        assert_eq!(store.decompress_payloads(100)?, 1);
        let plain = store.get_payload(1)?;

        assert_eq!(
            compressed, plain,
            "compression changed what the read path sees"
        );
        Ok(())
    }

    #[test]
    fn small_payload_stays_text_and_is_not_retried_forever() -> Result<()> {
        let store = store();
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "quote",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &json!({"price": 10.0}),
        })?;
        let stats = store.payload_stats()?;
        assert_eq!(stats.compressed_rows, 0);
        // Below the threshold means "not worth looking at", not "pending": the
        // maintenance pass filters on size before it filters on the flag.
        assert_eq!(stats.pending_rows, 1);

        let progress = store.compress_payloads(100, 512)?;
        assert_eq!(progress.scanned, 0, "small payload should not be selected");
        assert_eq!(store.get_payload(1)?, Some(json!({"price": 10.0})));
        Ok(())
    }

    #[test]
    fn compress_payloads_converts_legacy_rows_and_is_idempotent() -> Result<()> {
        let store = store();
        let payload = bulky_payload(300);
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "kline.daily",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &payload,
        })?;

        // Reconstruct the pre-v11 shape: plain text in the column, no flag, no
        // size. Decompressing is how a legacy row actually looks, so this
        // exercises the backfill across the same boundary a real upgrade does
        // — a flag reset alone would leave a blob under `enc = 0`, a row shape
        // that never exists in the wild.
        assert_eq!(store.decompress_payloads(100)?, 1);
        let before = store.payload_stats()?;
        assert_eq!(before.compressed_rows, 0);
        assert_eq!(before.pending_rows, 1);

        let first = store.compress_payloads(100, 512)?;
        assert_eq!(first.converted, 1);
        assert!(first.bytes_after < first.bytes_before);
        assert_eq!(store.get_payload(1)?, Some(payload.clone()));

        // Second pass must find nothing: a row that is already compressed has
        // `payload_raw_bytes` set, so the predicate excludes it.
        let second = store.compress_payloads(100, 512)?;
        assert_eq!(second.scanned, 0);
        assert_eq!(second.converted, 0);
        assert_eq!(store.payload_stats()?.pending_rows, 0);
        Ok(())
    }

    #[test]
    fn decompress_restores_text_so_compression_is_reversible() -> Result<()> {
        let store = store();
        let payload = bulky_payload(200);
        let expected = serde_json::to_string(&payload)?;
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "kline.daily",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &payload,
        })?;
        assert_eq!(store.payload_stats()?.compressed_rows, 1);

        let restored = store.decompress_payloads(100)?;
        assert_eq!(restored, 1);
        let stats = store.payload_stats()?;
        assert_eq!(stats.compressed_rows, 0);
        // Back to "never evaluated", not "evaluated and skipped": the size was
        // cleared, so a later pass may compress it again.
        assert_eq!(stats.pending_rows, 1);
        assert_eq!(store.get_payload(1)?, Some(payload));
        let Some(reread) = store.get_payload(1)? else {
            panic!("payload 1 must exist");
        };
        assert_eq!(serde_json::to_string(&reread)?, expected);
        Ok(())
    }

    #[test]
    fn page_stats_report_incremental_vacuum_on_a_fresh_database() -> Result<()> {
        let store = store();
        let stats = store.page_stats()?;
        // 2 = INCREMENTAL, set by `configure()` at open. A file created before
        // that ran keeps returning 0, which is the whole reason the offline
        // tool needs a VACUUM action.
        assert_eq!(
            stats.auto_vacuum, 2,
            "fresh database should use incremental"
        );
        assert!(stats.page_size > 0);
        assert!(stats.page_count > 0);
        assert_eq!(stats.file_bytes(), stats.page_size * stats.page_count);
        Ok(())
    }

    #[test]
    fn integrity_check_returns_ok_on_a_healthy_database() -> Result<()> {
        let store = store();
        assert_eq!(store.integrity_check()?, "ok");
        Ok(())
    }

    #[test]
    fn payload_and_kline_upserts_are_idempotent() -> Result<()> {
        let store = store();
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "quote",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &json!({"price": 10.0}),
        })?;
        store.upsert_payload(&NewPayload {
            run_id: None,
            port: 7709,
            dataset: "quote",
            code: "sz000001",
            trade_date: "2026-11-28",
            params_hash: "hash",
            payload: &json!({"price": 10.5}),
        })?;
        assert_eq!(store.count_payloads()?, 1);

        store.upsert_kline(
            "sz000001",
            "7709",
            "day",
            "qfq",
            "2026-11-28",
            Some(10.0),
            Some(11.0),
            Some(9.5),
            Some(10.5),
            Some(100.0),
            Some(1000.0),
            None,
        )?;
        store.upsert_kline(
            "sz000001",
            "7709",
            "day",
            "qfq",
            "2026-11-28",
            Some(10.0),
            Some(11.2),
            Some(9.5),
            Some(10.8),
            Some(120.0),
            Some(1200.0),
            None,
        )?;
        assert_eq!(store.count_klines()?, 1);

        store.upsert_quote_snapshot(
            &QuoteSnapshotRow {
                code: "sz000001".to_owned(),
                ts: "2026-11-28T09:30:00Z".to_owned(),
                price: Some(10.5),
                pre_close: Some(10.0),
                open: Some(10.1),
                high: Some(10.8),
                low: Some(10.0),
                volume: Some(1000.0),
                amount: Some(10500.0),
            },
            Some(&json!({"bid": [[10.49, 100]]})),
            None,
        )?;
        store.upsert_quote_snapshot(
            &QuoteSnapshotRow {
                code: "sz000001".to_owned(),
                ts: "2026-11-28T09:30:00Z".to_owned(),
                price: Some(10.6),
                pre_close: Some(10.0),
                open: Some(10.1),
                high: Some(10.8),
                low: Some(10.0),
                volume: Some(1100.0),
                amount: Some(11660.0),
            },
            None,
            None,
        )?;
        assert_eq!(store.count_quote_snapshots()?, 1);
        Ok(())
    }

    #[test]
    fn news_channels_articles_and_bodies_round_trip() -> Result<()> {
        let store = store();
        store.upsert_news_channel("tdx", 201, "财经要闻", Some("财经"), true)?;
        store.upsert_news_channel("tdx", 201, "财经要闻（更新）", Some("财经"), true)?;
        let channels = store.list_news_channels(true)?;
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].name, "财经要闻（更新）");

        let mut article = NewsArticleInput::new(
            "news.market",
            "tdx",
            "channel",
            "news:channel:201",
            "news",
            "rec-1",
            "article-1",
            "市场要闻标题",
        );
        article.channel_id = Some(201);
        article.published_at = Some("2026-11-28 09:30:00".to_owned());
        article.summary = Some("摘要".to_owned());
        article.info_src = Some("通达信".to_owned());
        article.content_hash = Some("hash-1".to_owned());

        let id = store.upsert_news_article(&article)?;
        assert_eq!(store.upsert_news_article(&article)?, id);
        assert_eq!(store.count_news_articles()?, 1);
        assert_eq!(store.latest_change_seq()?, 1);

        let mut changed = article.clone();
        changed.title = "市场要闻标题（修订）".to_owned();
        changed.content_hash = Some("hash-2".to_owned());
        assert_eq!(store.upsert_news_article(&changed)?, id);
        assert_eq!(store.count_news_articles()?, 1);
        assert_eq!(store.latest_change_seq()?, 2);

        let loaded = match store.get_news_article_by_key("tdx", "news:channel:201", "article-1")? {
            Some(article) => article,
            None => panic!("news article must exist"),
        };
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.title, "市场要闻标题（修订）");
        assert_eq!(loaded.channel_id, Some(201));
        assert_eq!(store.list_news(Some("news.market"), None, 10)?.len(), 1);
        assert!(store.list_news(Some("news.company"), None, 10)?.is_empty());

        store.upsert_news_body(id, "sjqd", "第一版正文", Some("body-1"), None)?;
        store.upsert_news_body(id, "sjqd", "第二版正文", Some("body-2"), None)?;
        assert_eq!(store.count_news_bodies()?, 1);
        let body = match store.get_news_body(id, "sjqd")? {
            Some(body) => body,
            None => panic!("news body must exist"),
        };
        assert_eq!(body.content, "第二版正文");
        assert_eq!(body.content_hash.as_deref(), Some("body-2"));

        assert_eq!(store.prune_news_before("9999-01-01")?, 1);
        assert_eq!(store.count_news_articles()?, 0);
        assert_eq!(store.count_news_bodies()?, 0);
        Ok(())
    }

    #[test]
    fn news_range_uses_first_seen_day_for_partial_publication_dates() -> Result<()> {
        let store = store();
        let mut article = NewsArticleInput::new(
            "news.company",
            "tdx",
            "company",
            "news:company:000001:digest",
            "digest",
            "rec-partial-date",
            "article-partial-date",
            "只有月日的公司新闻",
        );
        // 部分摘要源只给 MM-DD，无法可靠归入某个年份；区间导出应按首次
        // 发现日期兜底，而不是让这条新闻从所有年度筛选中消失。
        article.published_at = Some("12-01".to_owned());
        store.upsert_news_article(&article)?;
        let loaded = store
            .get_news_article_by_key("tdx", "news:company:000001:digest", "article-partial-date")?
            .ok_or_else(|| StoreError::Invalid("stored article is missing".to_owned()))?;
        let day = &loaded.first_seen_at[..10];

        let rows = store.list_news_page_range(None, None, Some(day), Some(day), 10, 0)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "只有月日的公司新闻");
        Ok(())
    }

    #[test]
    fn news_articles_persist_stock_tags_and_track_changes() -> Result<()> {
        use crate::model::NewsStock;

        let store = store();
        let mut article = NewsArticleInput::new(
            "news.market",
            "cls",
            "telegraph",
            "news:cls:all",
            "telegraph",
            "rec-stock-1",
            "rec-stock-1",
            "半导体板块拉升",
        );
        article.published_at = Some("2026-12-22 09:30:00".to_owned());
        article.stocks = vec![
            NewsStock {
                code: "sh600519".to_owned(),
                name: "贵州茅台".to_owned(),
                change_percent: Some(1.23),
            },
            NewsStock {
                code: "tsla".to_owned(),
                name: "特斯拉".to_owned(),
                change_percent: None,
            },
        ];

        let id = store.upsert_news_article(&article)?;
        let seq = store.latest_change_seq()?;
        assert_eq!(store.upsert_news_article(&article)?, id);
        assert_eq!(store.latest_change_seq()?, seq);

        let loaded = store
            .get_news_article_by_key("cls", "news:cls:all", "rec-stock-1")?
            .ok_or_else(|| StoreError::Invalid("stored article is missing".to_owned()))?;
        assert_eq!(loaded.stocks, article.stocks);

        let mut changed = article.clone();
        changed.stocks = vec![NewsStock {
            code: "sz000001".to_owned(),
            name: "平安银行".to_owned(),
            change_percent: Some(-0.5),
        }];
        assert_eq!(store.upsert_news_article(&changed)?, id);
        assert_eq!(store.latest_change_seq()?, seq + 1);
        let loaded = store
            .get_news_article_by_key("cls", "news:cls:all", "rec-stock-1")?
            .ok_or_else(|| StoreError::Invalid("stored article is missing".to_owned()))?;
        assert_eq!(loaded.stocks, changed.stocks);

        let mut defaulted = NewsArticleInput::new(
            "news.market",
            "cls",
            "telegraph",
            "news:cls:all",
            "telegraph",
            "rec-stock-2",
            "rec-stock-2",
            "无标签电报",
        );
        defaulted.published_at = Some("2026-12-22 09:31:00".to_owned());
        assert!(defaulted.stocks.is_empty());
        store.upsert_news_article(&defaulted)?;
        let empty = store
            .get_news_article_by_key("cls", "news:cls:all", "rec-stock-2")?
            .ok_or_else(|| StoreError::Invalid("stored article is missing".to_owned()))?;
        assert!(empty.stocks.is_empty());

        let mut invalid = article.clone();
        invalid.rec_id = "rec-invalid".to_owned();
        invalid.article_key = "rec-invalid".to_owned();
        invalid.stocks = vec![NewsStock {
            code: " ".to_owned(),
            name: "空代码".to_owned(),
            change_percent: None,
        }];
        assert!(matches!(
            store.upsert_news_article(&invalid),
            Err(StoreError::Invalid(_))
        ));
        Ok(())
    }

    #[test]
    fn upgrading_v25_news_articles_adds_stocks_without_data_loss() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v26-stocks.db");
        let mut article = NewsArticleInput::new(
            "news.market",
            "cls",
            "telegraph",
            "news:cls:all",
            "telegraph",
            "rec-old",
            "rec-old",
            "升级前电报",
        );
        article.published_at = Some("2026-12-22 09:30:00".to_owned());
        {
            let store = Store::open(&path)?;
            store.upsert_news_article(&article)?;
        }
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "ALTER TABLE news_articles DROP COLUMN stocks_json;
                 DELETE FROM schema_migrations WHERE version > 25;
                 PRAGMA user_version = 25;",
            )?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        let loaded = upgraded
            .get_news_article_by_key("cls", "news:cls:all", "rec-old")?
            .ok_or_else(|| StoreError::Invalid("old article is missing".to_owned()))?;
        assert_eq!(loaded.title, "升级前电报");
        assert!(loaded.stocks.is_empty());
        drop(upgraded);
        remove_database(&path);
        Ok(())
    }

    #[test]
    fn change_log_supports_cursor_replay_and_retention() -> Result<()> {
        let store = store();
        let first =
            store.append_change("quote", "sz000001", "upsert", "sz000001", &json!({"v": 1}))?;
        let second =
            store.append_change("quote", "sz000002", "upsert", "sz000002", &json!({"v": 2}))?;
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        assert_eq!(store.latest_change_seq()?, 2);

        let all = store.recent_changes(0, 10)?;
        assert_eq!(all.len(), 2);
        let after = store.recent_changes(first, 10)?;
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].scope_key, "sz000002");

        assert_eq!(store.prune_change_log_keep(1)?, 1);
        let kept = store.recent_changes(0, 10)?;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].seq, second);
        Ok(())
    }

    #[test]
    fn audit_log_round_trips() -> Result<()> {
        let store = store();
        store.append_audit(
            "admin",
            "task.create",
            "task:1",
            &json!({"name": "daily"}),
            Some("127.0.0.1"),
        )?;
        let entries = store.recent_audit(10)?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].actor, "admin");
        assert_eq!(entries[0].action, "task.create");
        assert_eq!(entries[0].detail["name"], "daily");
        Ok(())
    }

    #[test]
    fn backup_contains_committed_state() -> Result<()> {
        let source_path = temp_path("source.db");
        let backup_path = temp_path("backup.db");
        let source = Store::open(&source_path)?;
        source.set_setting("backup.marker", "present")?;
        source.backup_to(&backup_path)?;
        drop(source);

        let backup = Store::open(&backup_path)?;
        assert_eq!(
            backup.get_setting("backup.marker")?,
            Some("present".to_owned())
        );
        drop(backup);

        remove_database(&source_path);
        remove_database(&backup_path);
        Ok(())
    }

    #[test]
    fn restore_replaces_the_target_database() -> Result<()> {
        let backup_path = temp_path("restore-source.db");
        let target_path = temp_path("restore-target.db");
        let source = Store::open(&backup_path)?;
        source.set_setting("restore.marker", "from-backup")?;
        drop(source);

        let target = Store::open(&target_path)?;
        target.set_setting("restore.marker", "old")?;
        drop(target);

        Store::restore_database(&backup_path, &target_path)?;
        let restored = Store::open(&target_path)?;
        assert_eq!(
            restored.get_setting("restore.marker")?,
            Some("from-backup".to_owned())
        );
        drop(restored);

        remove_database(&backup_path);
        remove_database(&target_path);
        Ok(())
    }

    /// The read slots are separate read-only connections, so they must observe
    /// writes committed by the writer connection through WAL.
    #[test]
    fn read_slots_see_rows_committed_after_they_were_opened() -> Result<()> {
        let path = temp_path("read-slots.db");
        let store = Store::open(&path)?;
        assert_eq!(store.count_klines()?, 0);
        store.upsert_kline(
            "sz000001",
            "tdx",
            "day",
            "none",
            "2026-11-28",
            Some(10.0),
            Some(11.0),
            Some(9.5),
            Some(10.5),
            Some(100.0),
            Some(1_000.0),
            None,
        )?;
        assert_eq!(store.count_klines()?, 1);
        assert_eq!(store.list_klines(Some("sz000001"), None, 10, 0)?.len(), 1);
        drop(store);
        remove_database(&path);
        Ok(())
    }

    /// A read must not queue behind an open write transaction. Before the read
    /// slots existed every `SELECT` waited on the writer mutex, which is what
    /// made the console's polling collide with collection.
    #[test]
    fn reads_are_not_blocked_by_an_open_write_transaction() -> Result<()> {
        use std::sync::{mpsc, Arc};
        use std::time::{Duration, Instant};

        let path = temp_path("read-while-writing.db");
        let store = Arc::new(Store::open(&path)?);
        store.upsert_kline(
            "sz000001",
            "tdx",
            "day",
            "none",
            "2026-11-28",
            Some(10.0),
            Some(11.0),
            Some(9.5),
            Some(10.5),
            Some(100.0),
            Some(1_000.0),
            None,
        )?;

        let (ready_tx, ready_rx) = mpsc::channel();
        let writer = Arc::clone(&store);
        let worker = std::thread::spawn(move || {
            writer.write_batch(|_batch| {
                ready_tx.send(()).ok();
                std::thread::sleep(Duration::from_millis(600));
                Ok(())
            })
        });

        match ready_rx.recv() {
            Ok(()) => {}
            Err(error) => panic!("writer never opened its transaction: {error}"),
        }
        let started = Instant::now();
        let rows = store.count_klines()?;
        let elapsed = started.elapsed();
        assert_eq!(rows, 1);
        assert!(
            elapsed < Duration::from_millis(300),
            "read waited {elapsed:?} on the writer transaction"
        );

        match worker.join() {
            Ok(outcome) => outcome?,
            Err(_) => panic!("writer thread panicked"),
        }
        drop(store);
        remove_database(&path);
        Ok(())
    }

    /// Retention deletes filter on `fetched_at` alone. Before v5 the only
    /// payload index was `(dataset, fetched_at)`, whose leftmost column the
    /// delete never binds, so it scanned the table. This pins the plan.
    #[test]
    fn payload_prune_reads_through_the_fetched_at_index() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("prune-plan.db");
        let store = Store::open(&path)?;
        drop(store);

        let conn = Connection::open(&path)?;
        let mut statement = conn.prepare(
            "EXPLAIN QUERY PLAN DELETE FROM collected_payloads WHERE rowid IN \
             (SELECT rowid FROM collected_payloads WHERE fetched_at < ?1 LIMIT ?2)",
        )?;
        let mut rows = statement.query(rusqlite::params!["9999-01-01", 2_000])?;
        let mut plan = String::new();
        while let Some(row) = rows.next()? {
            let detail: String = row.get(3)?;
            plan.push_str(&detail);
            plan.push('\n');
        }
        drop(rows);
        drop(statement);
        drop(conn);
        remove_database(&path);

        assert!(
            plan.contains("idx_payloads_fetched"),
            "prune plan does not use the fetched_at index:\n{plan}"
        );
        Ok(())
    }

    /// Upgrading an existing v4 database must add the v5 index without touching
    /// data. Simulated by rolling `user_version` back and dropping the index.
    #[test]
    fn upgrading_a_v4_database_adds_the_retention_index() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v5.db");
        {
            let store = Store::open(&path)?;
            assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        }
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "DROP INDEX idx_payloads_fetched;
                 DROP TRIGGER trg_runs_status_insert;
                 DROP TRIGGER trg_runs_status_update;
                 ALTER TABLE collection_runs DROP COLUMN total_shards;
                 PRAGMA user_version = 4;",
            )?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        drop(upgraded);

        let conn = Connection::open(&path)?;
        let present: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_payloads_fetched'",
            [],
            |row| row.get(0),
        )?;
        drop(conn);
        remove_database(&path);
        assert_eq!(present, 1);
        Ok(())
    }

    /// The console used to recompute the shard count from the task definition on
    /// every read, so editing a task rewrote the progress denominator of runs
    /// that had already finished. The count is a snapshot now.
    #[test]
    fn begin_run_snapshots_the_shard_count() -> Result<()> {
        let path = temp_path("run-snapshot.db");
        let store = Store::open(&path)?;
        let task_id = store.create_task(&NewTask::new(
            "snapshot",
            7709,
            "kline",
            "bars.kline",
            json!({"code": "sz000001"}),
            CollectionMode::Full,
        ))?;
        let run_id = store.begin_run(
            &RunStart {
                task_id,
                trigger: "manual",
                mode: CollectionMode::Full,
                range_start: None,
                range_end: None,
                watermark_before: None,
                resumed_from: None,
            },
            Some(37),
        )?;
        let runs = store.recent_runs(1)?;
        assert_eq!(runs.first().map(|run| run.id), Some(run_id));
        assert_eq!(runs.first().and_then(|run| run.total_shards), Some(37));
        drop(store);
        remove_database(&path);
        Ok(())
    }

    /// `collection_runs.status` cannot carry a `CHECK` (SQLite has no
    /// `ADD CONSTRAINT`), so the guard is a trigger pair. A typo must fail at
    /// write time instead of becoming a run stuck in an unknown state.
    #[test]
    fn status_guard_rejects_unknown_states() -> Result<()> {
        use rusqlite::{params, Connection};

        let path = temp_path("status-guard.db");
        let store = Store::open(&path)?;
        let task_id = store.create_task(&NewTask::new(
            "guard",
            7709,
            "kline",
            "bars.kline",
            json!({"code": "sz000001"}),
            CollectionMode::Full,
        ))?;
        let run_id = store.start_run(&RunStart {
            task_id,
            trigger: "manual",
            mode: CollectionMode::Full,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;
        {
            let conn = Connection::open(&path)?;
            let rejected_update = conn.execute(
                "UPDATE collection_runs SET status = 'bogus' WHERE id = ?1",
                params![run_id],
            );
            assert!(rejected_update.is_err());
            let rejected_insert = conn.execute(
                "INSERT INTO collection_runs(task_id, \"trigger\", mode, started_at, status) \
                 VALUES (?1, 'manual', 'full', '2026-01-01T00:00:00Z', 'bogus')",
                params![task_id],
            );
            assert!(rejected_insert.is_err());
        }
        // Legal transitions still pass.
        store.finish_run(run_id, RunStatus::Success, 0, 0, None, None)?;
        let runs = store.recent_runs(1)?;
        assert_eq!(runs.first().map(|run| run.status.as_str()), Some("success"));
        drop(store);
        remove_database(&path);
        Ok(())
    }

    /// v6 is the first migration that removes data, so `Store::open` writes a
    /// snapshot next to the database before touching it.
    #[test]
    fn upgrading_a_v5_database_keeps_a_snapshot_and_drops_login_tables() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v6.db");
        {
            let store = Store::open(&path)?;
            assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        }
        {
            // Roll the file back to a v5 shape: no total_shards column, no
            // status triggers, and the legacy login tables still present.
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "CREATE TABLE admin_users (id INTEGER PRIMARY KEY, username TEXT NOT NULL);
                 CREATE TABLE admin_sessions (token TEXT PRIMARY KEY, user_id INTEGER NOT NULL);
                 INSERT INTO admin_users(id, username) VALUES (1, 'legacy');
                 DROP TRIGGER trg_runs_status_insert;
                 DROP TRIGGER trg_runs_status_update;
                 ALTER TABLE collection_runs DROP COLUMN total_shards;
                 PRAGMA user_version = 5;",
            )?;
        }

        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        drop(upgraded);

        let mut backup_name = path.clone().into_os_string();
        backup_name.push(".pre-v5.bak");
        assert!(std::path::PathBuf::from(backup_name).exists());

        let conn = Connection::open(&path)?;
        let legacy_tables: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' \
             AND name IN ('admin_users', 'admin_sessions')",
            [],
            |row| row.get(0),
        )?;
        let has_column: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('collection_runs') WHERE name = 'total_shards'",
            [],
            |row| row.get(0),
        )?;
        drop(conn);
        remove_database(&path);
        assert_eq!(legacy_tables, 0);
        assert_eq!(has_column, 1);
        Ok(())
    }

    /// A database whose `user_version` lags its actual structure must still
    /// upgrade: `ALTER TABLE ADD COLUMN` is not idempotent, so the v6 step is
    /// guarded by a column probe instead of failing with "duplicate column".
    #[test]
    fn migration_tolerates_a_version_that_lags_the_structure() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("stale-version.db");
        {
            let store = Store::open(&path)?;
            assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        }
        {
            // Structure already at v6, version number still at v5.
            let conn = Connection::open(&path)?;
            conn.execute_batch("PRAGMA user_version = 5;")?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        drop(upgraded);
        remove_database(&path);
        Ok(())
    }

    #[test]
    fn batch_append_change_is_visible_to_changes_since() -> Result<()> {
        let store = store();
        store.write_batch(|batch| {
            batch.append_change(
                "quote.snapshot",
                "sz000001",
                "upsert",
                "codes:sz000001",
                &json!({"rows": 1}),
            )?;
            batch.append_change(
                "klines",
                "sz000001",
                "upsert",
                "codes:sz000001",
                &json!({"rows": 2}),
            )
        })?;
        let changes = store.changes_since(0, None, 10)?;
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].dataset, "quote.snapshot");
        assert_eq!(changes[1].seq, changes[0].seq + 1);
        Ok(())
    }

    fn sample_fact(trade_date: &str) -> MarketDailyFact {
        MarketDailyFact {
            trade_date: trade_date.to_owned(),
            up_count: Some(1052),
            down_count: Some(4378),
            limit_up_count: Some(32),
            limit_down_count: Some(16),
            broken_count: Some(21),
            broken_rate: Some(39.62),
            promotion_1to2: Some(0.326),
            promotion_2to3: Some(0.2),
            prev_limit_premium: Some(1.48),
            prev_lianban_premium: Some(2.1),
            max_ladder_height: Some(4),
            big_loss_count: Some(160),
            heat_synthetic: Some(27.0),
            turnover_wan_yi: Some(1.8),
            index_pct: Some(-0.74),
            data_version: "v-test".to_owned(),
            source_run_ids: Some("7".to_owned()),
            available_at: "2026-04-02T07:00:00.000Z".to_owned(),
            captured_at: "2026-04-02T07:05:00.000Z".to_owned(),
        }
    }

    #[test]
    fn market_daily_fact_round_trips_and_is_migrated_with_schema() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        assert!(store.list_market_daily_facts(None, None)?.is_empty());

        store.upsert_market_daily_fact(&sample_fact("2026-04-02"))?;
        store.upsert_market_daily_fact(&sample_fact("2026-04-01"))?;
        store.upsert_market_daily_fact(&MarketDailyFact {
            trade_date: "2026-04-02".to_owned(),
            broken_rate: Some(40.0),
            ..sample_fact("2026-04-02")
        })?;
        let row = store
            .get_market_daily_fact("2026-04-02")?
            .ok_or_else(|| StoreError::Invalid("row missing".to_owned()))?;
        assert_eq!(row.broken_rate, Some(40.0));
        assert_eq!(row.max_ladder_height, Some(4));
        assert_eq!(row.data_version, "v-test");
        let dates: Vec<_> = store
            .list_market_daily_facts(None, None)?
            .into_iter()
            .map(|fact| fact.trade_date)
            .collect();
        assert_eq!(dates, vec!["2026-04-01", "2026-04-02"]);
        let ranged = store.list_market_daily_facts(Some("2026-04-02"), Some("2026-04-02"))?;
        assert_eq!(ranged.len(), 1);
        assert_eq!(ranged[0].trade_date, "2026-04-02");
        Ok(())
    }

    #[test]
    fn market_daily_fact_check_constraints_reject_out_of_range_ratios() -> Result<()> {
        let store = store();
        assert!(store
            .upsert_market_daily_fact(&MarketDailyFact {
                broken_rate: Some(100.1),
                ..sample_fact("2026-04-03")
            })
            .is_err());
        assert!(store
            .upsert_market_daily_fact(&MarketDailyFact {
                promotion_1to2: Some(1.2),
                ..sample_fact("2026-04-03")
            })
            .is_err());
        assert_eq!(store.get_market_daily_fact("2026-04-03")?, None);
        Ok(())
    }

    #[test]
    fn index_daily_bars_filter_code_period_adjust_and_dedupe_by_date() -> Result<()> {
        let store = store();
        for (source, date, low, close) in [
            ("b", "2026-04-01", 9999.0, 9999.0),
            ("a", "2026-04-01", 3000.0, 3050.0),
            ("a", "2026-04-02", 3010.0, 3060.0),
        ] {
            store.upsert_kline(
                "sh000001",
                source,
                "day",
                "none",
                date,
                Some(3005.0),
                Some(3080.0),
                Some(low),
                Some(close),
                Some(1.0),
                Some(2.0),
                None,
            )?;
        }
        // Wrong period, wrong adjust and wrong code must not appear.
        store.upsert_kline(
            "sh000001",
            "a",
            "week",
            "none",
            "2026-04-03",
            None,
            None,
            Some(1.0),
            Some(2.0),
            None,
            None,
            None,
        )?;
        store.upsert_kline(
            "sh000001",
            "a",
            "day",
            "qfq",
            "2026-04-03",
            None,
            None,
            Some(1.0),
            Some(2.0),
            None,
            None,
            None,
        )?;
        store.upsert_kline(
            "sz000001",
            "a",
            "day",
            "none",
            "2026-04-03",
            None,
            None,
            Some(1.0),
            Some(2.0),
            None,
            None,
            None,
        )?;
        let bars = store.list_index_daily_bars("sh000001")?;
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].trade_date, "2026-04-01");
        assert_eq!(bars[0].low, Some(3000.0));
        assert_eq!(bars[0].close, Some(3050.0));
        assert_eq!(bars[1].trade_date, "2026-04-02");
        Ok(())
    }

    fn sample_research_bundle(
        trade_date: &str,
        idempotency_key: Option<&str>,
    ) -> NewResearchBundle {
        let now = "2026-04-02T07:10:00.000Z".to_owned();
        NewResearchBundle {
            run: NewResearchRun {
                trade_date: trade_date.to_owned(),
                decision_digest: "sha256:decision".to_owned(),
                facts_digest: "sha256:facts".to_owned(),
                rule_version: "rules-2026-12-20.1".to_owned(),
                param_version: "params-2026-12-20.1".to_owned(),
                provider: "local_explainer".to_owned(),
                status: "succeeded".to_owned(),
                idempotency_key: idempotency_key.map(str::to_owned),
                error: None,
                created_at: now.clone(),
                finished_at: Some(now.clone()),
            },
            steps: vec![NewResearchStep {
                seq: 1,
                kind: "load_decision".to_owned(),
                status: "succeeded".to_owned(),
                summary: "读取决策".to_owned(),
                created_at: now.clone(),
            }],
            report: NewResearchReport {
                trade_date: trade_date.to_owned(),
                decision_digest: "sha256:decision".to_owned(),
                title: "规则解释稿".to_owned(),
                summary: "修复阶段".to_owned(),
                body: "正文".to_owned(),
                disclaimer: "只解释规则，不下单".to_owned(),
                created_at: now.clone(),
            },
            claims: vec![NewResearchClaim {
                seq: 1,
                claim_type: "observation".to_owned(),
                text: "当前处于修复阶段".to_owned(),
                citations_json: r#"["rule:R-M-05"]"#.to_owned(),
                verdict: "supported".to_owned(),
                created_at: now.clone(),
            }],
            tool_calls: vec![NewResearchToolCall {
                seq: 1,
                tool: "decision.read".to_owned(),
                args_json: r#"{"trade_date":"2026-04-02"}"#.to_owned(),
                result_digest: Some("sha256:decision".to_owned()),
                status: "succeeded".to_owned(),
                error: None,
                created_at: now,
            }],
        }
    }

    #[test]
    fn research_bundle_is_append_only_and_idempotent() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        let first_id =
            store.insert_research_bundle(&sample_research_bundle("2026-04-02", Some("req-1")))?;
        assert!(store
            .insert_research_bundle(&sample_research_bundle("2026-04-02", Some("req-1")))
            .is_err());
        let second_id =
            store.insert_research_bundle(&sample_research_bundle("2026-04-02", None))?;
        assert!(second_id > first_id);

        let run = store
            .get_research_run(first_id)?
            .ok_or_else(|| StoreError::Invalid("run missing".to_owned()))?;
        assert_eq!(run.trade_date, "2026-04-02");
        assert_eq!(run.provider, "local_explainer");
        assert_eq!(run.status, "succeeded");
        assert_eq!(run.idempotency_key.as_deref(), Some("req-1"));
        assert_eq!(
            store
                .get_research_run_by_idempotency_key("req-1")?
                .map(|row| row.id),
            Some(first_id)
        );
        let report = store
            .get_research_report(first_id)?
            .ok_or_else(|| StoreError::Invalid("report missing".to_owned()))?;
        assert_eq!(report.summary, "修复阶段");
        assert_eq!(store.list_research_steps(first_id)?.len(), 1);
        assert_eq!(store.list_research_claims(first_id)?.len(), 1);
        assert_eq!(store.list_research_tool_calls(first_id)?.len(), 1);
        let runs = store.list_research_runs(Some("2026-04-02"), 10)?;
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id, second_id);
        assert_eq!(runs[1].id, first_id);
        assert!(store.list_research_runs(Some("2026-04-03"), 10)?.is_empty());
        Ok(())
    }

    #[test]
    fn decision_replays_are_append_only_and_listed_newest_first() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        let first = store.insert_decision_replay(&NewDecisionReplay {
            from_date: "2026-04-01".to_owned(),
            to_date: "2026-04-02".to_owned(),
            pre_registration: "预期看到修复阶段占优；异常=出现未来函数或收益口径混算".to_owned(),
            rule_version: "rules-2026-12-20.1".to_owned(),
            param_version: "params-2026-12-20.1".to_owned(),
            result_json: r#"{"header":"纸面回放 / 自洽性检验，不构成策略收益证明"}"#.to_owned(),
            created_at: "2026-04-03T00:00:00.000Z".to_owned(),
        })?;
        let second = store.insert_decision_replay(&NewDecisionReplay {
            from_date: "2026-04-01".to_owned(),
            to_date: "2026-04-01".to_owned(),
            pre_registration: "样本更短的敏感性检查".to_owned(),
            rule_version: "rules-2026-12-20.1".to_owned(),
            param_version: "params-2026-12-20.1".to_owned(),
            result_json: "{}".to_owned(),
            created_at: "2026-04-03T00:01:00.000Z".to_owned(),
        })?;
        assert!(second > first);
        let row = store
            .get_decision_replay(first)?
            .ok_or_else(|| StoreError::Invalid("replay missing".to_owned()))?;
        assert_eq!(
            row.pre_registration,
            "预期看到修复阶段占优；异常=出现未来函数或收益口径混算"
        );
        let rows = store.list_decision_replays(10)?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, second);
        assert_eq!(rows[1].id, first);
        assert_eq!(store.list_decision_replays(1)?.len(), 1);
        assert!(store.get_decision_replay(99_999)?.is_none());
        Ok(())
    }

    #[test]
    fn paper_positions_round_trip_by_trade_date_and_reject_duplicates() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        let first = NewPaperPosition {
            trade_date: "2026-04-02".to_owned(),
            code: "sh600519".to_owned(),
            name: "贵州茅台".to_owned(),
            theme: "白酒".to_owned(),
            weight_pct: 20.0,
            note: "示例".to_owned(),
            created_at: "2026-04-02T08:00:00.000Z".to_owned(),
            updated_at: "2026-04-02T08:00:00.000Z".to_owned(),
        };
        let first_id = store.insert_paper_position(&first)?.ok_or_else(|| {
            crate::StoreError::Invalid("first paper position not inserted".to_owned())
        })?;
        let second = NewPaperPosition {
            trade_date: "2026-04-02".to_owned(),
            code: "sz000001".to_owned(),
            name: "平安银行".to_owned(),
            theme: "银行".to_owned(),
            weight_pct: 35.0,
            note: String::new(),
            created_at: "2026-04-02T08:01:00.000Z".to_owned(),
            updated_at: "2026-04-02T08:01:00.000Z".to_owned(),
        };
        let second_id = store.insert_paper_position(&second)?.ok_or_else(|| {
            crate::StoreError::Invalid("second paper position not inserted".to_owned())
        })?;
        assert!(store.insert_paper_position(&first)?.is_none());
        assert!(store
            .insert_paper_position(&NewPaperPosition {
                trade_date: "2026-04-03".to_owned(),
                ..first.clone()
            })?
            .is_some());

        let rows = store.list_paper_positions("2026-04-02")?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].code, "sz000001");
        assert_eq!(rows[1].code, "sh600519");

        let updated = PaperPositionUpdate {
            id: first_id,
            trade_date: "2026-04-02".to_owned(),
            code: "sh600519".to_owned(),
            name: "贵州茅台".to_owned(),
            theme: "消费".to_owned(),
            weight_pct: 40.0,
            note: "调高".to_owned(),
            updated_at: "2026-04-02T09:00:00.000Z".to_owned(),
        };
        assert!(store.update_paper_position(&updated)?);
        let loaded = store
            .get_paper_position(first_id)?
            .ok_or_else(|| crate::StoreError::Invalid("paper position missing".to_owned()))?;
        assert_eq!(loaded.weight_pct, 40.0);
        assert_eq!(loaded.theme, "消费");
        assert!(!store.update_paper_position(&PaperPositionUpdate {
            code: "sz000001".to_owned(),
            ..updated
        })?);
        assert!(store.delete_paper_position(second_id)?);
        assert!(!store.delete_paper_position(second_id)?);
        assert_eq!(store.list_paper_positions("2026-04-02")?.len(), 1);
        assert!(store.get_paper_position(second_id)?.is_none());
        Ok(())
    }

    #[test]
    fn decision_briefs_deduplicate_by_kind_date_and_versions() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        let brief = NewDecisionBrief {
            kind: "post_close".to_owned(),
            brief_date: "2026-04-02".to_owned(),
            decision_trade_date: "2026-04-02".to_owned(),
            rule_version: "rules-2026-12-20.1".to_owned(),
            param_version: "params-2026-12-20.1".to_owned(),
            title: "2026-04-02 盘后复盘简报（本地确定性）".to_owned(),
            body: "只复述规则输出".to_owned(),
            disclaimer: "不构成投资建议".to_owned(),
            source: "local_deterministic".to_owned(),
            provider: "local_deterministic".to_owned(),
            citations_json: "[]".to_owned(),
            created_at: "2026-04-02T16:00:00.000Z".to_owned(),
        };
        let (first, created) = store.insert_decision_brief(&brief)?;
        assert!(created);
        let (again, created_again) = store.insert_decision_brief(&brief)?;
        assert_eq!(again, first);
        assert!(!created_again);
        let external = NewDecisionBrief {
            provider: "openai_compatible".to_owned(),
            source: "openai_compatible".to_owned(),
            citations_json: "[\"rule:R-E-01\"]".to_owned(),
            ..brief.clone()
        };
        let (external_id, external_created) = store.insert_decision_brief(&external)?;
        assert!(external_created && external_id > first);
        let loaded = store
            .get_decision_brief(external_id)?
            .ok_or_else(|| StoreError::Invalid("external brief missing".to_owned()))?;
        assert_eq!(loaded.provider, "openai_compatible");
        assert_eq!(loaded.citations, vec!["rule:R-E-01".to_owned()]);
        let pre_open = NewDecisionBrief {
            kind: "pre_open".to_owned(),
            brief_date: "2026-04-03".to_owned(),
            decision_trade_date: "2026-04-02".to_owned(),
            title: "2026-04-03 盘前简报（本地确定性）".to_owned(),
            created_at: "2026-04-03T00:00:00.000Z".to_owned(),
            ..brief.clone()
        };
        let (second, created_second) = store.insert_decision_brief(&pre_open)?;
        assert!(created_second && second > first);
        let row = store
            .get_decision_brief(first)?
            .ok_or_else(|| StoreError::Invalid("brief missing".to_owned()))?;
        assert_eq!(row.kind, "post_close");
        let all = store.list_decision_briefs(None, 10)?;
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, second);
        let post = store.list_decision_briefs(Some("post_close"), 10)?;
        assert_eq!(post.len(), 2);
        assert!(store.list_decision_briefs(Some("unknown"), 10)?.is_empty());
        assert!(store.get_decision_brief(99_999)?.is_none());
        Ok(())
    }

    #[test]
    fn upgrading_v24_briefs_adds_provider_and_citations_without_data_loss() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v25.db");
        {
            let store = Store::open(&path)?;
            assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        }
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "DROP TABLE decision_briefs;
                 CREATE TABLE decision_briefs (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     kind TEXT NOT NULL CHECK (kind IN ('post_close', 'pre_open')),
                     brief_date TEXT NOT NULL,
                     decision_trade_date TEXT NOT NULL,
                     rule_version TEXT NOT NULL,
                     param_version TEXT NOT NULL,
                     title TEXT NOT NULL,
                     body TEXT NOT NULL,
                     disclaimer TEXT NOT NULL,
                     source TEXT NOT NULL,
                     created_at TEXT NOT NULL,
                     UNIQUE(kind, brief_date, decision_trade_date, rule_version, param_version)
                 );
                 INSERT INTO decision_briefs
                     (kind, brief_date, decision_trade_date, rule_version, param_version,
                      title, body, disclaimer, source, created_at)
                 VALUES ('post_close', '2026-04-02', '2026-04-02', 'r1', 'p1',
                         'old title', 'old body', 'old disclaimer', 'local_deterministic',
                         '2026-04-02T08:00:00.000Z');
                 PRAGMA user_version = 24;",
            )?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        let rows = upgraded.list_decision_briefs(None, 10)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "old title");
        assert_eq!(rows[0].provider, "local_deterministic");
        assert!(rows[0].citations.is_empty());
        drop(upgraded);
        remove_database(&path);
        Ok(())
    }

    #[test]
    fn llm_call_log_tracks_usage_without_prompt_or_key_columns() -> Result<()> {
        let store = store();
        let entry = NewLlmCallLog {
            task: "research.explain".to_owned(),
            provider: "openai_compatible".to_owned(),
            model: "mock-model".to_owned(),
            prompt_version: "v1".to_owned(),
            status: "ok".to_owned(),
            error_code: None,
            prompt_tokens: 100,
            completion_tokens: 50,
            total_tokens: 150,
            duration_ms: 25,
            created_at: "2026-04-02T07:00:00.000Z".to_owned(),
        };
        store.insert_llm_call_log(&entry)?;
        let usage = store.llm_usage_since("2026-04-02T00:00:00.000Z")?;
        assert_eq!(usage.calls, 1);
        assert_eq!(usage.prompt_tokens, 100);
        assert_eq!(usage.completion_tokens, 50);
        assert_eq!(usage.total_tokens, 150);
        assert_eq!(store.llm_usage_since("2026-04-03T00:00:00.000Z")?.calls, 0);
        let logs = store.list_llm_call_logs(10)?;
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].task, "research.explain");
        Ok(())
    }

    #[test]
    fn layer_facts_v22_theme_code_and_range_queries() -> Result<()> {
        let store = store();
        assert_eq!(store.schema_version()?, crate::schema::SCHEMA_VERSION);
        let stock = StockLimitDailyFact {
            trade_date: "2026-04-02".to_owned(),
            code: "sh600001".to_owned(),
            theme_code: Some("2817".to_owned()),
            limit_status: "sealed".to_owned(),
            limit_streak: Some(2),
            ladder_level: Some(2),
            limit_up_count: Some(1),
            seal_amount: Some(1000.0),
            seal_to_float: Some(1.0),
            year_limit_up_days: Some(3),
            alignment: Some("same_day".to_owned()),
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: "2026-04-02T07:00:00Z".to_owned(),
            captured_at: "2026-04-02T07:00:00Z".to_owned(),
        };
        store.upsert_stock_limit_daily_fact(&stock)?;
        let listed = store.list_stock_limit_daily_facts("2026-04-01")?;
        assert!(listed.is_empty());
        let listed = store.list_stock_limit_daily_facts("2026-04-02")?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].theme_code.as_deref(), Some("2817"));

        for (date, code) in [
            ("2026-04-01", "T1"),
            ("2026-04-02", "T2"),
            ("2026-04-03", "T1"),
        ] {
            store.upsert_theme_daily_fact(&ThemeDailyFact {
                trade_date: date.to_owned(),
                theme_code: code.to_owned(),
                theme_name: format!("题材{code}"),
                member_count: Some(10),
                limit_up_count: Some(2),
                lianban_count: Some(1),
                highest_ladder_level: Some(2),
                total_seal_amount: Some(1.0),
                turnover_wan_yi: Some(0.2),
                limit_up_reason: None,
                data_version: "fixture".to_owned(),
                source_run_ids: None,
                available_at: format!("{date}T07:00:00Z"),
                captured_at: format!("{date}T07:00:00Z"),
            })?;
        }
        let range = store.list_theme_daily_facts_range(Some("2026-04-02"), Some("2026-04-02"))?;
        assert_eq!(range.len(), 1);
        assert_eq!(range[0].trade_date, "2026-04-02");
        let dates = store.list_layer_fact_dates(Some("2026-04-01"), Some("2026-04-02"))?;
        assert_eq!(
            dates,
            vec!["2026-04-01".to_owned(), "2026-04-02".to_owned()]
        );
        assert_eq!(
            store.latest_layer_fact_date()?,
            Some("2026-04-03".to_owned())
        );
        Ok(())
    }

    #[test]
    fn news_media_cache_round_trips_and_evicts_oldest() -> Result<()> {
        let store = store();
        store.put_news_media_cache("hash-a", "https://img.cls.cn/a.png", "image/png", b"aaa")?;
        store.put_news_media_cache("hash-b", "https://img.cls.cn/b.png", "image/jpeg", b"bbbb")?;
        let hit = store
            .get_news_media_cache("hash-a")?
            .ok_or_else(|| StoreError::Invalid("cached media missing".to_owned()))?;
        assert_eq!(hit.url, "https://img.cls.cn/a.png");
        assert_eq!(hit.content_type, "image/png");
        assert_eq!(hit.byte_size, 3);
        assert_eq!(hit.data, b"aaa");
        assert!(!hit.fetched_at.is_empty());
        assert!(store.get_news_media_cache("missing")?.is_none());

        store.put_news_media_cache_with_limits(
            "hash-c",
            "https://img.cls.cn/c.png",
            "image/gif",
            b"ccccc",
            2,
            10,
        )?;
        assert!(store.get_news_media_cache("hash-a")?.is_none());
        assert!(store.get_news_media_cache("hash-b")?.is_some());
        assert!(store.get_news_media_cache("hash-c")?.is_some());

        // Overwriting a key replaces bytes and does not count twice.
        store.put_news_media_cache_with_limits(
            "hash-b",
            "https://img.cls.cn/b.png",
            "image/webp",
            b"b",
            2,
            10,
        )?;
        let updated = store
            .get_news_media_cache("hash-b")?
            .ok_or_else(|| StoreError::Invalid("updated media missing".to_owned()))?;
        assert_eq!(updated.content_type, "image/webp");
        assert_eq!(updated.data, b"b");

        assert!(store
            .put_news_media_cache_with_limits(
                "empty",
                "https://img.cls.cn/e.png",
                "image/png",
                b"",
                2,
                10
            )
            .is_err());
        assert!(store
            .put_news_media_cache_with_limits(
                "huge",
                "https://img.cls.cn/h.png",
                "image/png",
                b"12345",
                2,
                4
            )
            .is_err());
        Ok(())
    }

    #[test]
    fn cninfo_companies_announcements_and_cache_roundtrip() -> Result<()> {
        let store = store();
        let company = CninfoCompanyRow {
            code: "000001".to_owned(),
            name: "平安银行".to_owned(),
            pinyin: "payh".to_owned(),
            category: "A股".to_owned(),
            org_id: "gssz0000001".to_owned(),
            exchange: "szse".to_owned(),
            delisted: false,
            updated_at: String::new(),
        };
        store.upsert_cninfo_company(&company)?;
        assert_eq!(store.cninfo_company_count()?, 1);
        let loaded = store
            .get_cninfo_company("000001")?
            .ok_or_else(|| StoreError::Invalid("company missing".to_owned()))?;
        assert_eq!(loaded.name, "平安银行");
        assert_eq!(loaded.exchange, "szse");
        assert_eq!(store.list_cninfo_companies(Some("平安"), 10)?.len(), 1);
        assert_eq!(store.list_cninfo_companies(Some("payh"), 10)?.len(), 1);
        assert_eq!(store.list_cninfo_companies(Some("%"), 10)?.len(), 0);

        let row = CninfoAnnouncementRow {
            announcement_id: "1225724977".to_owned(),
            code: "000001".to_owned(),
            sec_name: "平安银行".to_owned(),
            org_id: "gssz0000001".to_owned(),
            title: "投资者关系活动记录表".to_owned(),
            published_at: "2026-12-15 00:00:00".to_owned(),
            timestamp_ms: 1_797_264_000_000,
            category: Some("定期报告".to_owned()),
            column_id: Some("09020202".to_owned()),
            page_column: Some("SZZB".to_owned()),
            announcement_type: Some("01010501".to_owned()),
            pdf_url: Some(
                "https://static.cninfo.com.cn/finalpage/2026-12-15/1225724977.PDF".to_owned(),
            ),
            detail_url: "https://www.cninfo.com.cn/new/disclosure/detail?announcementId=1225724977"
                .to_owned(),
            adjunct_size: Some(216),
            adjunct_type: Some("PDF".to_owned()),
            content_hash: None,
            first_seen_at: String::new(),
            last_seen_at: String::new(),
            run_id: None,
        };
        let stats = store.upsert_cninfo_announcements(std::slice::from_ref(&row))?;
        assert_eq!(stats.inserted, 1);
        let stats = store.upsert_cninfo_announcements(std::slice::from_ref(&row))?;
        assert_eq!(stats.unchanged, 1);
        let mut changed = row.clone();
        changed.title = "更新后的公告标题".to_owned();
        let stats = store.upsert_cninfo_announcements(&[changed.clone()])?;
        assert_eq!(stats.updated, 1);
        let loaded = store
            .get_cninfo_announcement("1225724977")?
            .ok_or_else(|| StoreError::Invalid("announcement missing".to_owned()))?;
        assert_eq!(loaded.title, "更新后的公告标题");
        let filter = CninfoAnnouncementFilter {
            code: Some("000001".to_owned()),
            keyword: Some("公告".to_owned()),
            category: Some("定期报告".to_owned()),
            from: Some("2026-12-01".to_owned()),
            to: Some("2026-12-31".to_owned()),
            limit: 20,
            offset: 0,
            ..CninfoAnnouncementFilter::default()
        };
        assert_eq!(store.count_cninfo_announcements(&filter)?, 1);
        assert_eq!(store.list_cninfo_announcements(&filter)?.len(), 1);
        assert_eq!(
            store.count_cninfo_announcements(&CninfoAnnouncementFilter {
                code: Some("600519".to_owned()),
                ..CninfoAnnouncementFilter::default()
            })?,
            0
        );

        let cache = CninfoDocumentCacheEntry {
            announcement_id: "1225724977".to_owned(),
            url: "https://static.cninfo.com.cn/finalpage/2026-12-15/1225724977.PDF".to_owned(),
            content_type: "application/pdf".to_owned(),
            byte_size: 5,
            data: b"%PDF-".to_vec(),
            fetched_at: String::new(),
        };
        store.put_cninfo_document_cache(&cache)?;
        let loaded = store
            .get_cninfo_document_cache("1225724977")?
            .ok_or_else(|| StoreError::Invalid("cache missing".to_owned()))?;
        assert_eq!(loaded.data, b"%PDF-");
        assert_eq!(store.cninfo_cache_stats()?, (1, 5));
        Ok(())
    }

    #[test]
    fn cninfo_irm_profile_and_datacenter_roundtrip() -> Result<()> {
        let store = store();
        let question = CninfoIrmQuestionRow {
            question_id: "q1".to_owned(),
            code: "000001".to_owned(),
            sec_name: "平安银行".to_owned(),
            question: "分红计划如何？".to_owned(),
            answer: "请关注公告。".to_owned(),
            answered: true,
            asked_at: "2026-12-20 10:00:00".to_owned(),
            answered_at: "2026-12-21 09:00:00".to_owned(),
            asked_ms: 1_797_264_000_000,
            answered_ms: 1_797_272_400_000,
            source_url: "https://irm.cninfo.com.cn/ircs/question/questionDetail?questionId=q1"
                .to_owned(),
            first_seen_at: String::new(),
            last_seen_at: String::new(),
            run_id: None,
        };
        let stats = store.upsert_cninfo_irm_questions(std::slice::from_ref(&question))?;
        assert_eq!(stats.inserted, 1);
        let stats = store.upsert_cninfo_irm_questions(std::slice::from_ref(&question))?;
        assert_eq!(stats.unchanged, 1);
        let mut changed = question.clone();
        changed.answer = "已回复：详见公告。".to_owned();
        let stats = store.upsert_cninfo_irm_questions(&[changed])?;
        assert_eq!(stats.updated, 1);
        assert_eq!(store.cninfo_irm_question_count()?, 1);
        let loaded = store
            .get_cninfo_irm_question("q1")?
            .ok_or_else(|| StoreError::Invalid("IRM question missing".to_owned()))?;
        assert_eq!(loaded.answer, "已回复：详见公告。");
        let filter = CninfoIrmQuestionFilter {
            code: Some("000001".to_owned()),
            keyword: Some("公告".to_owned()),
            answered: Some(true),
            from: Some("2026-12-01".to_owned()),
            to: Some("2026-12-31".to_owned()),
            limit: 20,
            offset: 0,
        };
        assert_eq!(store.count_cninfo_irm_questions(&filter)?, 1);
        assert_eq!(store.list_cninfo_irm_questions(&filter)?.len(), 1);
        assert_eq!(
            store.count_cninfo_irm_questions(&CninfoIrmQuestionFilter {
                answered: Some(false),
                ..CninfoIrmQuestionFilter::default()
            })?,
            0
        );

        let profile = CninfoCompanyProfileRow {
            code: "000001".to_owned(),
            name: "平安银行".to_owned(),
            short_name: "平安银行".to_owned(),
            full_name: "平安银行股份有限公司".to_owned(),
            org_id: "gssz0000001".to_owned(),
            stock_type: "S".to_owned(),
            industry: "货币金融服务".to_owned(),
            market: "深交所主板".to_owned(),
            website: "https://bank.example".to_owned(),
            email: "ir@example.com".to_owned(),
            phone: "0755-1".to_owned(),
            address: "深圳".to_owned(),
            office_address: "深圳福田".to_owned(),
            business_scope: "吸收公众存款".to_owned(),
            company_intro: "公司简介".to_owned(),
            main_business: "银行业务".to_owned(),
            registered_capital: "1940591.8".to_owned(),
            founded_at: "1987-12-22".to_owned(),
            listed_at: "1991-04-03".to_owned(),
            legal_representative: "周强".to_owned(),
            chairman: "谢永林".to_owned(),
            controller: "中国平安".to_owned(),
            concepts: "沪深300".to_owned(),
            region: String::new(),
            raw_introduction: "{}".to_owned(),
            updated_at: String::new(),
        };
        store.upsert_cninfo_company_profile(&profile)?;
        let loaded = store
            .get_cninfo_company_profile("000001")?
            .ok_or_else(|| StoreError::Invalid("profile missing".to_owned()))?;
        assert_eq!(loaded.full_name, "平安银行股份有限公司");
        assert_eq!(store.cninfo_profile_count()?, 1);

        let rows = vec![
            CninfoDataCenterRecordRow {
                code: "000001".to_owned(),
                dataset: "dividend".to_owned(),
                record_key: "dividend:0".to_owned(),
                period: "2026-09-23".to_owned(),
                payload_json: r#"{"f007V":"10派2.49元(含税)"}"#.to_owned(),
                updated_at: String::new(),
            },
            CninfoDataCenterRecordRow {
                code: "000001".to_owned(),
                dataset: "dividend".to_owned(),
                record_key: "dividend:1".to_owned(),
                period: "2026-06-11".to_owned(),
                payload_json: r#"{"f007V":"10派3.6元(含税)"}"#.to_owned(),
                updated_at: String::new(),
            },
        ];
        assert_eq!(
            store.replace_cninfo_datacenter_records("000001", "dividend", &rows)?,
            2
        );
        let loaded = store.list_cninfo_datacenter_records("000001", "dividend")?;
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].period, "2026-09-23");
        let sync = store
            .get_cninfo_datacenter_sync("000001", "dividend")?
            .ok_or_else(|| StoreError::Invalid("sync missing".to_owned()))?;
        assert_eq!(sync.record_count, 2);
        assert_eq!(store.cninfo_datacenter_record_count()?, 2);
        assert_eq!(
            store.replace_cninfo_datacenter_records("000001", "dividend", &rows[..1])?,
            1
        );
        assert_eq!(
            store
                .list_cninfo_datacenter_records("000001", "dividend")?
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn f10_governance_holdings_allotment_and_raw_rows_round_trip() -> Result<()> {
        let store = store();
        store.upsert_stock_violation(&StockViolationRow {
            code: "sz000034".to_owned(),
            row_key: "rec_id:1002115".to_owned(),
            detail_id: Some("1002115".to_owned()),
            filing_date: Some("2025-07-03".to_owned()),
            progress: Some("案情进展".to_owned()),
            penalty_decision: Some("处罚决定".to_owned()),
            penalty_published_date: Some("2025-07-10".to_owned()),
            case_type: Some("立案类型".to_owned()),
            extension: None,
            query_key: "q1:aa".to_owned(),
            source: "f10.governance:wgcl".to_owned(),
            fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"T003":"2025-07-03"}"#.to_owned(),
        })?;
        store.upsert_stock_guarantee(&StockGuaranteeRow {
            code: "sz000034".to_owned(),
            row_key: "rs0:r0".to_owned(),
            report_date: Some("2025-12-31".to_owned()),
            guarantor: Some("担保方".to_owned()),
            guaranteed_party: Some("被担保方".to_owned()),
            amount: Some(1234.5),
            currency: Some("人民币".to_owned()),
            guarantee_type: Some("连带责任".to_owned()),
            completed_text: Some("否".to_owned()),
            related_party_text: Some("是".to_owned()),
            actual_date: Some("2025-06-01".to_owned()),
            term: Some("3年".to_owned()),
            query_key: "q1:bb".to_owned(),
            source: "f10.governance:dbmx".to_owned(),
            fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"N001":"20251231"}"#.to_owned(),
        })?;
        store.upsert_stock_northbound_holding(&StockNorthboundHoldingRow {
            code: "sz000034".to_owned(),
            metric_date: "2026-03-31".to_owned(),
            holding_pct: Some(0.63),
            holding_shares: Some(4_604_186.0),
            change_shares: Some(-1_960_712.0),
            change_pct: Some(-29.8666),
            close_price: Some(33.37),
            query_key: "q1:cc".to_owned(),
            source: "f10.northbound_holding:bszj".to_owned(),
            fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"N001":"20260331"}"#.to_owned(),
        })?;
        store.upsert_stock_allotment_date(&StockAllotmentDateRow {
            code: "sz000034".to_owned(),
            allotment_date: "2016-03-01".to_owned(),
            query_key: "q1:dd".to_owned(),
            source: "f10.allotment_details:zfpg_bgq".to_owned(),
            fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"rq":"2016-03-01"}"#.to_owned(),
        })?;
        store.upsert_stock_allotment_detail(&StockAllotmentDetailRow {
            code: "sz000034".to_owned(),
            allotment_date: "2016-03-01".to_owned(),
            row_key: "id:7".to_owned(),
            institution_name: Some("获配机构".to_owned()),
            shareholder_id: Some("股东ID".to_owned()),
            detail_param: Some("详情参数".to_owned()),
            detail_flag: Some("标记".to_owned()),
            allotted_shares: Some(1_000_000.0),
            subscribed_shares: Some(1_200_000.0),
            allotted_amount: Some(12_345_678.0),
            lockup_months: Some(6),
            institution_type: Some("机构类型".to_owned()),
            unlock_date: Some("2016-09-01".to_owned()),
            query_key: "q1:ee".to_owned(),
            source: "f10.allotment_details:zfpg".to_owned(),
            fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"rq":"2016-03-01"}"#.to_owned(),
        })?;
        store.upsert_stock_index_change(&StockIndexChangeRow {
            code: "sz000034".to_owned(),
            row_key: "rs0:r0".to_owned(),
            announce_date: Some("2026-05-01".to_owned()),
            direction: Some("调入".to_owned()),
            index_name: Some("沪深300".to_owned()),
            announce_day_pct: Some(1.2),
            adjust_date: Some("2026-06-15".to_owned()),
            adjust_day_pct: Some(-0.5),
            query_key: "q1:ff".to_owned(),
            source: "f10.company_profile:9".to_owned(),
            fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"N001":"20260501"}"#.to_owned(),
        })?;
        for (ordinal, query_key) in [(0_i64, "q1:one"), (1_i64, "q1:one"), (0_i64, "q1:two")] {
            store.upsert_stock_f10_raw_row(&StockF10RawRow {
                code: "sz000034".to_owned(),
                entry: "CWServ.tdxf10_gg_zbyz".to_owned(),
                section: "gqzr".to_owned(),
                query_key: query_key.to_owned(),
                result_set: 0,
                row_ordinal: ordinal,
                row_key: "r:dup".to_owned(),
                columns_json: r#"["T001"]"#.to_owned(),
                row_cells_json: None,
                row_json: r#"{"T001":"原值"}"#.to_owned(),
                source: "f10.governance:gqzr".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: Some(1),
            })?;
        }

        assert_eq!(store.list_stock_violations("sz000034", 10, 0)?.len(), 1);
        assert_eq!(
            store.list_stock_violations("sz000034", 10, 0)?[0]
                .detail_id
                .as_deref(),
            Some("1002115")
        );
        assert_eq!(store.list_stock_guarantees("sz000034", 10, 0)?.len(), 1);
        assert_eq!(
            store.list_stock_northbound_holdings("sz000034", 10, 0)?[0].close_price,
            Some(33.37)
        );
        assert_eq!(
            store.list_stock_allotment_dates("sz000034", 10, 0)?[0].allotment_date,
            "2016-03-01"
        );
        assert_eq!(
            store.list_stock_allotment_details("sz000034", 10, 0)?[0].lockup_months,
            Some(6)
        );
        assert_eq!(
            store.list_stock_index_changes("sz000034", 10, 0)?[0]
                .direction
                .as_deref(),
            Some("调入")
        );
        assert_eq!(store.count_stock_f10_raw_rows("sz000034")?, 3);
        assert_eq!(
            store
                .list_stock_f10_raw_rows("sz000034", None, Some("gqzr"), Some("q1:one"), 10, 0)?
                .len(),
            2
        );
        assert_eq!(
            store.list_stock_f10_raw_sections("sz000034")?,
            vec![("CWServ.tdxf10_gg_zbyz".to_owned(), "gqzr".to_owned(), 3)]
        );

        store.write_batch(|batch| {
            batch.clear_stock_violations("sz000034", "q1:aa", "f10.governance:wgcl")?;
            batch.clear_stock_f10_raw_rows(
                "sz000034",
                "CWServ.tdxf10_gg_zbyz",
                "gqzr",
                "q1:one",
                "f10.governance:gqzr",
            )
        })?;
        assert_eq!(store.list_stock_violations("sz000034", 10, 0)?.len(), 0);
        assert_eq!(store.count_stock_f10_raw_rows("sz000034")?, 1);
        Ok(())
    }

    #[test]
    fn f10_shareholder_scores_and_overall_ratings_round_trip() -> Result<()> {
        let store = store();
        let code = "sz000034";
        store.upsert_stock_shareholder_ranking(&StockShareholderRankingRow {
            code: code.to_owned(),
            peer_code: "sz000001".to_owned(),
            peer_name: Some("同行业公司".to_owned()),
            market: Some("0".to_owned()),
            shareholder_count: Some(5_465),
            change_pct: Some(-9.1136),
            row_order: 0,
            query_key: "q1:rk".to_owned(),
            source: "f10.shareholders:ranking".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(2),
            raw_json: r#"{"zqdm":"000001"}"#.to_owned(),
        })?;
        store.upsert_stock_top_circulating_snapshot(&StockTopCirculatingSnapshotRow {
            code: code.to_owned(),
            report_date: "2026-06-30".to_owned(),
            total_shares: Some(80_088_000.0),
            circulating_shares: Some(60_000_000.0),
            query_key: "q1:lt".to_owned(),
            source: "f10.shareholders:top_circulating".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(2),
            raw_json: r#"{"rq":"2026-06-30"}"#.to_owned(),
        })?;
        store.upsert_stock_bond_holder(&StockBondHolderRow {
            code: code.to_owned(),
            row_key: "rs0:r0".to_owned(),
            bond_code: Some("123001".to_owned()),
            bond_name: Some("转债".to_owned()),
            holding_count: Some(1_000.0),
            holding_pct: Some(2.5),
            query_key: "q1:bd".to_owned(),
            source: "f10.shareholders:bonds".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(2),
            raw_json: r#"{"zqcode":"123001"}"#.to_owned(),
        })?;
        store.upsert_stock_overall_rating(&StockOverallRatingRow {
            code: code.to_owned(),
            as_of_date: "2026-05-28".to_owned(),
            total_score: Some(3.26),
            industry_rank: Some(2),
            industry_total: Some(40),
            market_rank: Some(714),
            market_total: Some(5_523),
            beat_market_pct: Some(87.09),
            capital_score: Some(1.0),
            fundamental_score: Some(2.9),
            news_score: Some(4.5),
            theme_score: Some(5.0),
            industry_name: Some("行业名".to_owned()),
            stock_name: Some("股票名".to_owned()),
            query_key: "q1:pf".to_owned(),
            source: "f10.stock_score:pf".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(2),
            raw_json: r#"{"N001":3.26}"#.to_owned(),
        })?;

        let rankings = store.list_stock_shareholder_rankings(code, 10, 0)?;
        assert_eq!(rankings.len(), 1);
        assert_eq!(rankings[0].peer_code, "sz000001");
        assert_eq!(rankings[0].shareholder_count, Some(5_465));
        assert_eq!(rankings[0].change_pct, Some(-9.1136));
        let top = store.list_stock_top_circulating_snapshots(code, 10, 0)?;
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].circulating_shares, Some(60_000_000.0));
        let bonds = store.list_stock_bond_holders(code, 10, 0)?;
        assert_eq!(bonds.len(), 1);
        assert_eq!(bonds[0].bond_code.as_deref(), Some("123001"));
        assert_eq!(bonds[0].holding_pct, Some(2.5));
        let ratings = store.list_stock_overall_ratings(code, 10, 0)?;
        assert_eq!(ratings.len(), 1);
        assert_eq!(ratings[0].as_of_date, "2026-05-28");
        assert_eq!(ratings[0].total_score, Some(3.26));
        assert_eq!(ratings[0].market_total, Some(5_523));
        assert_eq!(ratings[0].stock_name.as_deref(), Some("股票名"));

        store.write_batch(|batch| {
            batch.clear_stock_shareholder_rankings(code, "q1:rk", "f10.shareholders:ranking")?;
            batch.clear_stock_top_circulating_snapshots(
                code,
                "q1:lt",
                "f10.shareholders:top_circulating",
            )?;
            batch.clear_stock_bond_holders(code, "q1:bd", "f10.shareholders:bonds")?;
            batch.clear_stock_overall_ratings(code, "q1:pf", "f10.stock_score:pf")
        })?;
        assert!(store
            .list_stock_shareholder_rankings(code, 10, 0)?
            .is_empty());
        assert!(store
            .list_stock_top_circulating_snapshots(code, 10, 0)?
            .is_empty());
        assert!(store.list_stock_bond_holders(code, 10, 0)?.is_empty());
        assert!(store.list_stock_overall_ratings(code, 10, 0)?.is_empty());
        Ok(())
    }

    #[test]
    fn upgrading_v37_adds_f10_shareholder_and_score_tables_with_a_snapshot() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v38.db");
        {
            let store = Store::open(&path)?;
            store.upsert_f10_document(
                "000034",
                "CWServ.tdxf10_gg_ggzp",
                "pf",
                &json!({"entry": "CWServ.tdxf10_gg_ggzp", "result_sets": []}),
                "2026-12-24T00:00:00.000Z",
                None,
            )?;
        }
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "DROP TABLE stock_shareholder_rankings;
                 DROP TABLE stock_top_circulating_snapshots;
                 DROP TABLE stock_bond_holders;
                 DROP TABLE stock_overall_ratings;
                 DELETE FROM schema_migrations WHERE version > 37;
                 PRAGMA user_version = 37;",
            )?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        assert!(upgraded
            .get_f10_document("000034", "CWServ.tdxf10_gg_ggzp", "pf")?
            .is_some());
        assert!(upgraded
            .list_stock_overall_ratings("sz000034", 10, 0)?
            .is_empty());
        drop(upgraded);

        let mut backup_name = path.clone().into_os_string();
        backup_name.push(".pre-v37.bak");
        assert!(std::path::PathBuf::from(backup_name).exists());
        remove_database(&path);
        Ok(())
    }

    #[test]
    fn upgrading_v36_adds_f10_governance_tables_with_a_snapshot() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v37.db");
        {
            let store = Store::open(&path)?;
            store.upsert_f10_document(
                "000034",
                "CWServ.tdxf10_gg_zbyz",
                "wgcl",
                &json!({"entry": "CWServ.tdxf10_gg_zbyz", "result_sets": []}),
                "2026-12-23T00:00:00.000Z",
                None,
            )?;
        }
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "DROP TABLE stock_violations;
                 DROP TABLE stock_guarantees;
                 DROP TABLE stock_northbound_holdings;
                 DROP TABLE stock_allotment_dates;
                 DROP TABLE stock_allotment_details;
                 DROP TABLE stock_index_changes;
                 DROP TABLE stock_f10_raw_rows;
                 DELETE FROM schema_migrations WHERE version > 36;
                 PRAGMA user_version = 36;",
            )?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        assert!(upgraded
            .get_f10_document("000034", "CWServ.tdxf10_gg_zbyz", "wgcl")?
            .is_some());
        assert!(upgraded
            .list_stock_violations("sz000034", 10, 0)?
            .is_empty());
        drop(upgraded);

        let mut backup_name = path.clone().into_os_string();
        backup_name.push(".pre-v36.bak");
        assert!(std::path::PathBuf::from(backup_name).exists());
        remove_database(&path);
        Ok(())
    }

    #[test]
    fn f10_company_news_cache_and_detail_bodies_round_trip() -> Result<()> {
        let store = store();
        let code = "sz000034";
        store.upsert_stock_research_report(&StockResearchReportRow {
            code: code.to_owned(),
            row_key: "T011:1629068".to_owned(),
            detail_id: Some("1629068".to_owned()),
            title: Some("研报标题".to_owned()),
            rating: Some("买入".to_owned()),
            analyst: Some("研究员".to_owned()),
            report_date: Some("2026-05-05".to_owned()),
            server_flag: Some("0".to_owned()),
            attachment: Some("ybdz-1".to_owned()),
            query_key: "q1:r".to_owned(),
            source: "f10.company_news:gsyj".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"T039":"研报标题"}"#.to_owned(),
        })?;
        store.upsert_stock_supervision_measure(&StockSupervisionMeasureRow {
            code: code.to_owned(),
            row_key: "rs0:r0".to_owned(),
            publish_date: Some("2026-05-01".to_owned()),
            target: Some("对象".to_owned()),
            measure: Some("措施".to_owned()),
            content: Some("内容".to_owned()),
            link: Some("https://example.test/letter".to_owned()),
            query_key: "q1:s".to_owned(),
            source: "f10.company_news:jgcs".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"N002":"对象"}"#.to_owned(),
        })?;
        store.upsert_stock_finance_review(&StockFinanceReviewRow {
            code: code.to_owned(),
            row_key: "rec_id:9001".to_owned(),
            detail_id: Some("9001".to_owned()),
            title: Some("点评标题".to_owned()),
            institution: Some("机构".to_owned()),
            review_date: Some("2026-05-05".to_owned()),
            query_key: "q1:f".to_owned(),
            source: "f10.company_news:finance_review".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"rec_id":"9001"}"#.to_owned(),
        })?;
        for (kind, rec_id, title, url) in [
            (
                "gg",
                Some("1225329064"),
                "公告标题",
                "http://example.test/a.pdf",
            ),
            ("xw", Some("1225329065"), "新闻标题", ""),
        ] {
            store.upsert_stock_news_cache(&StockNewsCacheRow {
                code: code.to_owned(),
                kind: kind.to_owned(),
                row_key: format!("rec_id:{}", rec_id.unwrap_or_default()),
                rec_id: rec_id.map(str::to_owned),
                title: Some(title.to_owned()),
                issue_date: Some("2026-05-26 00:00:00".to_owned()),
                redistime: Some("2026-05-25 18:27:27".to_owned()),
                tableid: Some("tb_gg_abg".to_owned()),
                typecode: (kind == "gg").then(|| "0117".to_owned()),
                typename: (kind == "gg").then(|| "公告类型".to_owned()),
                url: (!url.is_empty()).then(|| url.to_owned()),
                source_name: Some("交易所".to_owned()),
                relatecolumn: (kind == "xw").then(|| "relate".to_owned()),
                roadshow_type: None,
                start_date: None,
                start_time: None,
                end_time: None,
                summary: None,
                query_key: format!("q1:{kind}"),
                source: format!("f10.cache_list:{kind}"),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: Some(1),
                raw_json: "{}".to_owned(),
            })?;
        }
        store.upsert_stock_news_cache(&StockNewsCacheRow {
            code: code.to_owned(),
            kind: "ly".to_owned(),
            row_key: "rs0:r0".to_owned(),
            rec_id: None,
            title: Some("路演标题".to_owned()),
            issue_date: None,
            redistime: None,
            tableid: None,
            typecode: None,
            typename: None,
            url: Some("http://example.test/live".to_owned()),
            source_name: None,
            relatecolumn: None,
            roadshow_type: Some("业绩说明会".to_owned()),
            start_date: Some("2026-05-26".to_owned()),
            start_time: Some("15:00".to_owned()),
            end_time: Some("16:00".to_owned()),
            summary: Some("路演摘要".to_owned()),
            query_key: "q1:ly".to_owned(),
            source: "f10.cache_list:ly".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: "{}".to_owned(),
        })?;
        store.upsert_stock_detail_body(&StockDetailBodyRow {
            detail_type: "cwfx".to_owned(),
            record_id: "9001".to_owned(),
            title: Some("点评正文".to_owned()),
            content: Some("全文".to_owned()),
            content_hash: Some("abc".to_owned()),
            query_key: "q1:d".to_owned(),
            source: "f10.detail:cwfx".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: r#"{"Title":"点评正文"}"#.to_owned(),
        })?;

        let reports = store.list_stock_research_reports(code, 10, 0)?;
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].detail_id.as_deref(), Some("1629068"));
        assert_eq!(reports[0].attachment.as_deref(), Some("ybdz-1"));
        assert_eq!(
            store.list_stock_supervision_measures(code, 10, 0)?[0]
                .link
                .as_deref(),
            Some("https://example.test/letter")
        );
        let reviews = store.list_stock_finance_reviews(code, 10, 0)?;
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].detail_id.as_deref(), Some("9001"));
        assert_eq!(reviews[0].institution.as_deref(), Some("机构"));
        assert_eq!(
            store
                .list_stock_news_cache(code, None, None, None, 10, 0)?
                .len(),
            3
        );
        let notices = store.list_stock_news_cache(
            code,
            Some("gg"),
            Some("2026-05-01"),
            Some("2026-05-31"),
            10,
            0,
        )?;
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].rec_id.as_deref(), Some("1225329064"));
        assert_eq!(notices[0].url.as_deref(), Some("http://example.test/a.pdf"));
        let roadshows = store.list_stock_news_cache(code, Some("ly"), None, None, 10, 0)?;
        assert_eq!(roadshows.len(), 1);
        assert_eq!(roadshows[0].roadshow_type.as_deref(), Some("业绩说明会"));
        assert!(roadshows[0].rec_id.is_none());
        let body = store
            .get_stock_detail_body("cwfx", "9001")?
            .ok_or_else(|| StoreError::Invalid("detail body missing".to_owned()))?;
        assert_eq!(body.title.as_deref(), Some("点评正文"));
        assert_eq!(body.content.as_deref(), Some("全文"));
        assert_eq!(
            store
                .list_stock_detail_bodies(Some("cwfx"), None, 10, 0)?
                .len(),
            1
        );

        store.write_batch(|batch| {
            batch.clear_stock_research_reports(code, "q1:r", "f10.company_news:gsyj")?;
            batch.clear_stock_supervision_measures(code, "q1:s", "f10.company_news:jgcs")?;
            batch.clear_stock_finance_reviews(code, "q1:f", "f10.company_news:finance_review")?;
            batch.clear_stock_news_cache(code, "q1:ly", "f10.cache_list:ly")?;
            batch.clear_stock_detail_bodies("cwfx", "9001", "q1:d", "f10.detail:cwfx")
        })?;
        assert!(store.list_stock_research_reports(code, 10, 0)?.is_empty());
        assert!(store
            .list_stock_supervision_measures(code, 10, 0)?
            .is_empty());
        assert!(store.list_stock_finance_reviews(code, 10, 0)?.is_empty());
        assert_eq!(
            store
                .list_stock_news_cache(code, None, None, None, 10, 0)?
                .len(),
            2
        );
        assert!(store.get_stock_detail_body("cwfx", "9001")?.is_none());
        Ok(())
    }

    #[test]
    fn upgrading_v38_adds_f10_news_tables_with_a_snapshot() -> Result<()> {
        use rusqlite::Connection;

        let path = temp_path("migrate-v39.db");
        {
            let store = Store::open(&path)?;
            store.upsert_f10_document(
                "000034",
                "CWServ.tdxf10_gg_gszx",
                "gsyj",
                &json!({"entry": "CWServ.tdxf10_gg_gszx", "result_sets": []}),
                "2026-12-24T00:00:00.000Z",
                None,
            )?;
        }
        {
            let conn = Connection::open(&path)?;
            conn.execute_batch(
                "DROP TABLE stock_research_reports;
                 DROP TABLE stock_supervision_measures;
                 DROP TABLE stock_finance_reviews;
                 DROP TABLE stock_news_cache;
                 DROP TABLE stock_detail_bodies;
                 DELETE FROM schema_migrations WHERE version > 38;
                 PRAGMA user_version = 38;",
            )?;
        }
        let upgraded = Store::open(&path)?;
        assert_eq!(upgraded.schema_version()?, crate::schema::SCHEMA_VERSION);
        assert!(upgraded
            .get_f10_document("000034", "CWServ.tdxf10_gg_gszx", "gsyj")?
            .is_some());
        assert!(upgraded
            .list_stock_research_reports("sz000034", 10, 0)?
            .is_empty());
        assert!(upgraded.get_stock_detail_body("cwfx", "9001")?.is_none());
        drop(upgraded);

        let mut backup_name = path.clone().into_os_string();
        backup_name.push(".pre-v38.bak");
        assert!(std::path::PathBuf::from(backup_name).exists());
        remove_database(&path);
        Ok(())
    }

    fn remove_database(path: &std::path::Path) {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("db-wal"));
        let _ = fs::remove_file(path.with_extension("db-shm"));
        // Pre-migration snapshots are written next to the database as
        // `<name>.pre-vN.bak`; leaving them behind would leak temp files.
        if let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        {
            let prefix = format!("{name}.pre-v");
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().starts_with(&prefix) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
}
