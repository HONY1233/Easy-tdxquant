use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::Value;

use crate::batch::{self, Batch, NewPayload};
use crate::error::StoreError;
use crate::maintenance::{CompressProgress, PageStats, PayloadStats, TableFootprint};
use crate::model::{
    AuditEntry, CapitalChangeRow, ChangeEntry, Checkpoint, Classification, ClassifyRule,
    ClassifyTarget, CninfoAnnouncementFilter, CninfoAnnouncementRow, CninfoCompanyProfileRow,
    CninfoCompanyRow, CninfoDataCenterRecordRow, CninfoDataCenterSyncRow, CninfoDocumentCacheEntry,
    CninfoIrmQuestionFilter, CninfoIrmQuestionRow, CninfoUpsertStats, CollectionMode,
    CollectionTask, CoverageBar, DatasetExpectation, DatasetState, DecisionBrief, DecisionReplay,
    F10Row, FinancialArchiveRow, FinancialReportRow, FinancialSnapshotRow, KlineRow, KlineVersion,
    LlmCallLog, LlmUsage, MarketDailyFact, McpCallRow, McpToolState, MinuteRow, NewDecisionBrief,
    NewDecisionReplay, NewHighLeaderDailyFact, NewLlmCallLog, NewPaperPosition, NewResearchBundle,
    NewTask, NewsArticle, NewsArticleInput, NewsBody, NewsCategory, NewsChannel,
    NewsMediaCacheEntry, NewsStock, PaperPosition, PaperPositionUpdate, PayloadRow,
    QuoteSnapshotRow, ResearchClaim, ResearchReport, ResearchRun, ResearchStep, ResearchToolCall,
    RunStart, RunStatus, RunSummary, StockAllotmentDateRow, StockAllotmentDetailRow,
    StockBondHolderRow, StockBusinessCompositionRow, StockBuybackRow, StockCapitalChangeRow,
    StockControllerRow, StockDetailBodyRow, StockDividendRow, StockF10RawRow,
    StockFinanceDiagnosisRow, StockFinanceReviewRow, StockFinancialMetricRow,
    StockFinancialPeriodRow, StockFinancialStatementRow, StockGuaranteeRow, StockIndexChangeRow,
    StockInstitutionRow, StockInstitutionTypeRow, StockLimitDailyFact, StockNewsCacheRow,
    StockNorthboundHoldingRow, StockOverallRatingRow, StockProfileRow,
    StockProfitForecastActualRow, StockProfitForecastRow, StockResearchReportRow,
    StockRestrictedDetailRow, StockRestrictedListingRow, StockShareCapitalRow,
    StockShareholderChangePlanRow, StockShareholderChangeRow, StockShareholderCountRow,
    StockShareholderRankingRow, StockSupervisionMeasureRow, StockTopCirculatingSnapshotRow,
    StockTopShareholderRow, StockValuationSnapshotRow, StockViolationRow, SymbolDataset,
    ThemeDailyFact, TickRow,
};
use crate::model::{
    SectorAliasRow, SectorCatalogFilter, SectorCatalogRow, SectorCounts, SectorDetailRow,
    SectorFlowRow, SectorFlowScope, SectorFlowSeries, SectorMemberRow, SectorMembershipRow,
    SectorNewsMatch, SectorNewsTerm, SectorOverviewQuery, SectorOverviewRow, SectorSeries,
    SectorSnapshotRow, SectorWatchRow,
};
use crate::schema::{
    MIGRATION_1, MIGRATION_10, MIGRATION_11, MIGRATION_11_ADD_COLUMNS, MIGRATION_12, MIGRATION_13,
    MIGRATION_14, MIGRATION_15, MIGRATION_16, MIGRATION_17, MIGRATION_18, MIGRATION_19,
    MIGRATION_2, MIGRATION_20, MIGRATION_21, MIGRATION_22, MIGRATION_23, MIGRATION_24,
    MIGRATION_25, MIGRATION_26, MIGRATION_27, MIGRATION_28, MIGRATION_29, MIGRATION_3,
    MIGRATION_30, MIGRATION_31, MIGRATION_32, MIGRATION_33, MIGRATION_34, MIGRATION_35,
    MIGRATION_36, MIGRATION_37, MIGRATION_38, MIGRATION_39, MIGRATION_4, MIGRATION_40, MIGRATION_5,
    MIGRATION_6, MIGRATION_6_ADD_SHARDS, MIGRATION_7, MIGRATION_7_ADD_COLUMNS, MIGRATION_8,
    MIGRATION_9, MIGRATION_9_ADD_COLUMNS, SCHEMA_VERSION,
};

pub type Result<T> = std::result::Result<T, StoreError>;

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";
const NEWS_MEDIA_CACHE_MAX_ENTRIES: usize = 512;
const NEWS_MEDIA_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const TASK_COLUMNS: &str = "id, name, port, dataset, method, params_json, mode, watermark_type, \
    overlap_days, shard_size, max_pages, max_records, schedule_kind, schedule_expr, enabled, \
    timeout_ms, retry, concurrency, retention_days, created_at, updated_at";
const NEWS_COLUMNS: &str = "id, dataset, source, scope_type, scope_key, code, channel_id, kind, \
    rec_id, article_key, title, published_at, summary, info_src, url, attach_file, is_research, \
    content_hash, first_seen_at, last_seen_at, run_id, stocks_json";

fn market_fact_from_row(row: &Row<'_>) -> rusqlite::Result<MarketDailyFact> {
    Ok(MarketDailyFact {
        trade_date: row.get(0)?,
        up_count: row.get(1)?,
        down_count: row.get(2)?,
        limit_up_count: row.get(3)?,
        limit_down_count: row.get(4)?,
        broken_count: row.get(5)?,
        broken_rate: row.get(6)?,
        promotion_1to2: row.get(7)?,
        promotion_2to3: row.get(8)?,
        prev_limit_premium: row.get(9)?,
        prev_lianban_premium: row.get(10)?,
        max_ladder_height: row.get(11)?,
        big_loss_count: row.get(12)?,
        heat_synthetic: row.get(13)?,
        turnover_wan_yi: row.get(14)?,
        index_pct: row.get(15)?,
        data_version: row.get(16)?,
        source_run_ids: row.get(17)?,
        available_at: row.get(18)?,
        captured_at: row.get(19)?,
    })
}

fn theme_daily_fact_from_row(row: &Row<'_>) -> rusqlite::Result<ThemeDailyFact> {
    Ok(ThemeDailyFact {
        trade_date: row.get(0)?,
        theme_code: row.get(1)?,
        theme_name: row.get(2)?,
        member_count: row.get(3)?,
        limit_up_count: row.get(4)?,
        lianban_count: row.get(5)?,
        highest_ladder_level: row.get(6)?,
        total_seal_amount: row.get(7)?,
        turnover_wan_yi: row.get(8)?,
        limit_up_reason: row.get(9)?,
        data_version: row.get(10)?,
        source_run_ids: row.get(11)?,
        available_at: row.get(12)?,
        captured_at: row.get(13)?,
    })
}

fn stock_limit_daily_fact_from_row(row: &Row<'_>) -> rusqlite::Result<StockLimitDailyFact> {
    Ok(StockLimitDailyFact {
        trade_date: row.get(0)?,
        code: row.get(1)?,
        theme_code: row.get(2)?,
        limit_status: row.get(3)?,
        limit_streak: row.get(4)?,
        ladder_level: row.get(5)?,
        limit_up_count: row.get(6)?,
        seal_amount: row.get(7)?,
        seal_to_float: row.get(8)?,
        year_limit_up_days: row.get(9)?,
        alignment: row.get(10)?,
        data_version: row.get(11)?,
        source_run_ids: row.get(12)?,
        available_at: row.get(13)?,
        captured_at: row.get(14)?,
    })
}

fn new_high_leader_daily_fact_from_row(row: &Row<'_>) -> rusqlite::Result<NewHighLeaderDailyFact> {
    Ok(NewHighLeaderDailyFact {
        trade_date: row.get(0)?,
        board_code: row.get(1)?,
        board_name: row.get(2)?,
        new_high_member_count: row.get(3)?,
        turnover_wan_yi: row.get(4)?,
        leader_code: row.get(5)?,
        leader_name: row.get(6)?,
        data_version: row.get(7)?,
        source_run_ids: row.get(8)?,
        available_at: row.get(9)?,
        captured_at: row.get(10)?,
    })
}

const RESEARCH_RUN_COLUMNS: &str = "id, trade_date, decision_digest, facts_digest, rule_version, \
    param_version, provider, status, idempotency_key, error, created_at, finished_at";

fn research_run_from_row(row: &Row<'_>) -> rusqlite::Result<ResearchRun> {
    Ok(ResearchRun {
        id: row.get(0)?,
        trade_date: row.get(1)?,
        decision_digest: row.get(2)?,
        facts_digest: row.get(3)?,
        rule_version: row.get(4)?,
        param_version: row.get(5)?,
        provider: row.get(6)?,
        status: row.get(7)?,
        idempotency_key: row.get(8)?,
        error: row.get(9)?,
        created_at: row.get(10)?,
        finished_at: row.get(11)?,
    })
}

fn research_step_from_row(row: &Row<'_>) -> rusqlite::Result<ResearchStep> {
    Ok(ResearchStep {
        id: row.get(0)?,
        run_id: row.get(1)?,
        seq: row.get(2)?,
        kind: row.get(3)?,
        status: row.get(4)?,
        summary: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn research_report_from_row(row: &Row<'_>) -> rusqlite::Result<ResearchReport> {
    Ok(ResearchReport {
        id: row.get(0)?,
        run_id: row.get(1)?,
        trade_date: row.get(2)?,
        decision_digest: row.get(3)?,
        title: row.get(4)?,
        summary: row.get(5)?,
        body: row.get(6)?,
        disclaimer: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn research_claim_from_row(row: &Row<'_>) -> rusqlite::Result<ResearchClaim> {
    Ok(ResearchClaim {
        id: row.get(0)?,
        run_id: row.get(1)?,
        report_id: row.get(2)?,
        seq: row.get(3)?,
        claim_type: row.get(4)?,
        text: row.get(5)?,
        citations_json: row.get(6)?,
        verdict: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn research_tool_call_from_row(row: &Row<'_>) -> rusqlite::Result<ResearchToolCall> {
    Ok(ResearchToolCall {
        id: row.get(0)?,
        run_id: row.get(1)?,
        seq: row.get(2)?,
        tool: row.get(3)?,
        args_json: row.get(4)?,
        result_digest: row.get(5)?,
        status: row.get(6)?,
        error: row.get(7)?,
        created_at: row.get(8)?,
    })
}

const DECISION_REPLAY_COLUMNS: &str =
    "id, from_date, to_date, pre_registration, rule_version, param_version, result_json, created_at";

fn decision_replay_from_row(row: &Row<'_>) -> rusqlite::Result<DecisionReplay> {
    Ok(DecisionReplay {
        id: row.get(0)?,
        from_date: row.get(1)?,
        to_date: row.get(2)?,
        pre_registration: row.get(3)?,
        rule_version: row.get(4)?,
        param_version: row.get(5)?,
        result_json: row.get(6)?,
        created_at: row.get(7)?,
    })
}

const DECISION_BRIEF_COLUMNS: &str = "id, kind, brief_date, decision_trade_date, rule_version, \
    param_version, title, body, disclaimer, source, provider, citations_json, created_at";

fn decision_brief_from_row(row: &Row<'_>) -> rusqlite::Result<DecisionBrief> {
    let citations_json: String = row.get(11)?;
    Ok(DecisionBrief {
        id: row.get(0)?,
        kind: row.get(1)?,
        brief_date: row.get(2)?,
        decision_trade_date: row.get(3)?,
        rule_version: row.get(4)?,
        param_version: row.get(5)?,
        title: row.get(6)?,
        body: row.get(7)?,
        disclaimer: row.get(8)?,
        source: row.get(9)?,
        provider: row.get(10)?,
        citations: serde_json::from_str(&citations_json).unwrap_or_default(),
        created_at: row.get(12)?,
    })
}

const LLM_CALL_LOG_COLUMNS: &str = "id, task, provider, model, prompt_version, status, \
    error_code, prompt_tokens, completion_tokens, total_tokens, duration_ms, created_at";

fn llm_call_log_from_row(row: &Row<'_>) -> rusqlite::Result<LlmCallLog> {
    Ok(LlmCallLog {
        id: row.get(0)?,
        task: row.get(1)?,
        provider: row.get(2)?,
        model: row.get(3)?,
        prompt_version: row.get(4)?,
        status: row.get(5)?,
        error_code: row.get(6)?,
        prompt_tokens: row.get(7)?,
        completion_tokens: row.get(8)?,
        total_tokens: row.get(9)?,
        duration_ms: row.get(10)?,
        created_at: row.get(11)?,
    })
}

const PAPER_POSITION_COLUMNS: &str =
    "id, trade_date, code, name, theme, weight_pct, note, created_at, updated_at";

fn paper_position_from_row(row: &Row<'_>) -> rusqlite::Result<PaperPosition> {
    Ok(PaperPosition {
        id: row.get(0)?,
        trade_date: row.get(1)?,
        code: row.get(2)?,
        name: row.get(3)?,
        theme: row.get(4)?,
        weight_pct: row.get(5)?,
        note: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

pub struct Store {
    path: PathBuf,
    conn: Mutex<Connection>,
    reads: Option<ReadSlots>,
}

/// How many read-only connections a file-backed store keeps warm.
///
/// Two is enough to cover the console's polling (overview counters and one
/// data table) without letting a burst of tabs turn into a connection storm.
const READ_SLOTS: usize = 2;

/// Fixed pool of read-only connections.
///
/// WAL lets a reader run while the writer holds its lock, but only on a
/// *different* connection. Every `SELECT` used to queue behind the single
/// writer mutex, so a 15s overview poll collided with collection writes. These
/// slots are opened read-only, so the separation is enforced by SQLite rather
/// than by convention.
struct ReadSlots {
    slots: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

impl ReadSlots {
    fn open(path: &Path) -> Result<Self> {
        let mut slots = Vec::with_capacity(READ_SLOTS);
        for _ in 0..READ_SLOTS {
            slots.push(Mutex::new(open_read_only(path)?));
        }
        Ok(Self {
            slots,
            next: AtomicUsize::new(0),
        })
    }

    /// Takes the next free slot, falling back to blocking on the round-robin
    /// one when every slot is busy.
    fn acquire(&self) -> Result<MutexGuard<'_, Connection>> {
        let count = self.slots.len();
        let start = self.next.fetch_add(1, Ordering::Relaxed) % count;
        for offset in 0..count {
            let slot = &self.slots[(start + offset) % count];
            if let Ok(guard) = slot.try_lock() {
                return Ok(guard);
            }
        }
        self.slots[start]
            .lock()
            .map_err(|_| StoreError::Invalid("read lock poisoned".to_owned()))
    }
}

/// A borrowed read connection; dereferences to [`Connection`].
pub struct ReadConn<'a> {
    guard: MutexGuard<'a, Connection>,
}

impl Deref for ReadConn<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.guard
    }
}

fn open_read_only(path: &Path) -> Result<Connection> {
    // The open flags make writes impossible at the engine level; there is no
    // string-level guard to bypass.
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&path)?;
        Self::from_connection(conn, path)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?, PathBuf::from(":memory:"))
    }

    /// Opens an existing database strictly read-only.
    ///
    /// For reporting and verification. The open flags make a write impossible
    /// at the engine level, which matters more than it sounds: opening a WAL
    /// database read-write and closing it runs a checkpoint, so a command whose
    /// entire job is to *inspect* a file would rewrite it and change its
    /// checksum. A dry-run has to be physically incapable of writing, not
    /// merely written carefully.
    ///
    /// No migration runs here. A read-only handle cannot create tables, so an
    /// out-of-date database is reported rather than upgraded — see
    /// [`Self::schema_version`].
    pub fn open_readonly(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if !path.exists() {
            return Err(StoreError::Invalid(format!(
                "database not found: {}",
                path.display()
            )));
        }
        let conn = open_read_only(&path)?;
        Ok(Self {
            path,
            conn: Mutex::new(conn),
            reads: None,
        })
    }

    fn from_connection(conn: Connection, path: PathBuf) -> Result<Self> {
        configure(&conn)?;
        let mut store = Self {
            path,
            conn: Mutex::new(conn),
            reads: None,
        };
        // Read slots must open after migration: a read-only connection cannot
        // create the file or the tables.
        store.migrate()?;
        if store.path != Path::new(":memory:") {
            store.reads = Some(ReadSlots::open(&store.path)?);
        }
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| StoreError::Invalid("store lock poisoned".to_owned()))
    }

    /// Borrows a read connection: a pooled read-only one when the store is
    /// file backed, otherwise the writer connection (in-memory databases cannot
    /// be shared between connections).
    fn read(&self) -> Result<ReadConn<'_>> {
        match &self.reads {
            Some(slots) => Ok(ReadConn {
                guard: slots.acquire()?,
            }),
            None => Ok(ReadConn {
                guard: self.conn()?,
            }),
        }
    }

    /// Runs `f` inside one write transaction on the writer connection.
    ///
    /// Every statement issued through the [`Batch`] commits together or not at
    /// all: returning `Err` from the closure drops the transaction, which
    /// rolls back. Use this whenever two or more tables must agree — a raw
    /// payload plus its typed rows plus the checkpoint, for example.
    ///
    /// The closure holds the writer lock, so it must stay short and must not
    /// call back into `Store`; that would take the same lock twice and deadlock.
    pub fn write_batch<T>(&self, f: impl FnOnce(&Batch<'_>) -> Result<T>) -> Result<T> {
        let mut guard = self.conn()?;
        let tx = guard.transaction()?;
        let outcome = {
            let batch = Batch::new(&tx);
            f(&batch)
        };
        let value = outcome?;
        tx.commit()?;
        Ok(value)
    }

    pub fn schema_version(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }

    pub fn migrate(&self) -> Result<()> {
        // Read the version on a read connection first: the snapshot below needs
        // the writer, and taking it twice would deadlock.
        let version = self.schema_version()?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::Invalid(format!(
                "database schema {version} is newer than supported {SCHEMA_VERSION}"
            )));
        }
        if version == SCHEMA_VERSION {
            return Ok(());
        }
        if version > 0 {
            self.snapshot_before_migration(version)?;
        }

        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        if version < 1 {
            tx.execute_batch(MIGRATION_1)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![1],
            )?;
        }
        if version < 2 {
            tx.execute_batch(MIGRATION_2)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![2],
            )?;
        }
        if version < 3 {
            tx.execute_batch(MIGRATION_3)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![3],
            )?;
        }
        if version < 4 {
            tx.execute_batch(MIGRATION_4)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![4],
            )?;
        }
        if version < 5 {
            tx.execute_batch(MIGRATION_5)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![5],
            )?;
        }
        if version < 6 {
            // Split because ADD COLUMN is not idempotent: a database whose
            // user_version lags its actual structure must still upgrade.
            if !column_exists(&tx, "collection_runs", "total_shards")? {
                tx.execute_batch(MIGRATION_6_ADD_SHARDS)?;
            }
            tx.execute_batch(MIGRATION_6)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![6],
            )?;
        }
        if version < 7 {
            for (column, statement) in MIGRATION_7_ADD_COLUMNS {
                if !column_exists(&tx, "dataset_state", column)? {
                    tx.execute_batch(statement)?;
                }
            }
            tx.execute_batch(MIGRATION_7)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![7],
            )?;
        }
        if version < 8 {
            tx.execute_batch(MIGRATION_8)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![8],
            )?;
        }
        if version < 9 {
            for (column, statement) in MIGRATION_9_ADD_COLUMNS {
                if !column_exists(&tx, "news_articles", column)? {
                    tx.execute_batch(statement)?;
                }
            }
            tx.execute_batch(MIGRATION_9)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![9],
            )?;
        }
        if version < 10 {
            // Guarded because the rename is not idempotent: a database whose
            // user_version lags but whose structure already carries the view
            // must not try to rename a view.
            if table_exists(&tx, "kline_bars")? {
                tx.execute_batch(MIGRATION_10)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![10],
            )?;
        }
        if version < 11 {
            // Purely additive: two columns and two settings rows. Guarded per
            // column because a half-applied v11 (process killed between the two
            // ALTERs) must be resumable, not fatal.
            for (column, statement) in MIGRATION_11_ADD_COLUMNS {
                if !column_exists(&tx, "collected_payloads", column)? {
                    tx.execute_batch(statement)?;
                }
            }
            tx.execute_batch(MIGRATION_11)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![11],
            )?;
        }
        if version < 12 {
            tx.execute_batch(MIGRATION_12)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![12],
            )?;
        }
        if version < 13 {
            tx.execute_batch(MIGRATION_13)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![13],
            )?;
        }
        if version < 14 {
            tx.execute_batch(MIGRATION_14)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![14],
            )?;
        }
        if version < 15 {
            tx.execute_batch(MIGRATION_15)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![15],
            )?;
        }
        if version < 16 {
            tx.execute_batch(MIGRATION_16)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![16],
            )?;
        }
        if version < 17 {
            tx.execute_batch(MIGRATION_17)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![17],
            )?;
        }
        if version < 18 {
            tx.execute_batch(MIGRATION_18)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![18],
            )?;
        }
        if version < 19 {
            tx.execute_batch(MIGRATION_19)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![19],
            )?;
        }
        if version < 20 {
            tx.execute_batch(MIGRATION_20)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![20],
            )?;
        }
        if version < 21 {
            tx.execute_batch(MIGRATION_21)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![21],
            )?;
        }
        if version < 22 {
            if table_exists(&tx, "stock_limit_daily")?
                && !column_exists(&tx, "stock_limit_daily", "theme_code")?
            {
                tx.execute_batch(MIGRATION_22)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![22],
            )?;
        }
        if version < 23 {
            tx.execute_batch(MIGRATION_23)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![23],
            )?;
        }
        if version < 24 {
            tx.execute_batch(MIGRATION_24)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![24],
            )?;
        }
        if version < 25 {
            if table_exists(&tx, "decision_briefs")?
                && !column_exists(&tx, "decision_briefs", "provider")?
            {
                tx.execute_batch(MIGRATION_25)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![25],
            )?;
        }
        if version < 26 {
            if table_exists(&tx, "news_articles")?
                && !column_exists(&tx, "news_articles", "stocks_json")?
            {
                tx.execute_batch(MIGRATION_26)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![26],
            )?;
        }
        if version < 27 {
            tx.execute_batch(MIGRATION_27)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![27],
            )?;
        }
        if version < 28 {
            tx.execute_batch(MIGRATION_28)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![28],
            )?;
        }
        if version < 29 {
            tx.execute_batch(MIGRATION_29)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![29],
            )?;
        }
        if version < 30 {
            tx.execute_batch(MIGRATION_30)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![30],
            )?;
        }
        if version < 31 {
            tx.execute_batch(MIGRATION_31)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![31],
            )?;
        }
        if version < 32 {
            tx.execute_batch(MIGRATION_32)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![32],
            )?;
        }
        if version < 33 {
            tx.execute_batch(MIGRATION_33)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![33],
            )?;
        }
        if version < 34 {
            tx.execute_batch(MIGRATION_34)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![34],
            )?;
        }
        if version < 35 {
            tx.execute_batch(MIGRATION_35)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![35],
            )?;
        }
        if version < 36 {
            tx.execute_batch(MIGRATION_36)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![36],
            )?;
        }
        if version < 37 {
            tx.execute_batch(MIGRATION_37)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![37],
            )?;
        }
        if version < 38 {
            tx.execute_batch(MIGRATION_38)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![38],
            )?;
        }
        if version < 39 {
            tx.execute_batch(MIGRATION_39)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![39],
            )?;
        }
        if version < 40 {
            tx.execute_batch(MIGRATION_40)?;
            tx.execute(
                "INSERT OR REPLACE INTO schema_migrations(version, applied_at) \
                 VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
                params![40],
            )?;
        }
        tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
        tx.commit()?;
        Ok(())
    }

    /// Copies the database to `<path>.pre-vN.bak` before a migration runs.
    ///
    /// Migrations are forward-only, and v6 is not purely additive — it drops the
    /// legacy login tables. A backup that cannot be written therefore blocks the
    /// upgrade on purpose: opening a database that has no way back is worse than
    /// refusing to open it. An existing snapshot is reused rather than rewritten,
    /// so a retry after a partial failure does not overwrite the last good copy.
    fn snapshot_before_migration(&self, from: i64) -> Result<()> {
        if self.path.as_os_str() == ":memory:" {
            return Ok(());
        }
        let mut name = self.path.clone().into_os_string();
        name.push(format!(".pre-v{from}.bak"));
        let target = PathBuf::from(name);
        if target.exists() {
            return Ok(());
        }
        self.backup_to(&target)
    }

    pub fn backup_to(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let conn = self.conn()?;
        let mut target = Connection::open(path)?;
        let backup = rusqlite::backup::Backup::new(&conn, &mut target)
            .map_err(|error| StoreError::Backup(error.to_string()))?;
        backup
            .run_to_completion(100, Duration::from_millis(10), None)
            .map_err(|error| StoreError::Backup(error.to_string()))?;
        Ok(())
    }

    pub fn restore_database(backup: impl AsRef<Path>, target: impl AsRef<Path>) -> Result<()> {
        let source = Connection::open(backup)?;
        let mut target = Connection::open(target)?;
        let backup = rusqlite::backup::Backup::new(&source, &mut target)
            .map_err(|error| StoreError::Backup(error.to_string()))?;
        backup
            .run_to_completion(100, Duration::from_millis(10), None)
            .map_err(|error| StoreError::Backup(error.to_string()))?;
        Ok(())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO settings(key, value, updated_at) VALUES (?1, ?2, {NOW}) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at"
            ),
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.read()?;
        Ok(conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Every stored setting, ordered by key.
    ///
    /// Callers overlay their declared defaults; this returns only rows that
    /// exist, so a value deleted by hand falls back rather than erroring.
    pub fn list_settings(&self) -> Result<Vec<(String, String, String)>> {
        let conn = self.read()?;
        let mut statement =
            conn.prepare("SELECT key, value, updated_at FROM settings ORDER BY key")?;
        let mut rows = statement.query([])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            entries.push((row.get(0)?, row.get(1)?, row.get(2)?));
        }
        Ok(entries)
    }

    pub fn create_task(&self, task: &NewTask) -> Result<i64> {
        validate_new_task(task)?;
        let params_json = serde_json::to_string(&task.params)?;
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO collection_tasks(name, port, dataset, method, params_json, mode, \
                 watermark_type, overlap_days, shard_size, max_pages, max_records, schedule_kind, \
                 schedule_expr, enabled, timeout_ms, retry, concurrency, retention_days, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 1, ?14, ?15, ?16, ?17, {NOW}, {NOW})"
            ),
            params![
                task.name.trim(),
                i64::from(task.port),
                task.dataset.trim(),
                task.method.trim(),
                params_json,
                task.mode.as_str(),
                task.watermark_type,
                task.overlap_days,
                task.shard_size,
                task.max_pages,
                task.max_records,
                task.schedule_kind.trim(),
                task.schedule_expr,
                task.timeout_ms,
                task.retry,
                task.concurrency,
                task.retention_days,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Replace every editable field of an existing task.
    ///
    /// `enabled`, `created_at` and the run history are left untouched: pausing a
    /// task and editing it are separate operations, so an edit never silently
    /// re-enables a task the operator had switched off.
    pub fn update_task(&self, id: i64, task: &NewTask) -> Result<()> {
        validate_new_task(task)?;
        let params_json = serde_json::to_string(&task.params)?;
        let conn = self.conn()?;
        let changed = conn.execute(
            &format!(
                "UPDATE collection_tasks SET name = ?2, port = ?3, dataset = ?4, method = ?5, \
                 params_json = ?6, mode = ?7, watermark_type = ?8, overlap_days = ?9, \
                 shard_size = ?10, max_pages = ?11, max_records = ?12, schedule_kind = ?13, \
                 schedule_expr = ?14, timeout_ms = ?15, retry = ?16, concurrency = ?17, \
                 retention_days = ?18, updated_at = {NOW} WHERE id = ?1"
            ),
            params![
                id,
                task.name.trim(),
                i64::from(task.port),
                task.dataset.trim(),
                task.method.trim(),
                params_json,
                task.mode.as_str(),
                task.watermark_type,
                task.overlap_days,
                task.shard_size,
                task.max_pages,
                task.max_records,
                task.schedule_kind.trim(),
                task.schedule_expr,
                task.timeout_ms,
                task.retry,
                task.concurrency,
                task.retention_days,
            ],
        )?;
        if changed == 0 {
            return Err(StoreError::Invalid(format!("task {id} not found")));
        }
        Ok(())
    }

    /// Delete a task and, via `ON DELETE CASCADE`, its run history.
    pub fn delete_task(&self, id: i64) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute("DELETE FROM collection_tasks WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn get_task(&self, id: i64) -> Result<Option<CollectionTask>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(&format!(
            "SELECT {TASK_COLUMNS} FROM collection_tasks WHERE id = ?1"
        ))?;
        let mut rows = statement.query(params![id])?;
        match rows.next()? {
            Some(row) => Ok(Some(task_from_row(row)?)),
            None => Ok(None),
        }
    }

    pub fn list_tasks(&self) -> Result<Vec<CollectionTask>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(&format!(
            "SELECT {TASK_COLUMNS} FROM collection_tasks ORDER BY id"
        ))?;
        let mut rows = statement.query([])?;
        let mut tasks = Vec::new();
        while let Some(row) = rows.next()? {
            tasks.push(task_from_row(row)?);
        }
        Ok(tasks)
    }

    pub fn set_task_enabled(&self, id: i64, enabled: bool) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            &format!("UPDATE collection_tasks SET enabled = ?2, updated_at = {NOW} WHERE id = ?1"),
            params![id, i64::from(enabled)],
        )?;
        if changed == 0 {
            return Err(StoreError::Invalid(format!("task {id} not found")));
        }
        Ok(())
    }

    /// Applies a speed profile to one task, leaving every other field alone.
    ///
    /// The preset page edits throughput in bulk; rewriting the whole task
    /// through [`update_task`] would also resend params and schedule, and a
    /// single stale field there would silently change what gets collected.
    pub fn set_task_speed(&self, id: i64, shard_size: i64, concurrency: i64) -> Result<()> {
        if shard_size <= 0 || concurrency <= 0 {
            return Err(StoreError::Invalid(
                "shard_size and concurrency must be positive".to_owned(),
            ));
        }
        let conn = self.conn()?;
        let changed = conn.execute(
            &format!(
                "UPDATE collection_tasks SET shard_size = ?2, concurrency = ?3, \
                 updated_at = {NOW} WHERE id = ?1"
            ),
            params![id, shard_size, concurrency],
        )?;
        if changed == 0 {
            return Err(StoreError::Invalid(format!("task {id} not found")));
        }
        Ok(())
    }

    /// Opens a run row without a shard count.
    pub fn start_run(&self, start: &RunStart<'_>) -> Result<i64> {
        self.begin_run(start, None)
    }

    /// Opens a run row and snapshots the shard count it is about to work through.
    ///
    /// The count is stored rather than derived on read: the console used to
    /// recompute it from the task definition every time, so editing a task
    /// rewrote the progress denominator of runs that had already finished.
    pub fn begin_run(&self, start: &RunStart<'_>, total_shards: Option<i64>) -> Result<i64> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO collection_runs(task_id, \"trigger\", mode, range_start, range_end, \
                 watermark_before, resumed_from, started_at, status, total_shards) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, {NOW}, 'running', ?8)"
            ),
            params![
                start.task_id,
                start.trigger,
                start.mode.as_str(),
                start.range_start,
                start.range_end,
                start.watermark_before,
                start.resumed_from,
                total_shards,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn finish_run(
        &self,
        run_id: i64,
        status: RunStatus,
        rows: i64,
        bytes: i64,
        error: Option<&str>,
        watermark_after: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            &format!(
                "UPDATE collection_runs SET finished_at = {NOW}, status = ?2, rows = ?3, bytes = ?4, \
                 error = ?5, watermark_after = ?6, \
                 duration_ms = CAST((julianday('now') - julianday(started_at)) * 86400000 AS INTEGER) \
                 WHERE id = ?1"
            ),
            params![run_id, status.as_str(), rows, bytes, error, watermark_after],
        )?;
        if changed == 0 {
            return Err(StoreError::Invalid(format!("run {run_id} not found")));
        }
        Ok(())
    }

    /// Publish mid-run progress so the console can draw a real progress bar.
    ///
    /// Only rows still `running` are touched: a run that already finished keeps
    /// its authoritative totals from [`Store::finish_run`].
    pub fn touch_run_progress(&self, run_id: i64, pages: i64, rows: i64, bytes: i64) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE collection_runs SET pages = ?2, rows = ?3, bytes = ?4 \
             WHERE id = ?1 AND status = 'running'",
            params![run_id, pages, rows, bytes],
        )?;
        Ok(())
    }

    /// Start time of the newest run for a task, used by the scheduler.
    pub fn latest_run_started_at(&self, task_id: i64) -> Result<Option<String>> {
        let conn = self.read()?;
        Ok(conn
            .query_row(
                "SELECT started_at FROM collection_runs WHERE task_id = ?1 \
                 ORDER BY id DESC LIMIT 1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Insert or replace one daily market fact row. Corrections are explicit
    /// and replace the row for that trade date; derived states are never stored.
    pub fn upsert_market_daily_fact(&self, fact: &MarketDailyFact) -> Result<()> {
        let conn = self.conn()?;
        crate::batch::write_market_daily_fact(&conn, fact)
    }

    pub fn get_market_daily_fact(&self, trade_date: &str) -> Result<Option<MarketDailyFact>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT trade_date, up_count, down_count, limit_up_count, limit_down_count,
                        broken_count, broken_rate, promotion_1to2, promotion_2to3,
                        prev_limit_premium, prev_lianban_premium, max_ladder_height,
                        big_loss_count, heat_synthetic, turnover_wan_yi, index_pct,
                        data_version, source_run_ids, available_at, captured_at
                 FROM market_daily_fact WHERE trade_date = ?1",
                params![trade_date],
                market_fact_from_row,
            )
            .optional()?;
        Ok(row)
    }

    /// Facts ordered oldest to newest; both bounds are inclusive.
    pub fn list_market_daily_facts(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<MarketDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, up_count, down_count, limit_up_count, limit_down_count,
                    broken_count, broken_rate, promotion_1to2, promotion_2to3,
                    prev_limit_premium, prev_lianban_premium, max_ladder_height,
                    big_loss_count, heat_synthetic, turnover_wan_yi, index_pct,
                    data_version, source_run_ids, available_at, captured_at
             FROM market_daily_fact
             WHERE (?1 IS NULL OR trade_date >= ?1) AND (?2 IS NULL OR trade_date <= ?2)
             ORDER BY trade_date ASC",
        )?;
        let mut rows = statement.query(params![from, to])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(market_fact_from_row(row)?);
        }
        Ok(facts)
    }

    pub fn upsert_theme_daily_fact(&self, fact: &ThemeDailyFact) -> Result<()> {
        let conn = self.conn()?;
        crate::batch::write_theme_daily_fact(&conn, fact)
    }

    pub fn upsert_stock_limit_daily_fact(&self, fact: &StockLimitDailyFact) -> Result<()> {
        let conn = self.conn()?;
        crate::batch::write_stock_limit_daily_fact(&conn, fact)
    }

    pub fn upsert_new_high_leader_daily_fact(&self, fact: &NewHighLeaderDailyFact) -> Result<()> {
        let conn = self.conn()?;
        crate::batch::write_new_high_leader_daily_fact(&conn, fact)
    }

    /// T2 theme facts for one trade date, ordered deterministically.
    pub fn list_theme_daily_facts(&self, trade_date: &str) -> Result<Vec<ThemeDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, theme_code, theme_name, member_count, limit_up_count,
                    lianban_count, highest_ladder_level, total_seal_amount, turnover_wan_yi,
                    limit_up_reason, data_version, source_run_ids, available_at, captured_at
             FROM theme_daily_fact
             WHERE trade_date = ?1
             ORDER BY (limit_up_count IS NULL) ASC, limit_up_count DESC, theme_code ASC",
        )?;
        let mut rows = statement.query(params![trade_date])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(theme_daily_fact_from_row(row)?);
        }
        Ok(facts)
    }

    /// T3 stock-limit facts for one trade date, ordered by code.
    pub fn list_stock_limit_daily_facts(
        &self,
        trade_date: &str,
    ) -> Result<Vec<StockLimitDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, code, theme_code, limit_status, limit_streak, ladder_level,
                    limit_up_count, seal_amount, seal_to_float, year_limit_up_days,
                    alignment, data_version, source_run_ids, available_at, captured_at
             FROM stock_limit_daily
             WHERE trade_date = ?1
             ORDER BY code ASC",
        )?;
        let mut rows = statement.query(params![trade_date])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(stock_limit_daily_fact_from_row(row)?);
        }
        Ok(facts)
    }

    /// T4 new-high leader facts for one trade date, ordered by new-high count.
    pub fn list_new_high_leader_daily_facts(
        &self,
        trade_date: &str,
    ) -> Result<Vec<NewHighLeaderDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, board_code, board_name, new_high_member_count,
                    turnover_wan_yi, leader_code, leader_name, data_version,
                    source_run_ids, available_at, captured_at
             FROM new_high_leader_daily
             WHERE trade_date = ?1
             ORDER BY (new_high_member_count IS NULL) ASC, new_high_member_count DESC,
                      board_code ASC",
        )?;
        let mut rows = statement.query(params![trade_date])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(new_high_leader_daily_fact_from_row(row)?);
        }
        Ok(facts)
    }

    /// T2 theme facts in an optional inclusive date range, oldest first.
    pub fn list_theme_daily_facts_range(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<ThemeDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, theme_code, theme_name, member_count, limit_up_count,
                    lianban_count, highest_ladder_level, total_seal_amount, turnover_wan_yi,
                    limit_up_reason, data_version, source_run_ids, available_at, captured_at
             FROM theme_daily_fact
             WHERE (?1 IS NULL OR trade_date >= ?1) AND (?2 IS NULL OR trade_date <= ?2)
             ORDER BY trade_date ASC, theme_code ASC",
        )?;
        let mut rows = statement.query(params![from, to])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(theme_daily_fact_from_row(row)?);
        }
        Ok(facts)
    }

    /// T3 stock-limit facts in an optional inclusive date range, oldest first.
    pub fn list_stock_limit_daily_facts_range(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<StockLimitDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, code, theme_code, limit_status, limit_streak, ladder_level,
                    limit_up_count, seal_amount, seal_to_float, year_limit_up_days,
                    alignment, data_version, source_run_ids, available_at, captured_at
             FROM stock_limit_daily
             WHERE (?1 IS NULL OR trade_date >= ?1) AND (?2 IS NULL OR trade_date <= ?2)
             ORDER BY trade_date ASC, code ASC",
        )?;
        let mut rows = statement.query(params![from, to])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(stock_limit_daily_fact_from_row(row)?);
        }
        Ok(facts)
    }

    /// T4 new-high leader facts in an optional inclusive date range, oldest first.
    pub fn list_new_high_leader_daily_facts_range(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<NewHighLeaderDailyFact>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, board_code, board_name, new_high_member_count,
                    turnover_wan_yi, leader_code, leader_name, data_version,
                    source_run_ids, available_at, captured_at
             FROM new_high_leader_daily
             WHERE (?1 IS NULL OR trade_date >= ?1) AND (?2 IS NULL OR trade_date <= ?2)
             ORDER BY trade_date ASC,
                      (new_high_member_count IS NULL) ASC, new_high_member_count DESC,
                      board_code ASC",
        )?;
        let mut rows = statement.query(params![from, to])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            facts.push(new_high_leader_daily_fact_from_row(row)?);
        }
        Ok(facts)
    }

    /// Sorted distinct trade dates present in any T2–T4 layer fact table.
    pub fn list_layer_fact_dates(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<String>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT DISTINCT trade_date FROM (
                SELECT trade_date FROM theme_daily_fact
                UNION ALL SELECT trade_date FROM stock_limit_daily
                UNION ALL SELECT trade_date FROM new_high_leader_daily
             )
             WHERE (?1 IS NULL OR trade_date >= ?1) AND (?2 IS NULL OR trade_date <= ?2)
             ORDER BY trade_date ASC",
        )?;
        let mut rows = statement.query(params![from, to])?;
        let mut dates = Vec::new();
        while let Some(row) = rows.next()? {
            dates.push(row.get(0)?);
        }
        Ok(dates)
    }

    /// Latest trade date present in any T2–T4 layer fact table.
    pub fn latest_layer_fact_date(&self) -> Result<Option<String>> {
        let conn = self.read()?;
        let value = conn.query_row(
            "SELECT MAX(trade_date) FROM (
                SELECT trade_date FROM theme_daily_fact
                UNION ALL SELECT trade_date FROM stock_limit_daily
                UNION ALL SELECT trade_date FROM new_high_leader_daily
            )",
            [],
            |row| row.get(0),
        )?;
        Ok(value)
    }

    /// Daily index bars for an index code, oldest first. Used only as an
    /// optional inputs for the market rule layer; no index data means rules
    /// that require it are reported as skipped, never approximated.
    pub fn list_index_daily_bars(&self, code: &str) -> Result<Vec<KlineRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT trade_date, high, low, close
             FROM kline_bars
             WHERE code = ?1 AND period = 'day' AND adjust = 'none'
             ORDER BY trade_date ASC, source ASC",
        )?;
        let mut rows = statement.query(params![code])?;
        let mut bars = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        while let Some(row) = rows.next()? {
            let trade_date: String = row.get(0)?;
            if !seen.insert(trade_date.clone()) {
                continue;
            }
            bars.push(KlineRow {
                code: code.to_owned(),
                source: "index".to_owned(),
                period: "day".to_owned(),
                adjust: "none".to_owned(),
                trade_date,
                open: None,
                high: row.get(1)?,
                low: row.get(2)?,
                close: row.get(3)?,
                volume: None,
                amount: None,
            });
        }
        Ok(bars)
    }

    /// Append one research run with its steps, report, claims and tool trace
    /// in a single transaction. Reports/claims/tool calls are never updated.
    pub fn insert_research_bundle(&self, bundle: &NewResearchBundle) -> Result<i64> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO research_runs(
                trade_date, decision_digest, facts_digest, rule_version, param_version,
                provider, status, idempotency_key, error, created_at, finished_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                bundle.run.trade_date,
                bundle.run.decision_digest,
                bundle.run.facts_digest,
                bundle.run.rule_version,
                bundle.run.param_version,
                bundle.run.provider,
                bundle.run.status,
                bundle.run.idempotency_key,
                bundle.run.error,
                bundle.run.created_at,
                bundle.run.finished_at,
            ],
        )?;
        let run_id = tx.last_insert_rowid();
        for step in &bundle.steps {
            tx.execute(
                "INSERT INTO research_steps(run_id, seq, kind, status, summary, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    run_id,
                    step.seq,
                    step.kind,
                    step.status,
                    step.summary,
                    step.created_at
                ],
            )?;
        }
        tx.execute(
            "INSERT INTO research_reports(
                run_id, trade_date, decision_digest, title, summary, body, disclaimer, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                run_id,
                bundle.report.trade_date,
                bundle.report.decision_digest,
                bundle.report.title,
                bundle.report.summary,
                bundle.report.body,
                bundle.report.disclaimer,
                bundle.report.created_at,
            ],
        )?;
        let report_id = tx.last_insert_rowid();
        for claim in &bundle.claims {
            tx.execute(
                "INSERT INTO research_claims(
                    run_id, report_id, seq, claim_type, text, citations_json, verdict, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    report_id,
                    claim.seq,
                    claim.claim_type,
                    claim.text,
                    claim.citations_json,
                    claim.verdict,
                    claim.created_at,
                ],
            )?;
        }
        for call in &bundle.tool_calls {
            tx.execute(
                "INSERT INTO research_tool_calls(
                    run_id, seq, tool, args_json, result_digest, status, error, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run_id,
                    call.seq,
                    call.tool,
                    call.args_json,
                    call.result_digest,
                    call.status,
                    call.error,
                    call.created_at,
                ],
            )?;
        }
        tx.commit()?;
        Ok(run_id)
    }

    pub fn get_research_run(&self, id: i64) -> Result<Option<ResearchRun>> {
        let conn = self.read()?;
        let sql = format!("SELECT {RESEARCH_RUN_COLUMNS} FROM research_runs WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], research_run_from_row)
            .optional()?)
    }

    pub fn get_research_run_by_idempotency_key(&self, key: &str) -> Result<Option<ResearchRun>> {
        let conn = self.read()?;
        let sql =
            format!("SELECT {RESEARCH_RUN_COLUMNS} FROM research_runs WHERE idempotency_key = ?1");
        Ok(conn
            .query_row(&sql, params![key], research_run_from_row)
            .optional()?)
    }

    pub fn list_research_runs(
        &self,
        trade_date: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ResearchRun>> {
        let conn = self.read()?;
        let sql = format!(
            "SELECT {RESEARCH_RUN_COLUMNS} FROM research_runs
             WHERE (?1 IS NULL OR trade_date = ?1)
             ORDER BY id DESC LIMIT ?2"
        );
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map(params![trade_date, limit], research_run_from_row)?;
        let mut runs = Vec::new();
        for row in rows {
            runs.push(row?);
        }
        Ok(runs)
    }

    pub fn get_research_report(&self, run_id: i64) -> Result<Option<ResearchReport>> {
        let conn = self.read()?;
        Ok(conn
            .query_row(
                "SELECT id, run_id, trade_date, decision_digest, title, summary, body,
                        disclaimer, created_at
                 FROM research_reports WHERE run_id = ?1 ORDER BY id DESC LIMIT 1",
                params![run_id],
                research_report_from_row,
            )
            .optional()?)
    }

    pub fn list_research_steps(&self, run_id: i64) -> Result<Vec<ResearchStep>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, run_id, seq, kind, status, summary, created_at
             FROM research_steps WHERE run_id = ?1 ORDER BY seq ASC, id ASC",
        )?;
        let rows = statement.query_map(params![run_id], research_step_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_research_claims(&self, run_id: i64) -> Result<Vec<ResearchClaim>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, run_id, report_id, seq, claim_type, text, citations_json, verdict, created_at
             FROM research_claims WHERE run_id = ?1 ORDER BY seq ASC, id ASC",
        )?;
        let rows = statement.query_map(params![run_id], research_claim_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_research_tool_calls(&self, run_id: i64) -> Result<Vec<ResearchToolCall>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, run_id, seq, tool, args_json, result_digest, status, error, created_at
             FROM research_tool_calls WHERE run_id = ?1 ORDER BY seq ASC, id ASC",
        )?;
        let rows = statement.query_map(params![run_id], research_tool_call_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn insert_decision_replay(&self, replay: &NewDecisionReplay) -> Result<i64> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO decision_replays
             (from_date, to_date, pre_registration, rule_version, param_version, result_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                replay.from_date,
                replay.to_date,
                replay.pre_registration,
                replay.rule_version,
                replay.param_version,
                replay.result_json,
                replay.created_at,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Inserts a brief, or returns the existing row id when the same
    /// `(kind, brief_date, decision_trade_date, versions, provider)` was already
    /// recorded. The bool is `true` only for a newly appended row.
    pub fn insert_decision_brief(&self, brief: &NewDecisionBrief) -> Result<(i64, bool)> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "INSERT OR IGNORE INTO decision_briefs
             (kind, brief_date, decision_trade_date, rule_version, param_version,
              title, body, disclaimer, source, provider, citations_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                brief.kind,
                brief.brief_date,
                brief.decision_trade_date,
                brief.rule_version,
                brief.param_version,
                brief.title,
                brief.body,
                brief.disclaimer,
                brief.source,
                brief.provider,
                brief.citations_json,
                brief.created_at,
            ],
        )?;
        if changed > 0 {
            return Ok((conn.last_insert_rowid(), true));
        }
        let id = conn.query_row(
            "SELECT id FROM decision_briefs
             WHERE kind = ?1 AND brief_date = ?2 AND decision_trade_date = ?3
               AND rule_version = ?4 AND param_version = ?5 AND provider = ?6",
            params![
                brief.kind,
                brief.brief_date,
                brief.decision_trade_date,
                brief.rule_version,
                brief.param_version,
                brief.provider,
            ],
            |row| row.get(0),
        )?;
        Ok((id, false))
    }

    pub fn insert_llm_call_log(&self, entry: &NewLlmCallLog) -> Result<i64> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO llm_call_log
             (task, provider, model, prompt_version, status, error_code,
              prompt_tokens, completion_tokens, total_tokens, duration_ms, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                entry.task,
                entry.provider,
                entry.model,
                entry.prompt_version,
                entry.status,
                entry.error_code,
                entry.prompt_tokens,
                entry.completion_tokens,
                entry.total_tokens,
                entry.duration_ms,
                entry.created_at,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Token/call usage since an ISO-8601 UTC timestamp (inclusive). Only
    /// metadata rows exist, so this never touches prompt or response text.
    pub fn llm_usage_since(&self, since: &str) -> Result<LlmUsage> {
        let conn = self.read()?;
        Ok(conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(prompt_tokens), 0),
                    COALESCE(SUM(completion_tokens), 0),
                    COALESCE(SUM(total_tokens), 0)
             FROM llm_call_log WHERE created_at >= ?1",
            params![since],
            |row| {
                Ok(LlmUsage {
                    calls: row.get(0)?,
                    prompt_tokens: row.get(1)?,
                    completion_tokens: row.get(2)?,
                    total_tokens: row.get(3)?,
                })
            },
        )?)
    }

    pub fn list_llm_call_logs(&self, limit: usize) -> Result<Vec<LlmCallLog>> {
        let conn = self.read()?;
        let sql =
            format!("SELECT {LLM_CALL_LOG_COLUMNS} FROM llm_call_log ORDER BY id DESC LIMIT ?1");
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map(params![limit], llm_call_log_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_decision_brief(&self, id: i64) -> Result<Option<DecisionBrief>> {
        let conn = self.read()?;
        let sql = format!("SELECT {DECISION_BRIEF_COLUMNS} FROM decision_briefs WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], decision_brief_from_row)
            .optional()?)
    }

    pub fn list_decision_briefs(
        &self,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<DecisionBrief>> {
        let conn = self.read()?;
        let sql = format!(
            "SELECT {DECISION_BRIEF_COLUMNS} FROM decision_briefs
             WHERE (?1 IS NULL OR kind = ?1)
             ORDER BY id DESC LIMIT ?2"
        );
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map(params![kind, limit], decision_brief_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_paper_positions(&self, trade_date: &str) -> Result<Vec<PaperPosition>> {
        let conn = self.read()?;
        let sql = format!(
            "SELECT {PAPER_POSITION_COLUMNS} FROM decision_paper_positions
             WHERE trade_date = ?1
             ORDER BY weight_pct DESC, code ASC"
        );
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map(params![trade_date], paper_position_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_paper_position(&self, id: i64) -> Result<Option<PaperPosition>> {
        let conn = self.read()?;
        let sql =
            format!("SELECT {PAPER_POSITION_COLUMNS} FROM decision_paper_positions WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], paper_position_from_row)
            .optional()?)
    }

    pub fn insert_paper_position(&self, position: &NewPaperPosition) -> Result<Option<i64>> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "INSERT OR IGNORE INTO decision_paper_positions
             (trade_date, code, name, theme, weight_pct, note, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                position.trade_date,
                position.code,
                position.name,
                position.theme,
                position.weight_pct,
                position.note,
                position.created_at,
                position.updated_at,
            ],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        Ok(Some(conn.last_insert_rowid()))
    }

    pub fn update_paper_position(&self, position: &PaperPositionUpdate) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE decision_paper_positions
             SET code = ?1, name = ?2, theme = ?3, weight_pct = ?4, note = ?5, updated_at = ?6
             WHERE id = ?7
               AND NOT EXISTS (
                   SELECT 1 FROM decision_paper_positions
                   WHERE trade_date = ?8 AND code = ?1 AND id <> ?7
               )",
            params![
                position.code,
                position.name,
                position.theme,
                position.weight_pct,
                position.note,
                position.updated_at,
                position.id,
                position.trade_date,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn delete_paper_position(&self, id: i64) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "DELETE FROM decision_paper_positions WHERE id = ?1",
            params![id],
        )?;
        Ok(changed > 0)
    }

    pub fn get_decision_replay(&self, id: i64) -> Result<Option<DecisionReplay>> {
        let conn = self.read()?;
        let sql = format!("SELECT {DECISION_REPLAY_COLUMNS} FROM decision_replays WHERE id = ?1");
        Ok(conn
            .query_row(&sql, params![id], decision_replay_from_row)
            .optional()?)
    }

    pub fn list_decision_replays(&self, limit: usize) -> Result<Vec<DecisionReplay>> {
        let conn = self.read()?;
        let sql = format!(
            "SELECT {DECISION_REPLAY_COLUMNS} FROM decision_replays ORDER BY id DESC LIMIT ?1"
        );
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map(params![limit], decision_replay_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_minute(
        &self,
        code: &str,
        trade_date: &str,
        minute: &str,
        price: Option<f64>,
        volume: Option<f64>,
        amount: Option<f64>,
        avg_price: Option<f64>,
        run_id: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn()?;
        batch::write_minutes(
            &conn,
            &[MinuteRow {
                code: code.to_owned(),
                trade_date: trade_date.to_owned(),
                minute: minute.to_owned(),
                price,
                volume,
                amount,
                avg_price,
            }],
            run_id,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_tick(
        &self,
        code: &str,
        trade_date: &str,
        seq: i64,
        time: Option<&str>,
        price: Option<f64>,
        volume: Option<f64>,
        side: Option<&str>,
        run_id: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn()?;
        batch::write_ticks(
            &conn,
            &[TickRow {
                code: code.to_owned(),
                trade_date: trade_date.to_owned(),
                seq,
                time: time.map(str::to_owned),
                price,
                volume,
                side: side.map(str::to_owned),
            }],
            run_id,
        )?;
        Ok(())
    }

    pub fn upsert_f10_document(
        &self,
        code: &str,
        entry: &str,
        section: &str,
        payload: &Value,
        fetched_at: &str,
        run_id: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn()?;
        batch::write_f10_document(&conn, code, entry, section, payload, fetched_at, run_id)
    }

    pub fn list_minutes(
        &self,
        code: Option<&str>,
        trade_date: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MinuteRow>> {
        self.list_minutes_range(code, trade_date, None, None, limit, offset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_minutes_range(
        &self,
        code: Option<&str>,
        trade_date: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MinuteRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, trade_date, minute, price, volume, amount, avg_price \
             FROM minute_bars WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR trade_date = ?2) \
             AND (?3 IS NULL OR trade_date >= ?3) AND (?4 IS NULL OR trade_date <= ?4) \
             ORDER BY trade_date DESC, minute ASC LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            trade_date,
            from,
            to,
            limit.clamp(1, 5000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(MinuteRow {
                code: row.get(0)?,
                trade_date: row.get(1)?,
                minute: row.get(2)?,
                price: row.get(3)?,
                volume: row.get(4)?,
                amount: row.get(5)?,
                avg_price: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn list_ticks(
        &self,
        code: Option<&str>,
        trade_date: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<TickRow>> {
        self.list_ticks_range(code, trade_date, None, None, limit, offset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_ticks_range(
        &self,
        code: Option<&str>,
        trade_date: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<TickRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, trade_date, seq, time, price, volume, side FROM trade_ticks \
             WHERE (?1 IS NULL OR code = ?1) AND (?2 IS NULL OR trade_date = ?2) \
             AND (?3 IS NULL OR trade_date >= ?3) AND (?4 IS NULL OR trade_date <= ?4) \
             ORDER BY trade_date DESC, seq ASC LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            trade_date,
            from,
            to,
            limit.clamp(1, 5000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(TickRow {
                code: row.get(0)?,
                trade_date: row.get(1)?,
                seq: row.get(2)?,
                time: row.get(3)?,
                price: row.get(4)?,
                volume: row.get(5)?,
                side: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn list_f10(
        &self,
        code: Option<&str>,
        entry: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<F10Row>> {
        self.list_f10_range(code, entry, None, None, limit, offset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_f10_range(
        &self,
        code: Option<&str>,
        entry: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<F10Row>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, entry, section, fetched_at FROM f10_documents \
             WHERE (?1 IS NULL OR code = ?1) AND (?2 IS NULL OR entry = ?2) \
             AND (?3 IS NULL OR substr(fetched_at, 1, 10) >= ?3) \
             AND (?4 IS NULL OR substr(fetched_at, 1, 10) <= ?4) \
             ORDER BY fetched_at DESC, code LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            entry,
            from,
            to,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(F10Row {
                code: row.get(0)?,
                entry: row.get(1)?,
                section: row.get(2)?,
                fetched_at: row.get(3)?,
            });
        }
        Ok(out)
    }

    pub fn get_f10_document(
        &self,
        code: &str,
        entry: &str,
        section: &str,
    ) -> Result<Option<Value>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT payload_json FROM f10_documents WHERE code = ?1 AND entry = ?2 \
             AND section = ?3",
        )?;
        let mut rows = statement.query(params![code, entry, section])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let body: String = row.get(0)?;
        Ok(Some(
            serde_json::from_str(&body).map_err(|error| StoreError::Invalid(error.to_string()))?,
        ))
    }

    pub fn upsert_financial_snapshot(
        &self,
        row: &FinancialSnapshotRow,
        run_id: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn()?;
        batch::write_financial_snapshot(&conn, &batch::FinancialSnapshot::from(row), run_id)
    }

    pub fn list_financial_snapshots(
        &self,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<FinancialSnapshotRow>> {
        self.list_financial_snapshots_range(code, None, None, limit, offset)
    }

    pub fn list_financial_snapshots_range(
        &self,
        code: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<FinancialSnapshotRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, updated_date, ipo_date, eps, bvps, total_assets, net_assets, revenue, \
             net_profit, operating_profit, total_shares, float_shares, shareholders, \
             province_code, industry_code FROM financial_snapshots \
             WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR updated_date >= ?2) AND (?3 IS NULL OR updated_date <= ?3) \
             ORDER BY updated_date DESC, code LIMIT ?4 OFFSET ?5",
        )?;
        let mut rows =
            statement.query(params![code, from, to, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(FinancialSnapshotRow {
                code: row.get(0)?,
                updated_date: row.get(1)?,
                ipo_date: row.get(2)?,
                eps: row.get(3)?,
                bvps: row.get(4)?,
                total_assets: row.get(5)?,
                net_assets: row.get(6)?,
                revenue: row.get(7)?,
                net_profit: row.get(8)?,
                operating_profit: row.get(9)?,
                total_shares: row.get(10)?,
                float_shares: row.get(11)?,
                shareholders: row.get(12)?,
                province_code: row.get(13)?,
                industry_code: row.get(14)?,
            });
        }
        Ok(out)
    }

    pub fn count_financial_snapshots(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM financial_snapshots", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn upsert_capital_change(&self, row: &CapitalChangeRow, run_id: Option<i64>) -> Result<()> {
        let conn = self.conn()?;
        batch::write_capital_change(&conn, row, run_id)
    }

    pub fn list_capital_changes(
        &self,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<CapitalChangeRow>> {
        self.list_capital_changes_range(code, None, None, limit, offset)
    }

    pub fn list_capital_changes_range(
        &self,
        code: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<CapitalChangeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, change_date, category, category_name, c1, c2, c3, c4 FROM capital_changes \
             WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR change_date >= ?2) AND (?3 IS NULL OR change_date <= ?3) \
             ORDER BY change_date DESC, code LIMIT ?4 OFFSET ?5",
        )?;
        let mut rows =
            statement.query(params![code, from, to, limit.clamp(1, 5000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(CapitalChangeRow {
                code: row.get(0)?,
                change_date: row.get(1)?,
                category: row.get(2)?,
                category_name: row.get(3)?,
                c1: row.get(4)?,
                c2: row.get(5)?,
                c3: row.get(6)?,
                c4: row.get(7)?,
            });
        }
        Ok(out)
    }

    pub fn count_capital_changes(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM capital_changes", [], |row| row.get(0))?)
    }

    /// `started_at` of the newest run of a task, used to derive its next due time.
    pub fn last_run_started(&self, task_id: i64) -> Result<Option<String>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT started_at FROM collection_runs WHERE task_id = ?1 ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = statement.query(params![task_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_financial_report(
        &self,
        code: &str,
        market_id: i64,
        report_date: &str,
        field_count: i64,
        fields: &[f64],
        source_file: &str,
        fetched_at: &str,
        run_id: Option<i64>,
    ) -> Result<()> {
        let body = serde_json::to_string(fields)
            .map_err(|error| StoreError::Invalid(error.to_string()))?;
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO financial_reports(code, market_id, report_date, field_count, \
             fields_json, source_file, fetched_at, run_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(code, market_id, report_date, source_file) DO UPDATE SET \
             field_count = excluded.field_count, fields_json = excluded.fields_json, \
             fetched_at = excluded.fetched_at, run_id = excluded.run_id",
            params![
                code,
                market_id,
                report_date,
                field_count,
                body,
                source_file,
                fetched_at,
                run_id
            ],
        )?;
        Ok(())
    }

    pub fn list_financial_reports(
        &self,
        code: Option<&str>,
        report_date: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<FinancialReportRow>> {
        self.list_financial_reports_range(code, report_date, None, None, limit, offset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_financial_reports_range(
        &self,
        code: Option<&str>,
        report_date: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<FinancialReportRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, market_id, report_date, field_count, source_file, fetched_at \
             FROM financial_reports WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR report_date = ?2) \
             AND (?3 IS NULL OR report_date >= ?3) AND (?4 IS NULL OR report_date <= ?4) \
             ORDER BY report_date DESC, code LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            report_date,
            from,
            to,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(FinancialReportRow {
                code: row.get(0)?,
                market_id: row.get(1)?,
                report_date: row.get(2)?,
                field_count: row.get(3)?,
                source_file: row.get(4)?,
                fetched_at: row.get(5)?,
            });
        }
        Ok(out)
    }

    /// The positional field array of one report row.
    pub fn get_financial_report_fields(
        &self,
        code: &str,
        report_date: &str,
        source_file: &str,
    ) -> Result<Option<Vec<f64>>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT fields_json FROM financial_reports WHERE code = ?1 AND report_date = ?2 \
             AND source_file = ?3",
        )?;
        let mut rows = statement.query(params![code, report_date, source_file])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let body: String = row.get(0)?;
        let fields: Vec<f64> =
            serde_json::from_str(&body).map_err(|error| StoreError::Invalid(error.to_string()))?;
        Ok(Some(fields))
    }

    pub fn count_financial_reports(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM financial_reports", [], |row| {
                row.get(0)
            })?,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_financial_archive(
        &self,
        filename: &str,
        records: i64,
        reports: i64,
        field_count: Option<i64>,
        status: &str,
        error: Option<&str>,
        fetched_at: &str,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO financial_archives(filename, records, reports, field_count, status, \
             error, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(filename) DO UPDATE SET records = excluded.records, \
             reports = excluded.reports, field_count = excluded.field_count, \
             status = excluded.status, error = excluded.error, fetched_at = excluded.fetched_at",
            params![
                filename,
                records,
                reports,
                field_count,
                status,
                error,
                fetched_at
            ],
        )?;
        Ok(())
    }

    pub fn list_financial_archives(&self, limit: i64) -> Result<Vec<FinancialArchiveRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT filename, records, reports, field_count, status, error, fetched_at \
             FROM financial_archives ORDER BY fetched_at DESC LIMIT ?1",
        )?;
        let mut rows = statement.query(params![limit.clamp(1, 200)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(FinancialArchiveRow {
                filename: row.get(0)?,
                records: row.get(1)?,
                reports: row.get(2)?,
                field_count: row.get(3)?,
                status: row.get(4)?,
                error: row.get(5)?,
                fetched_at: row.get(6)?,
            });
        }
        Ok(out)
    }

    /// Most recent runs across all tasks, newest first.
    pub fn recent_runs(&self, limit: i64) -> Result<Vec<RunSummary>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, task_id, \"trigger\", mode, status, rows, bytes, pages, total_shards, \
             watermark_before, watermark_after, started_at, finished_at, duration_ms, error \
             FROM collection_runs ORDER BY id DESC LIMIT ?1",
        )?;
        let mut rows = statement.query(params![limit.max(1)])?;
        let mut runs = Vec::new();
        while let Some(row) = rows.next()? {
            runs.push(read_run_summary(row)?);
        }
        Ok(runs)
    }

    /// Recent runs with optional task/status/trigger/time filters.
    ///
    /// `from` and `to` are inclusive UTC ISO bounds as stored in `started_at`;
    /// the HTTP layer normalizes bare dates before calling this.
    #[allow(clippy::too_many_arguments)]
    pub fn recent_runs_filtered(
        &self,
        task_id: Option<i64>,
        status: Option<&str>,
        trigger: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<RunSummary>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, task_id, \"trigger\", mode, status, rows, bytes, pages, total_shards, \
             watermark_before, watermark_after, started_at, finished_at, duration_ms, error \
             FROM collection_runs \
             WHERE (?1 IS NULL OR task_id = ?1) \
               AND (?2 IS NULL OR status = ?2) \
               AND (?3 IS NULL OR \"trigger\" = ?3) \
               AND (?4 IS NULL OR started_at >= ?4) \
               AND (?5 IS NULL OR started_at <= ?5) \
             ORDER BY id DESC LIMIT ?6 OFFSET ?7",
        )?;
        let mut rows = statement.query(params![
            task_id,
            status,
            trigger,
            from,
            to,
            limit.clamp(1, 500),
            offset.max(0),
        ])?;
        let mut runs = Vec::new();
        while let Some(row) = rows.next()? {
            runs.push(read_run_summary(row)?);
        }
        Ok(runs)
    }

    /// Total number of runs matching the same filters as [`recent_runs_filtered`].
    pub fn count_runs_filtered(
        &self,
        task_id: Option<i64>,
        status: Option<&str>,
        trigger: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<i64> {
        let conn = self.read()?;
        let total = conn.query_row(
            "SELECT COUNT(*) FROM collection_runs \
             WHERE (?1 IS NULL OR task_id = ?1) \
               AND (?2 IS NULL OR status = ?2) \
               AND (?3 IS NULL OR \"trigger\" = ?3) \
               AND (?4 IS NULL OR started_at >= ?4) \
               AND (?5 IS NULL OR started_at <= ?5)",
            params![task_id, status, trigger, from, to],
            |row| row.get(0),
        )?;
        Ok(total)
    }

    /// The newest run per task, keyed by task id.
    pub fn latest_runs_per_task(&self) -> Result<std::collections::HashMap<i64, RunSummary>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, task_id, \"trigger\", mode, status, rows, bytes, pages, total_shards, \
             watermark_before, watermark_after, started_at, finished_at, duration_ms, error \
             FROM collection_runs \
             WHERE id IN (SELECT MAX(id) FROM collection_runs GROUP BY task_id)",
        )?;
        let mut rows = statement.query([])?;
        let mut runs = std::collections::HashMap::new();
        while let Some(row) = rows.next()? {
            let run = read_run_summary(row)?;
            runs.insert(run.task_id, run);
        }
        Ok(runs)
    }

    /// One run row, for the per-run detail endpoint.
    pub fn get_run(&self, run_id: i64) -> Result<Option<RunSummary>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT id, task_id, \"trigger\", mode, status, rows, bytes, pages, total_shards, \
                 watermark_before, watermark_after, started_at, finished_at, duration_ms, error \
                 FROM collection_runs WHERE id = ?1",
                params![run_id],
                read_run_summary,
            )
            .optional()?;
        Ok(row)
    }

    /// Rows written by the given tasks since an ISO-8601 timestamp.
    ///
    /// The caller owns the meaning of "since" (the console uses Shanghai
    /// midnight), so this stays timezone-free. An empty task list is zero
    /// rather than a query with `IN ()`.
    pub fn rows_written_since(&self, task_ids: &[i64], since: &str) -> Result<i64> {
        if task_ids.is_empty() {
            return Ok(0);
        }
        let conn = self.read()?;
        let placeholders = std::iter::repeat_n("?", task_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT COALESCE(SUM(rows), 0) FROM collection_runs \
             WHERE started_at >= ? AND task_id IN ({placeholders})"
        );
        let mut values: Vec<SqlValue> = Vec::with_capacity(task_ids.len() + 1);
        values.push(SqlValue::Text(since.to_owned()));
        values.extend(task_ids.iter().map(|id| SqlValue::Integer(*id)));
        let total = conn.query_row(&sql, rusqlite::params_from_iter(values.iter()), |row| {
            row.get(0)
        })?;
        Ok(total)
    }

    /// The most recent run per task, keyed by task id.
    ///
    /// Used by the schedule endpoint as the interval anchor. One grouped query
    /// instead of one query per task: the task list is small but not fixed.
    pub fn last_started_per_task(&self) -> Result<std::collections::HashMap<i64, String>> {
        let conn = self.read()?;
        let mut statement =
            conn.prepare("SELECT task_id, MAX(started_at) FROM collection_runs GROUP BY task_id")?;
        let mut rows = statement.query([])?;
        let mut starts = std::collections::HashMap::new();
        while let Some(row) = rows.next()? {
            let task_id: i64 = row.get(0)?;
            let started_at: Option<String> = row.get(1)?;
            if let Some(started_at) = started_at {
                starts.insert(task_id, started_at);
            }
        }
        Ok(starts)
    }

    pub fn get_dataset_state(
        &self,
        dataset: &str,
        scope_key: &str,
    ) -> Result<Option<DatasetState>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT dataset, scope_key, watermark, last_full_at, last_incremental_at, \
                 last_run_id, status, rows, last_attempt_at, last_error, \
                 consecutive_failures, updated_at \
                 FROM dataset_state WHERE dataset = ?1 AND scope_key = ?2",
                params![dataset, scope_key],
                read_dataset_state,
            )
            .optional()?;
        Ok(row)
    }

    /// Every dataset row, for the monitoring endpoint.
    ///
    /// The table is bounded by (distinct datasets x distinct scopes), which is
    /// tens of rows, so no pagination.
    pub fn list_dataset_states(&self) -> Result<Vec<DatasetState>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT dataset, scope_key, watermark, last_full_at, last_incremental_at, \
             last_run_id, status, rows, last_attempt_at, last_error, \
             consecutive_failures, updated_at \
             FROM dataset_state ORDER BY dataset, scope_key",
        )?;
        let mut rows = statement.query([])?;
        let mut states = Vec::new();
        while let Some(row) = rows.next()? {
            states.push(read_dataset_state(row)?);
        }
        Ok(states)
    }

    /// Freshness expectations, longest prefix first so the caller can take the
    /// first match instead of sorting.
    pub fn list_dataset_expectations(&self) -> Result<Vec<DatasetExpectation>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT dataset_prefix, max_lag_hours, stale_lag_hours \
             FROM dataset_expectations ORDER BY length(dataset_prefix) DESC",
        )?;
        let mut rows = statement.query([])?;
        let mut expectations = Vec::new();
        while let Some(row) = rows.next()? {
            expectations.push(DatasetExpectation {
                dataset_prefix: row.get(0)?,
                max_lag_hours: row.get(1)?,
                stale_lag_hours: row.get(2)?,
            });
        }
        Ok(expectations)
    }

    /// Enabled rules, strongest priority first, for the classifier.
    pub fn list_classify_rules(&self) -> Result<Vec<ClassifyRule>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, category, applies_to, pattern, weight, priority, rule_version \
             FROM news_classify_rules WHERE enabled = 1 ORDER BY priority DESC, id ASC",
        )?;
        let mut rows = statement.query([])?;
        let mut rules = Vec::new();
        while let Some(row) = rows.next()? {
            rules.push(ClassifyRule {
                id: row.get(0)?,
                category: row.get(1)?,
                applies_to: row.get(2)?,
                pattern: row.get(3)?,
                weight: row.get(4)?,
                priority: row.get(5)?,
                rule_version: row.get(6)?,
            });
        }
        Ok(rules)
    }

    /// Articles to classify.
    ///
    /// `all` re-runs the whole table, which is what a rule-version bump needs;
    /// the default only picks up rows the classifier has never touched, so a
    /// routine pass stays proportional to new articles.
    pub fn list_articles_to_classify(&self, limit: i64, all: bool) -> Result<Vec<ClassifyTarget>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, dataset, title, summary FROM news_articles \
             WHERE ?1 = 1 OR category IS NULL \
             ORDER BY published_at DESC, id DESC LIMIT ?2",
        )?;
        let mut rows = statement.query(params![i64::from(all), limit.max(1)])?;
        let mut targets = Vec::new();
        while let Some(row) = rows.next()? {
            targets.push(ClassifyTarget {
                id: row.get(0)?,
                dataset: row.get(1)?,
                title: row.get(2)?,
                summary: row.get(3)?,
            });
        }
        Ok(targets)
    }

    /// Writes one verdict: the primary category on the article, the secondary
    /// labels into `news_article_tags`.
    ///
    /// One transaction because a half-applied verdict (category without tags, or
    /// tags from an older rule version) is worse than no verdict.
    pub fn apply_classification(&self, verdict: &Classification, source: &str) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            &format!(
                "UPDATE news_articles SET category = ?1, importance = ?2, sentiment = ?3, \
                 classified_at = {NOW}, classify_source = ?4, classify_conf = ?5 WHERE id = ?6"
            ),
            params![
                verdict.category,
                verdict.importance,
                verdict.sentiment,
                source,
                verdict.confidence,
                verdict.article_id,
            ],
        )?;
        tx.execute(
            "DELETE FROM news_article_tags WHERE article_id = ?1",
            params![verdict.article_id],
        )?;
        for (tag, weight) in &verdict.tags {
            tx.execute(
                "INSERT OR REPLACE INTO news_article_tags(article_id, tag, weight, source) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![verdict.article_id, tag, weight, source],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Category counts, including the unclassified bucket.
    pub fn classification_stats(&self) -> Result<Vec<(String, i64)>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT COALESCE(category, '<unclassified>') AS bucket, count(*) \
             FROM news_articles GROUP BY bucket ORDER BY count(*) DESC",
        )?;
        let mut rows = statement.query([])?;
        let mut stats = Vec::new();
        while let Some(row) = rows.next()? {
            stats.push((row.get(0)?, row.get(1)?));
        }
        Ok(stats)
    }

    /// The category dictionary, for the UI filter tree.
    pub fn list_categories(&self) -> Result<Vec<NewsCategory>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, parent, name, level, applies_to FROM news_categories \
             WHERE enabled = 1 ORDER BY sort_order ASC",
        )?;
        let mut rows = statement.query([])?;
        let mut categories = Vec::new();
        while let Some(row) = rows.next()? {
            categories.push(NewsCategory {
                code: row.get(0)?,
                parent: row.get(1)?,
                name: row.get(2)?,
                level: row.get(3)?,
                applies_to: row.get(4)?,
            });
        }
        Ok(categories)
    }

    pub fn upsert_dataset_state(&self, state: &DatasetState) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, watermark, last_full_at, \
                 last_incremental_at, last_run_id, status, rows, last_attempt_at, last_error, \
                 consecutive_failures, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 watermark = CASE \
                   WHEN excluded.watermark IS NULL THEN dataset_state.watermark \
                   WHEN dataset_state.watermark IS NULL OR excluded.watermark > dataset_state.watermark \
                   THEN excluded.watermark ELSE dataset_state.watermark END, \
                 last_full_at = excluded.last_full_at, \
                 last_incremental_at = excluded.last_incremental_at, \
                 last_run_id = excluded.last_run_id, status = excluded.status, \
                 rows = excluded.rows, last_attempt_at = excluded.last_attempt_at, \
                 last_error = excluded.last_error, \
                 consecutive_failures = excluded.consecutive_failures, \
                 updated_at = excluded.updated_at"
            ),
            params![
                state.dataset,
                state.scope_key,
                state.watermark,
                state.last_full_at,
                state.last_incremental_at,
                state.last_run_id,
                state.status,
                state.rows,
                state.last_attempt_at,
                state.last_error,
                state.consecutive_failures,
            ],
        )?;
        Ok(())
    }

    /// Opens the attempt window for a dataset.
    ///
    /// Written before any network work, so a run that hangs mid-flight still
    /// shows `running` instead of the previous run's stale `success`.
    pub fn mark_dataset_running(&self, dataset: &str, scope_key: &str, run_id: i64) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, last_run_id, status, rows, \
                 last_attempt_at, consecutive_failures, updated_at) \
                 VALUES (?1, ?2, ?3, 'running', 0, {NOW}, 0, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 last_run_id = excluded.last_run_id, status = 'running', \
                 last_attempt_at = excluded.last_attempt_at, updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, run_id],
        )?;
        Ok(())
    }

    /// Closes the attempt window as a failure.
    ///
    /// `consecutive_failures` increments in SQL rather than in Rust so two
    /// concurrent runs cannot lose a count to a read-modify-write race.
    pub fn mark_dataset_failed(
        &self,
        dataset: &str,
        scope_key: &str,
        run_id: i64,
        error: &str,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, last_run_id, status, rows, \
                 last_attempt_at, last_error, consecutive_failures, updated_at) \
                 VALUES (?1, ?2, ?3, 'failed', 0, {NOW}, ?4, 1, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 last_run_id = excluded.last_run_id, status = 'failed', \
                 last_attempt_at = excluded.last_attempt_at, \
                 last_error = excluded.last_error, \
                 consecutive_failures = dataset_state.consecutive_failures + 1, \
                 updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, run_id, error],
        )?;
        Ok(())
    }

    /// Closes a successful run without touching the watermark.
    ///
    /// News writes its watermark inside the page loop, so the generic
    /// incremental close would either overwrite it with `NULL` or advance it a
    /// second time. This only records "the attempt succeeded".
    pub fn mark_dataset_success(
        &self,
        dataset: &str,
        scope_key: &str,
        run_id: i64,
        rows: i64,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, last_run_id, status, rows, \
                 last_incremental_at, last_attempt_at, consecutive_failures, updated_at) \
                 VALUES (?1, ?2, ?3, 'success', ?4, {NOW}, {NOW}, 0, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 last_run_id = excluded.last_run_id, status = 'success', rows = excluded.rows, \
                 last_incremental_at = excluded.last_incremental_at, \
                 last_attempt_at = excluded.last_attempt_at, last_error = NULL, \
                 consecutive_failures = 0, updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, run_id, rows],
        )?;
        Ok(())
    }

    /// Closes the attempt window as a cooperative pause.
    ///
    /// A pause is not a failure: it must not bump `consecutive_failures`, and
    /// the previous watermark stays in place so a resume continues from it.
    pub fn mark_dataset_paused(&self, dataset: &str, scope_key: &str, run_id: i64) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, last_run_id, status, rows, \
                 last_attempt_at, consecutive_failures, updated_at) \
                 VALUES (?1, ?2, ?3, 'paused', 0, {NOW}, 0, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 last_run_id = excluded.last_run_id, status = 'paused', \
                 last_attempt_at = excluded.last_attempt_at, updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, run_id],
        )?;
        Ok(())
    }

    /// Advance an incremental watermark. Call only after the batch transaction commits.
    pub fn advance_watermark(
        &self,
        dataset: &str,
        scope_key: &str,
        watermark: &str,
        run_id: i64,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, watermark, last_incremental_at, \
                 last_run_id, status, rows, last_attempt_at, consecutive_failures, updated_at) \
                 VALUES (?1, ?2, ?3, {NOW}, ?4, 'success', 0, {NOW}, 0, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 watermark = CASE \
                   WHEN dataset_state.watermark IS NULL OR excluded.watermark > dataset_state.watermark \
                   THEN excluded.watermark ELSE dataset_state.watermark END, \
                 last_incremental_at = excluded.last_incremental_at, \
                 last_run_id = excluded.last_run_id, status = 'success', \
                 last_attempt_at = excluded.last_attempt_at, last_error = NULL, \
                 consecutive_failures = 0, updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, watermark, run_id],
        )?;
        Ok(())
    }

    /// Round-trips a real write to prove the database accepts writes.
    ///
    /// A read-only connection cannot detect a full disk, and neither can any
    /// PRAGMA: the failure mode this catches is "the filesystem refuses the
    /// write", which only an attempted write surfaces. The row is rolled back,
    /// so nothing is left behind — the value written is irrelevant, only the
    /// fact that the page reached the disk matters.
    pub fn probe_writable(&self) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO settings(key, value, updated_at) \
                 VALUES ('__probe__', '', {NOW})"
            ),
            [],
        )?;
        tx.rollback()?;
        Ok(())
    }

    pub fn mark_full(&self, dataset: &str, scope_key: &str, run_id: i64, rows: i64) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, last_full_at, last_run_id, status, \
                 rows, last_attempt_at, consecutive_failures, updated_at) \
                 VALUES (?1, ?2, {NOW}, ?3, 'success', ?4, {NOW}, 0, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 last_full_at = excluded.last_full_at, last_run_id = excluded.last_run_id, \
                 status = 'success', rows = excluded.rows, \
                 last_attempt_at = excluded.last_attempt_at, last_error = NULL, \
                 consecutive_failures = 0, updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, run_id, rows],
        )?;
        Ok(())
    }

    pub fn save_checkpoint(
        &self,
        run_id: i64,
        shard_key: &str,
        cursor: &Value,
        status: &str,
        rows: i64,
    ) -> Result<()> {
        self.write_batch(|batch| batch.save_checkpoint(run_id, shard_key, cursor, status, rows))
    }

    pub fn list_checkpoints(&self, run_id: i64) -> Result<Vec<Checkpoint>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT run_id, shard_key, cursor_json, status, rows, updated_at \
             FROM collection_checkpoints WHERE run_id = ?1 ORDER BY shard_key",
        )?;
        let mut rows = statement.query(params![run_id])?;
        let mut checkpoints = Vec::new();
        while let Some(row) = rows.next()? {
            let cursor_json: String = row.get(2)?;
            checkpoints.push(Checkpoint {
                run_id: row.get(0)?,
                shard_key: row.get(1)?,
                cursor: serde_json::from_str(&cursor_json)?,
                status: row.get(3)?,
                rows: row.get(4)?,
                updated_at: row.get(5)?,
            });
        }
        Ok(checkpoints)
    }

    pub fn upsert_payload(&self, row: &NewPayload<'_>) -> Result<()> {
        self.write_batch(|batch| batch.upsert_payload(row))
    }

    pub fn count_payloads(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM collected_payloads", [], |row| {
                row.get(0)
            })?,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_kline(
        &self,
        code: &str,
        source: &str,
        period: &str,
        adjust: &str,
        trade_date: &str,
        open: Option<f64>,
        high: Option<f64>,
        low: Option<f64>,
        close: Option<f64>,
        volume: Option<f64>,
        amount: Option<f64>,
        run_id: Option<i64>,
    ) -> Result<()> {
        self.write_batch(|batch| {
            batch.upsert_klines(
                &[KlineRow {
                    code: code.to_owned(),
                    source: source.to_owned(),
                    period: period.to_owned(),
                    adjust: adjust.to_owned(),
                    trade_date: trade_date.to_owned(),
                    open,
                    high,
                    low,
                    close,
                    volume,
                    amount,
                }],
                run_id,
            )?;
            Ok(())
        })
    }

    pub fn count_klines(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM kline_bars", [], |row| row.get(0))?)
    }

    /// Distinct symbols with any stored K-line history.
    ///
    /// Backed by `idx_klines_code_date`, so the count walks an index rather
    /// than the bar rows themselves. Used by the preset coverage card.
    pub fn count_distinct_kline_codes(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(DISTINCT code) FROM kline_bars", [], |row| {
                row.get(0)
            })?,
        )
    }

    /// Distinct symbols with a stored financial snapshot.
    pub fn count_distinct_financial_codes(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row(
            "SELECT COUNT(DISTINCT code) FROM financial_snapshots",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn upsert_stock_profile(&self, row: &StockProfileRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_profile(row))
    }

    pub fn upsert_stock_financial_period(&self, row: &StockFinancialPeriodRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_financial_period(row))
    }

    pub fn upsert_stock_financial_metric(&self, row: &StockFinancialMetricRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_financial_metric(row))
    }

    pub fn upsert_stock_valuation_snapshot(&self, row: &StockValuationSnapshotRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_valuation_snapshot(row))
    }

    pub fn upsert_stock_financial_statement(&self, row: &StockFinancialStatementRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_financial_statement(row))
    }

    pub fn upsert_stock_share_capital(&self, row: &StockShareCapitalRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_share_capital(row))
    }

    pub fn upsert_stock_shareholder_count(&self, row: &StockShareholderCountRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_shareholder_count(row))
    }

    pub fn upsert_stock_dividend(&self, row: &StockDividendRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_dividend(row))
    }

    pub fn upsert_stock_business_composition(
        &self,
        row: &StockBusinessCompositionRow,
    ) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_business_composition(row))
    }

    pub fn upsert_stock_capital_change(&self, row: &StockCapitalChangeRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_capital_change(row))
    }

    pub fn upsert_stock_buyback(&self, row: &StockBuybackRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_buyback(row))
    }

    pub fn upsert_stock_restricted_listing(&self, row: &StockRestrictedListingRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_restricted_listing(row))
    }

    pub fn upsert_stock_restricted_detail(&self, row: &StockRestrictedDetailRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_restricted_detail(row))
    }

    pub fn upsert_stock_controller(&self, row: &StockControllerRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_controller(row))
    }

    pub fn upsert_stock_top_shareholder(&self, row: &StockTopShareholderRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_top_shareholder(row))
    }

    pub fn upsert_stock_shareholder_change(&self, row: &StockShareholderChangeRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_shareholder_change(row))
    }

    pub fn upsert_stock_shareholder_change_plan(
        &self,
        row: &StockShareholderChangePlanRow,
    ) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_shareholder_change_plan(row))
    }

    pub fn upsert_stock_institution(&self, row: &StockInstitutionRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_institution(row))
    }

    pub fn upsert_stock_institution_type(&self, row: &StockInstitutionTypeRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_institution_type(row))
    }

    pub fn upsert_stock_profit_forecast(&self, row: &StockProfitForecastRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_profit_forecast(row))
    }

    pub fn upsert_stock_profit_forecast_actual(
        &self,
        row: &StockProfitForecastActualRow,
    ) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_profit_forecast_actual(row))
    }

    pub fn upsert_stock_finance_diagnosis(&self, row: &StockFinanceDiagnosisRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_finance_diagnosis(row))
    }

    pub fn upsert_stock_violation(&self, row: &StockViolationRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_violation(row))
    }

    pub fn upsert_stock_guarantee(&self, row: &StockGuaranteeRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_guarantee(row))
    }

    pub fn upsert_stock_northbound_holding(&self, row: &StockNorthboundHoldingRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_northbound_holding(row))
    }

    pub fn upsert_stock_allotment_date(&self, row: &StockAllotmentDateRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_allotment_date(row))
    }

    pub fn upsert_stock_allotment_detail(&self, row: &StockAllotmentDetailRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_allotment_detail(row))
    }

    pub fn upsert_stock_index_change(&self, row: &StockIndexChangeRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_index_change(row))
    }

    pub fn upsert_stock_f10_raw_row(&self, row: &StockF10RawRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_f10_raw_row(row))
    }

    pub fn upsert_stock_shareholder_ranking(&self, row: &StockShareholderRankingRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_shareholder_ranking(row))
    }

    pub fn upsert_stock_top_circulating_snapshot(
        &self,
        row: &StockTopCirculatingSnapshotRow,
    ) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_top_circulating_snapshot(row))
    }

    pub fn upsert_stock_bond_holder(&self, row: &StockBondHolderRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_bond_holder(row))
    }

    pub fn upsert_stock_overall_rating(&self, row: &StockOverallRatingRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_overall_rating(row))
    }

    pub fn upsert_stock_research_report(&self, row: &StockResearchReportRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_research_report(row))
    }

    pub fn upsert_stock_supervision_measure(&self, row: &StockSupervisionMeasureRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_supervision_measure(row))
    }

    pub fn upsert_stock_finance_review(&self, row: &StockFinanceReviewRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_finance_review(row))
    }

    pub fn upsert_stock_news_cache(&self, row: &StockNewsCacheRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_news_cache(row))
    }

    pub fn upsert_stock_detail_body(&self, row: &StockDetailBodyRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_stock_detail_body(row))
    }

    pub fn get_stock_profile(&self, code: &str) -> Result<Option<StockProfileRow>> {
        use rusqlite::OptionalExtension;
        let conn = self.read()?;
        conn.query_row(
            "SELECT code, name, market, industry_code, industry_name, province_code, ipo_date, \
             total_shares, float_shares, shareholders, stock_type, themes_json, source, \
             fetched_at, run_id FROM stock_profiles WHERE code = ?1",
            params![code],
            |row| {
                Ok(StockProfileRow {
                    code: row.get(0)?,
                    name: row.get(1)?,
                    market: row.get(2)?,
                    industry_code: row.get(3)?,
                    industry_name: row.get(4)?,
                    province_code: row.get(5)?,
                    ipo_date: row.get(6)?,
                    total_shares: row.get(7)?,
                    float_shares: row.get(8)?,
                    shareholders: row.get(9)?,
                    stock_type: row.get(10)?,
                    themes_json: row.get(11)?,
                    source: row.get(12)?,
                    fetched_at: row.get(13)?,
                    run_id: row.get(14)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_stock_financial_periods(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockFinancialPeriodRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, period_type, announced_at, available_at, source, \
             fetched_at, run_id FROM stock_financial_periods WHERE code = ?1 \
             ORDER BY report_date DESC, period_type ASC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockFinancialPeriodRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                period_type: row.get(2)?,
                announced_at: row.get(3)?,
                available_at: row.get(4)?,
                source: row.get(5)?,
                fetched_at: row.get(6)?,
                run_id: row.get(7)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_financial_metrics(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockFinancialMetricRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, period_type, metric_key, value_num, value_text, unit, \
             source, source_field, normalizer_version, fetched_at, run_id \
             FROM stock_financial_metrics WHERE code = ?1 \
             ORDER BY report_date DESC, period_type ASC, metric_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockFinancialMetricRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                period_type: row.get(2)?,
                metric_key: row.get(3)?,
                value_num: row.get(4)?,
                value_text: row.get(5)?,
                unit: row.get(6)?,
                source: row.get(7)?,
                source_field: row.get(8)?,
                normalizer_version: row.get(9)?,
                fetched_at: row.get(10)?,
                run_id: row.get(11)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_valuation_snapshots(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockValuationSnapshotRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, as_of_date, pe_ttm, pe_percentile, pb_mrq, pb_percentile, pcf_ttm, \
             ps_ttm, peg, float_market_cap, total_market_cap, source, fetched_at, run_id \
             FROM stock_valuation_snapshots WHERE code = ?1 \
             ORDER BY as_of_date DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockValuationSnapshotRow {
                code: row.get(0)?,
                as_of_date: row.get(1)?,
                pe_ttm: row.get(2)?,
                pe_percentile: row.get(3)?,
                pb_mrq: row.get(4)?,
                pb_percentile: row.get(5)?,
                pcf_ttm: row.get(6)?,
                ps_ttm: row.get(7)?,
                peg: row.get(8)?,
                float_market_cap: row.get(9)?,
                total_market_cap: row.get(10)?,
                source: row.get(11)?,
                fetched_at: row.get(12)?,
                run_id: row.get(13)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_financial_statements(
        &self,
        code: &str,
        report_type: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockFinancialStatementRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, report_type, industry_template, field_key, field_label, \
             field_note, value_num, value_text, unit, source, normalizer_version, fetched_at, \
             run_id FROM stock_financial_statements WHERE code = ?1 \
             AND (?2 IS NULL OR report_type = ?2) \
             ORDER BY report_date DESC, report_type ASC, field_key ASC, source ASC \
             LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows = statement.query(params![
            code,
            report_type,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockFinancialStatementRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                report_type: row.get(2)?,
                industry_template: row.get(3)?,
                field_key: row.get(4)?,
                field_label: row.get(5)?,
                field_note: row.get(6)?,
                value_num: row.get(7)?,
                value_text: row.get(8)?,
                unit: row.get(9)?,
                source: row.get(10)?,
                normalizer_version: row.get(11)?,
                fetched_at: row.get(12)?,
                run_id: row.get(13)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_share_capital(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockShareCapitalRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, as_of_date, total_shares, circulating_shares, restricted_shares, \
             a_shares, unrestricted_circulating, circulating_total, source, fetched_at, run_id \
             FROM stock_share_capital WHERE code = ?1 \
             ORDER BY as_of_date DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockShareCapitalRow {
                code: row.get(0)?,
                as_of_date: row.get(1)?,
                total_shares: row.get(2)?,
                circulating_shares: row.get(3)?,
                restricted_shares: row.get(4)?,
                a_shares: row.get(5)?,
                unrestricted_circulating: row.get(6)?,
                circulating_total: row.get(7)?,
                source: row.get(8)?,
                fetched_at: row.get(9)?,
                run_id: row.get(10)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_shareholder_counts(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockShareholderCountRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, shareholder_count, avg_shares, shareholders_change_pct, \
             avg_shares_change_pct, avg_market_value_wan, shareholders_change, source, \
             fetched_at, run_id FROM stock_shareholder_counts WHERE code = ?1 \
             ORDER BY report_date DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockShareholderCountRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                shareholder_count: row.get(2)?,
                avg_shares: row.get(3)?,
                shareholders_change_pct: row.get(4)?,
                avg_shares_change_pct: row.get(5)?,
                avg_market_value_wan: row.get(6)?,
                shareholders_change: row.get(7)?,
                source: row.get(8)?,
                fetched_at: row.get(9)?,
                run_id: row.get(10)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_dividends(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockDividendRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, board_date, plan_text, eps, roe_weighted, record_date, \
             ex_dividend_date, progress, progress_code, payout_ratio, distribution_target, source, \
             fetched_at, run_id FROM stock_dividends WHERE code = ?1 \
             ORDER BY report_date DESC, board_date DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockDividendRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                board_date: row.get(2)?,
                plan_text: row.get(3)?,
                eps: row.get(4)?,
                roe_weighted: row.get(5)?,
                record_date: row.get(6)?,
                ex_dividend_date: row.get(7)?,
                progress: row.get(8)?,
                progress_code: row.get(9)?,
                payout_ratio: row.get(10)?,
                distribution_target: row.get(11)?,
                source: row.get(12)?,
                fetched_at: row.get(13)?,
                run_id: row.get(14)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_business_compositions(
        &self,
        code: &str,
        report_date: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockBusinessCompositionRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, category, sequence, item_name, revenue, \
             revenue_share_pct, cost, cost_share_pct, gross_profit, profit_share_pct, \
             gross_margin_pct, source, fetched_at, run_id \
             FROM stock_business_compositions WHERE code = ?1 \
             AND (?2 IS NULL OR report_date = ?2) \
             ORDER BY report_date DESC, category ASC, sequence ASC, item_name ASC, source ASC \
             LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows = statement.query(params![
            code,
            report_date,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockBusinessCompositionRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                category: row.get(2)?,
                sequence: row.get(3)?,
                item_name: row.get(4)?,
                revenue: row.get(5)?,
                revenue_share_pct: row.get(6)?,
                cost: row.get(7)?,
                cost_share_pct: row.get(8)?,
                gross_profit: row.get(9)?,
                profit_share_pct: row.get(10)?,
                gross_margin_pct: row.get(11)?,
                source: row.get(12)?,
                fetched_at: row.get(13)?,
                run_id: row.get(14)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_capital_changes(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockCapitalChangeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, change_date, total_shares_after, total_shares_before, change_shares, \
             change_pct, reason_code, source, fetched_at, run_id FROM stock_capital_changes \
             WHERE code = ?1 ORDER BY change_date DESC, reason_code ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockCapitalChangeRow {
                code: row.get(0)?,
                change_date: row.get(1)?,
                total_shares_after: row.get(2)?,
                total_shares_before: row.get(3)?,
                change_shares: row.get(4)?,
                change_pct: row.get(5)?,
                reason_code: row.get(6)?,
                source: row.get(7)?,
                fetched_at: row.get(8)?,
                run_id: row.get(9)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_buybacks(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockBuybackRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, latest_announcement_date, first_announcement_date, progress, \
             repurchased_shares, repurchased_share_pct, avg_price, planned_amount_cap, start_date, \
             end_date, purpose, latest_close_price, source, fetched_at, run_id \
             FROM stock_buybacks WHERE code = ?1 \
             ORDER BY latest_announcement_date DESC, first_announcement_date DESC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockBuybackRow {
                code: row.get(0)?,
                latest_announcement_date: row.get(1)?,
                first_announcement_date: row.get(2)?,
                progress: row.get(3)?,
                repurchased_shares: row.get(4)?,
                repurchased_share_pct: row.get(5)?,
                avg_price: row.get(6)?,
                planned_amount_cap: row.get(7)?,
                start_date: row.get(8)?,
                end_date: row.get(9)?,
                purpose: row.get(10)?,
                latest_close_price: row.get(11)?,
                source: row.get(12)?,
                fetched_at: row.get(13)?,
                run_id: row.get(14)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_restricted_listings(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockRestrictedListingRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, unlock_date, announcement_date, start_date, unlock_shares, \
             unlock_shares_wan, unlock_market_value_wan, query_date, status, share_source, \
             price, source, fetched_at, run_id FROM stock_restricted_listings WHERE code = ?1 \
             ORDER BY unlock_date DESC, announcement_date DESC, share_source ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockRestrictedListingRow {
                code: row.get(0)?,
                unlock_date: row.get(1)?,
                announcement_date: row.get(2)?,
                start_date: row.get(3)?,
                unlock_shares: row.get(4)?,
                unlock_shares_wan: row.get(5)?,
                unlock_market_value_wan: row.get(6)?,
                query_date: row.get(7)?,
                status: row.get(8)?,
                share_source: row.get(9)?,
                price: row.get(10)?,
                source: row.get(11)?,
                fetched_at: row.get(12)?,
                run_id: row.get(13)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_restricted_details(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockRestrictedDetailRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, unlock_date, shareholder_name, unlock_quantity, announcement_date, \
             reason, query_date, source, fetched_at, run_id FROM stock_restricted_details \
             WHERE code = ?1 ORDER BY unlock_date DESC, shareholder_name ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockRestrictedDetailRow {
                code: row.get(0)?,
                unlock_date: row.get(1)?,
                shareholder_name: row.get(2)?,
                unlock_quantity: row.get(3)?,
                announcement_date: row.get(4)?,
                reason: row.get(5)?,
                query_date: row.get(6)?,
                source: row.get(7)?,
                fetched_at: row.get(8)?,
                run_id: row.get(9)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_controllers(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockControllerRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, controlling_shareholder, actual_controller, \
             ultimate_controller, controlling_share_pct, controlling_total_pct, \
             controlling_shares, control_chain, control_chain_detail, controller_summary, \
             company_full_name, source, fetched_at, run_id FROM stock_controllers \
             WHERE code = ?1 ORDER BY report_date DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockControllerRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                controlling_shareholder: row.get(2)?,
                actual_controller: row.get(3)?,
                ultimate_controller: row.get(4)?,
                controlling_share_pct: row.get(5)?,
                controlling_total_pct: row.get(6)?,
                controlling_shares: row.get(7)?,
                control_chain: row.get(8)?,
                control_chain_detail: row.get(9)?,
                controller_summary: row.get(10)?,
                company_full_name: row.get(11)?,
                source: row.get(12)?,
                fetched_at: row.get(13)?,
                run_id: row.get(14)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_top_shareholders(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockTopShareholderRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, shareholder_name, rank, shares, holding_pct, \
             share_nature, shareholder_type, source, fetched_at, run_id \
             FROM stock_top_shareholders WHERE code = ?1 \
             ORDER BY report_date DESC, rank ASC, shareholder_name ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockTopShareholderRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                shareholder_name: row.get(2)?,
                rank: row.get(3)?,
                shares: row.get(4)?,
                holding_pct: row.get(5)?,
                share_nature: row.get(6)?,
                shareholder_type: row.get(7)?,
                source: row.get(8)?,
                fetched_at: row.get(9)?,
                run_id: row.get(10)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_shareholder_changes(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockShareholderChangeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, start_date, end_date, shareholder_name, avg_price, change_shares, \
             shares_after, change_method, identity, source, fetched_at, run_id \
             FROM stock_shareholder_changes WHERE code = ?1 \
             ORDER BY start_date DESC, end_date DESC, shareholder_name ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockShareholderChangeRow {
                code: row.get(0)?,
                start_date: row.get(1)?,
                end_date: row.get(2)?,
                shareholder_name: row.get(3)?,
                avg_price: row.get(4)?,
                change_shares: row.get(5)?,
                shares_after: row.get(6)?,
                change_method: row.get(7)?,
                identity: row.get(8)?,
                source: row.get(9)?,
                fetched_at: row.get(10)?,
                run_id: row.get(11)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_shareholder_change_plans(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockShareholderChangePlanRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, latest_announcement_date, shareholder_name, detail_record_id, \
             direction, shareholder_identity, planned_max_shares, planned_max_pct, \
             planned_max_amount, start_date, end_date, progress, source, fetched_at, run_id \
             FROM stock_shareholder_change_plans WHERE code = ?1 \
             ORDER BY latest_announcement_date DESC, shareholder_name ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockShareholderChangePlanRow {
                code: row.get(0)?,
                latest_announcement_date: row.get(1)?,
                shareholder_name: row.get(2)?,
                detail_record_id: row.get(3)?,
                direction: row.get(4)?,
                shareholder_identity: row.get(5)?,
                planned_max_shares: row.get(6)?,
                planned_max_pct: row.get(7)?,
                planned_max_amount: row.get(8)?,
                start_date: row.get(9)?,
                end_date: row.get(10)?,
                progress: row.get(11)?,
                source: row.get(12)?,
                fetched_at: row.get(13)?,
                run_id: row.get(14)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_institutions(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockInstitutionRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, institution_count, total_shares, change_shares, \
             market_value, holding_pct, market_value_pct, avg_shares, source, fetched_at, \
             run_id FROM stock_institutions WHERE code = ?1 \
             ORDER BY report_date DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockInstitutionRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                institution_count: row.get(2)?,
                total_shares: row.get(3)?,
                change_shares: row.get(4)?,
                market_value: row.get(5)?,
                holding_pct: row.get(6)?,
                market_value_pct: row.get(7)?,
                avg_shares: row.get(8)?,
                source: row.get(9)?,
                fetched_at: row.get(10)?,
                run_id: row.get(11)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_institution_types(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockInstitutionTypeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, institution_type, shares, holding_pct, change_value, \
             change_text, source, fetched_at, run_id FROM stock_institution_types \
             WHERE code = ?1 ORDER BY report_date DESC, institution_type ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockInstitutionTypeRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                institution_type: row.get(2)?,
                shares: row.get(3)?,
                holding_pct: row.get(4)?,
                change_value: row.get(5)?,
                change_text: row.get(6)?,
                source: row.get(7)?,
                fetched_at: row.get(8)?,
                run_id: row.get(9)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_profit_forecasts(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockProfitForecastRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, base_year, alignment_flag, eps_year1, eps_year2, eps_year3, \
             net_profit_year1, net_profit_year2, net_profit_year3, revenue_year1, revenue_year2, \
             revenue_year3, institution_count, source, fetched_at, run_id \
             FROM stock_profit_forecasts WHERE code = ?1 \
             ORDER BY base_year DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockProfitForecastRow {
                code: row.get(0)?,
                base_year: row.get(1)?,
                alignment_flag: row.get(2)?,
                eps_year1: row.get(3)?,
                eps_year2: row.get(4)?,
                eps_year3: row.get(5)?,
                net_profit_year1: row.get(6)?,
                net_profit_year2: row.get(7)?,
                net_profit_year3: row.get(8)?,
                revenue_year1: row.get(9)?,
                revenue_year2: row.get(10)?,
                revenue_year3: row.get(11)?,
                institution_count: row.get(12)?,
                source: row.get(13)?,
                fetched_at: row.get(14)?,
                run_id: row.get(15)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_profit_forecast_actuals(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockProfitForecastActualRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, year, eps_actual, net_profit_actual, source, fetched_at, run_id \
             FROM stock_profit_forecast_actuals WHERE code = ?1 \
             ORDER BY year DESC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockProfitForecastActualRow {
                code: row.get(0)?,
                year: row.get(1)?,
                eps_actual: row.get(2)?,
                net_profit_actual: row.get(3)?,
                source: row.get(4)?,
                fetched_at: row.get(5)?,
                run_id: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_finance_diagnoses(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockFinanceDiagnosisRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, section, report_date, stock_name, benchmark, rank, rank_change, \
             grade_code, score, percentile, z_value, source, fetched_at, run_id \
             FROM stock_finance_diagnoses WHERE code = ?1 \
             ORDER BY report_date DESC, section ASC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockFinanceDiagnosisRow {
                code: row.get(0)?,
                section: row.get(1)?,
                report_date: row.get(2)?,
                stock_name: row.get(3)?,
                benchmark: row.get(4)?,
                rank: row.get(5)?,
                rank_change: row.get(6)?,
                grade_code: row.get(7)?,
                score: row.get(8)?,
                percentile: row.get(9)?,
                z_value: row.get(10)?,
                source: row.get(11)?,
                fetched_at: row.get(12)?,
                run_id: row.get(13)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_violations(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockViolationRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, detail_id, filing_date, progress, penalty_decision, \
             penalty_published_date, case_type, extension, query_key, source, fetched_at, \
             run_id, raw_json FROM stock_violations WHERE code = ?1 \
             ORDER BY COALESCE(filing_date, '') DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockViolationRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                detail_id: row.get(2)?,
                filing_date: row.get(3)?,
                progress: row.get(4)?,
                penalty_decision: row.get(5)?,
                penalty_published_date: row.get(6)?,
                case_type: row.get(7)?,
                extension: row.get(8)?,
                query_key: row.get(9)?,
                source: row.get(10)?,
                fetched_at: row.get(11)?,
                run_id: row.get(12)?,
                raw_json: row.get(13)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_guarantees(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockGuaranteeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, report_date, guarantor, guaranteed_party, amount, currency, \
             guarantee_type, completed_text, related_party_text, actual_date, term, query_key, \
             source, fetched_at, run_id, raw_json FROM stock_guarantees WHERE code = ?1 \
             ORDER BY COALESCE(report_date, '') DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockGuaranteeRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                report_date: row.get(2)?,
                guarantor: row.get(3)?,
                guaranteed_party: row.get(4)?,
                amount: row.get(5)?,
                currency: row.get(6)?,
                guarantee_type: row.get(7)?,
                completed_text: row.get(8)?,
                related_party_text: row.get(9)?,
                actual_date: row.get(10)?,
                term: row.get(11)?,
                query_key: row.get(12)?,
                source: row.get(13)?,
                fetched_at: row.get(14)?,
                run_id: row.get(15)?,
                raw_json: row.get(16)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_northbound_holdings(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockNorthboundHoldingRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, metric_date, holding_pct, holding_shares, change_shares, change_pct, \
             close_price, query_key, source, fetched_at, run_id, raw_json \
             FROM stock_northbound_holdings WHERE code = ?1 \
             ORDER BY metric_date DESC, query_key ASC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockNorthboundHoldingRow {
                code: row.get(0)?,
                metric_date: row.get(1)?,
                holding_pct: row.get(2)?,
                holding_shares: row.get(3)?,
                change_shares: row.get(4)?,
                change_pct: row.get(5)?,
                close_price: row.get(6)?,
                query_key: row.get(7)?,
                source: row.get(8)?,
                fetched_at: row.get(9)?,
                run_id: row.get(10)?,
                raw_json: row.get(11)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_allotment_dates(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockAllotmentDateRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, allotment_date, query_key, source, fetched_at, run_id, raw_json \
             FROM stock_allotment_dates WHERE code = ?1 \
             ORDER BY allotment_date DESC, query_key ASC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockAllotmentDateRow {
                code: row.get(0)?,
                allotment_date: row.get(1)?,
                query_key: row.get(2)?,
                source: row.get(3)?,
                fetched_at: row.get(4)?,
                run_id: row.get(5)?,
                raw_json: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_allotment_details(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockAllotmentDetailRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, allotment_date, row_key, institution_name, shareholder_id, \
             detail_param, detail_flag, allotted_shares, subscribed_shares, allotted_amount, \
             lockup_months, institution_type, unlock_date, query_key, source, fetched_at, \
             run_id, raw_json FROM stock_allotment_details WHERE code = ?1 \
             ORDER BY allotment_date DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockAllotmentDetailRow {
                code: row.get(0)?,
                allotment_date: row.get(1)?,
                row_key: row.get(2)?,
                institution_name: row.get(3)?,
                shareholder_id: row.get(4)?,
                detail_param: row.get(5)?,
                detail_flag: row.get(6)?,
                allotted_shares: row.get(7)?,
                subscribed_shares: row.get(8)?,
                allotted_amount: row.get(9)?,
                lockup_months: row.get(10)?,
                institution_type: row.get(11)?,
                unlock_date: row.get(12)?,
                query_key: row.get(13)?,
                source: row.get(14)?,
                fetched_at: row.get(15)?,
                run_id: row.get(16)?,
                raw_json: row.get(17)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_index_changes(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockIndexChangeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, announce_date, direction, index_name, announce_day_pct, \
             adjust_date, adjust_day_pct, query_key, source, fetched_at, run_id, raw_json \
             FROM stock_index_changes WHERE code = ?1 \
             ORDER BY COALESCE(adjust_date, '') DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockIndexChangeRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                announce_date: row.get(2)?,
                direction: row.get(3)?,
                index_name: row.get(4)?,
                announce_day_pct: row.get(5)?,
                adjust_date: row.get(6)?,
                adjust_day_pct: row.get(7)?,
                query_key: row.get(8)?,
                source: row.get(9)?,
                fetched_at: row.get(10)?,
                run_id: row.get(11)?,
                raw_json: row.get(12)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_shareholder_rankings(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockShareholderRankingRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, peer_code, peer_name, market, shareholder_count, change_pct, \
             row_order, query_key, source, fetched_at, run_id, raw_json \
             FROM stock_shareholder_rankings WHERE code = ?1 \
             ORDER BY row_order ASC, peer_code ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockShareholderRankingRow {
                code: row.get(0)?,
                peer_code: row.get(1)?,
                peer_name: row.get(2)?,
                market: row.get(3)?,
                shareholder_count: row.get(4)?,
                change_pct: row.get(5)?,
                row_order: row.get(6)?,
                query_key: row.get(7)?,
                source: row.get(8)?,
                fetched_at: row.get(9)?,
                run_id: row.get(10)?,
                raw_json: row.get(11)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_top_circulating_snapshots(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockTopCirculatingSnapshotRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, report_date, total_shares, circulating_shares, query_key, source, \
             fetched_at, run_id, raw_json FROM stock_top_circulating_snapshots WHERE code = ?1 \
             ORDER BY report_date DESC, query_key ASC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockTopCirculatingSnapshotRow {
                code: row.get(0)?,
                report_date: row.get(1)?,
                total_shares: row.get(2)?,
                circulating_shares: row.get(3)?,
                query_key: row.get(4)?,
                source: row.get(5)?,
                fetched_at: row.get(6)?,
                run_id: row.get(7)?,
                raw_json: row.get(8)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_bond_holders(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockBondHolderRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, bond_code, bond_name, holding_count, holding_pct, query_key, \
             source, fetched_at, run_id, raw_json FROM stock_bond_holders WHERE code = ?1 \
             ORDER BY COALESCE(bond_code, '') ASC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockBondHolderRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                bond_code: row.get(2)?,
                bond_name: row.get(3)?,
                holding_count: row.get(4)?,
                holding_pct: row.get(5)?,
                query_key: row.get(6)?,
                source: row.get(7)?,
                fetched_at: row.get(8)?,
                run_id: row.get(9)?,
                raw_json: row.get(10)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_overall_ratings(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockOverallRatingRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, as_of_date, total_score, industry_rank, industry_total, market_rank, \
             market_total, beat_market_pct, capital_score, fundamental_score, news_score, \
             theme_score, industry_name, stock_name, query_key, source, fetched_at, run_id, \
             raw_json FROM stock_overall_ratings WHERE code = ?1 \
             ORDER BY as_of_date DESC, query_key ASC, source ASC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockOverallRatingRow {
                code: row.get(0)?,
                as_of_date: row.get(1)?,
                total_score: row.get(2)?,
                industry_rank: row.get(3)?,
                industry_total: row.get(4)?,
                market_rank: row.get(5)?,
                market_total: row.get(6)?,
                beat_market_pct: row.get(7)?,
                capital_score: row.get(8)?,
                fundamental_score: row.get(9)?,
                news_score: row.get(10)?,
                theme_score: row.get(11)?,
                industry_name: row.get(12)?,
                stock_name: row.get(13)?,
                query_key: row.get(14)?,
                source: row.get(15)?,
                fetched_at: row.get(16)?,
                run_id: row.get(17)?,
                raw_json: row.get(18)?,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_stock_f10_raw_rows(
        &self,
        code: &str,
        entry: Option<&str>,
        section: Option<&str>,
        query_key: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockF10RawRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, entry, section, query_key, result_set, row_ordinal, row_key, \
             columns_json, row_cells_json, row_json, source, fetched_at, run_id \
             FROM stock_f10_raw_rows WHERE code = ?1 AND (?2 IS NULL OR entry = ?2) \
             AND (?3 IS NULL OR section = ?3) AND (?4 IS NULL OR query_key = ?4) \
             ORDER BY entry ASC, section ASC, query_key ASC, result_set ASC, row_ordinal ASC \
             LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            entry,
            section,
            query_key,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockF10RawRow {
                code: row.get(0)?,
                entry: row.get(1)?,
                section: row.get(2)?,
                query_key: row.get(3)?,
                result_set: row.get(4)?,
                row_ordinal: row.get(5)?,
                row_key: row.get(6)?,
                columns_json: row.get(7)?,
                row_cells_json: row.get(8)?,
                row_json: row.get(9)?,
                source: row.get(10)?,
                fetched_at: row.get(11)?,
                run_id: row.get(12)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_research_reports(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockResearchReportRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, detail_id, title, rating, analyst, report_date, \
             server_flag, attachment, query_key, source, fetched_at, run_id, raw_json \
             FROM stock_research_reports WHERE code = ?1 \
             ORDER BY COALESCE(report_date, '') DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockResearchReportRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                detail_id: row.get(2)?,
                title: row.get(3)?,
                rating: row.get(4)?,
                analyst: row.get(5)?,
                report_date: row.get(6)?,
                server_flag: row.get(7)?,
                attachment: row.get(8)?,
                query_key: row.get(9)?,
                source: row.get(10)?,
                fetched_at: row.get(11)?,
                run_id: row.get(12)?,
                raw_json: row.get(13)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_supervision_measures(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockSupervisionMeasureRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, publish_date, target, measure, content, link, \
             query_key, source, fetched_at, run_id, raw_json \
             FROM stock_supervision_measures WHERE code = ?1 \
             ORDER BY COALESCE(publish_date, '') DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockSupervisionMeasureRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                publish_date: row.get(2)?,
                target: row.get(3)?,
                measure: row.get(4)?,
                content: row.get(5)?,
                link: row.get(6)?,
                query_key: row.get(7)?,
                source: row.get(8)?,
                fetched_at: row.get(9)?,
                run_id: row.get(10)?,
                raw_json: row.get(11)?,
            });
        }
        Ok(out)
    }

    pub fn list_stock_finance_reviews(
        &self,
        code: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockFinanceReviewRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, row_key, detail_id, title, institution, review_date, \
             query_key, source, fetched_at, run_id, raw_json \
             FROM stock_finance_reviews WHERE code = ?1 \
             ORDER BY COALESCE(review_date, '') DESC, row_key ASC, query_key ASC, source ASC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockFinanceReviewRow {
                code: row.get(0)?,
                row_key: row.get(1)?,
                detail_id: row.get(2)?,
                title: row.get(3)?,
                institution: row.get(4)?,
                review_date: row.get(5)?,
                query_key: row.get(6)?,
                source: row.get(7)?,
                fetched_at: row.get(8)?,
                run_id: row.get(9)?,
                raw_json: row.get(10)?,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_stock_news_cache(
        &self,
        code: &str,
        kind: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockNewsCacheRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, kind, row_key, rec_id, title, issue_date, redistime, tableid, \
             typecode, typename, url, source_name, relatecolumn, roadshow_type, start_date, \
             start_time, end_time, summary, query_key, source, fetched_at, run_id, raw_json \
             FROM stock_news_cache WHERE code = ?1 AND (?2 IS NULL OR kind = ?2) \
             AND (?3 IS NULL OR substr(COALESCE(issue_date, start_date, ''), 1, 10) >= ?3) \
             AND (?4 IS NULL OR substr(COALESCE(issue_date, start_date, ''), 1, 10) <= ?4) \
             ORDER BY COALESCE(issue_date, start_date, '') DESC, row_key ASC, query_key ASC, \
             source ASC LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            kind,
            from,
            to,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockNewsCacheRow {
                code: row.get(0)?,
                kind: row.get(1)?,
                row_key: row.get(2)?,
                rec_id: row.get(3)?,
                title: row.get(4)?,
                issue_date: row.get(5)?,
                redistime: row.get(6)?,
                tableid: row.get(7)?,
                typecode: row.get(8)?,
                typename: row.get(9)?,
                url: row.get(10)?,
                source_name: row.get(11)?,
                relatecolumn: row.get(12)?,
                roadshow_type: row.get(13)?,
                start_date: row.get(14)?,
                start_time: row.get(15)?,
                end_time: row.get(16)?,
                summary: row.get(17)?,
                query_key: row.get(18)?,
                source: row.get(19)?,
                fetched_at: row.get(20)?,
                run_id: row.get(21)?,
                raw_json: row.get(22)?,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_stock_detail_bodies(
        &self,
        detail_type: Option<&str>,
        record_id: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockDetailBodyRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT detail_type, record_id, title, content, content_hash, query_key, \
             source, fetched_at, run_id, raw_json FROM stock_detail_bodies \
             WHERE (?1 IS NULL OR detail_type = ?1) AND (?2 IS NULL OR record_id = ?2) \
             ORDER BY fetched_at DESC, detail_type ASC, record_id ASC, query_key ASC, source ASC \
             LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows = statement.query(params![
            detail_type,
            record_id,
            limit.clamp(1, 2000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockDetailBodyRow {
                detail_type: row.get(0)?,
                record_id: row.get(1)?,
                title: row.get(2)?,
                content: row.get(3)?,
                content_hash: row.get(4)?,
                query_key: row.get(5)?,
                source: row.get(6)?,
                fetched_at: row.get(7)?,
                run_id: row.get(8)?,
                raw_json: row.get(9)?,
            });
        }
        Ok(out)
    }

    /// Most recently fetched body for one detail type and record id.
    pub fn get_stock_detail_body(
        &self,
        detail_type: &str,
        record_id: &str,
    ) -> Result<Option<StockDetailBodyRow>> {
        use rusqlite::OptionalExtension;
        let conn = self.read()?;
        conn.query_row(
            "SELECT detail_type, record_id, title, content, content_hash, query_key, \
             source, fetched_at, run_id, raw_json FROM stock_detail_bodies \
             WHERE detail_type = ?1 AND record_id = ?2 \
             ORDER BY fetched_at DESC, query_key ASC, source ASC LIMIT 1",
            params![detail_type, record_id],
            |row| {
                Ok(StockDetailBodyRow {
                    detail_type: row.get(0)?,
                    record_id: row.get(1)?,
                    title: row.get(2)?,
                    content: row.get(3)?,
                    content_hash: row.get(4)?,
                    query_key: row.get(5)?,
                    source: row.get(6)?,
                    fetched_at: row.get(7)?,
                    run_id: row.get(8)?,
                    raw_json: row.get(9)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    /// Preserved raw rows for the digest entry (`zxts` / `zxtstzzhd`), served
    /// as the read-only digest view without guessing column meanings.
    pub fn list_stock_digest_rows(
        &self,
        code: &str,
        section: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<StockF10RawRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, entry, section, query_key, result_set, row_ordinal, row_key, \
             columns_json, row_cells_json, row_json, source, fetched_at, run_id \
             FROM stock_f10_raw_rows WHERE code = ?1 \
             AND entry IN ('CWServ.tdxf10_gg_zxts', 'CWServ.tdxf10_gg_zxtstzzhd') \
             AND (?2 IS NULL OR section = ?2) \
             ORDER BY section ASC, query_key ASC, result_set ASC, row_ordinal ASC \
             LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows =
            statement.query(params![code, section, limit.clamp(1, 2000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(StockF10RawRow {
                code: row.get(0)?,
                entry: row.get(1)?,
                section: row.get(2)?,
                query_key: row.get(3)?,
                result_set: row.get(4)?,
                row_ordinal: row.get(5)?,
                row_key: row.get(6)?,
                columns_json: row.get(7)?,
                row_cells_json: row.get(8)?,
                row_json: row.get(9)?,
                source: row.get(10)?,
                fetched_at: row.get(11)?,
                run_id: row.get(12)?,
            });
        }
        Ok(out)
    }

    pub fn count_stock_f10_raw_rows(&self, code: &str) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM stock_f10_raw_rows WHERE code = ?1",
            params![code],
            |row| row.get(0),
        )?)
    }

    /// Distinct raw-row scopes for one security, used by the data status
    /// endpoint to show which untyped sections still have preserved rows.
    pub fn list_stock_f10_raw_sections(&self, code: &str) -> Result<Vec<(String, String, i64)>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT entry, section, COUNT(*) FROM stock_f10_raw_rows WHERE code = ?1 \
             GROUP BY entry, section ORDER BY entry ASC, section ASC",
        )?;
        let mut rows = statement.query(params![code])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push((row.get(0)?, row.get(1)?, row.get(2)?));
        }
        Ok(out)
    }

    /// Per-dataset row count and date span for one security.
    ///
    /// Every table is keyed by `code` first, so each lookup is an index range
    /// scan. Datasets that have no rows for the code still appear, which is what
    /// lets the page say "未采集" instead of silently omitting a row.
    pub fn summarize_symbol(&self, code: &str) -> Result<Vec<SymbolDataset>> {
        const DATASETS: &[(&str, &str, &str, &str)] = &[
            ("klines", "日K线", "kline_bars", "trade_date"),
            ("quotes", "行情快照", "quote_snapshots", "ts"),
            ("minutes", "分时", "minute_bars", "trade_date"),
            ("ticks", "逐笔成交", "trade_ticks", "trade_date"),
            ("f10", "F10 资料", "f10_documents", "fetched_at"),
            (
                "financials",
                "财务快照",
                "financial_snapshots",
                "updated_date",
            ),
            ("reports", "财务报表", "financial_reports", "report_date"),
        ];
        let conn = self.read()?;
        let mut out = Vec::with_capacity(DATASETS.len());
        for (key, label, table, column) in DATASETS {
            let sql = format!(
                "SELECT COUNT(*), MIN({column}), MAX({column}) FROM {table} WHERE code = ?1"
            );
            let (rows, from, to): (i64, Option<String>, Option<String>) =
                conn.query_row(&sql, params![code], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
            out.push(SymbolDataset {
                key: (*key).to_owned(),
                label: (*label).to_owned(),
                rows,
                from,
                to,
            });
        }
        Ok(out)
    }

    /// How many symbols each main table covers, with the K-line universe as the
    /// denominator.
    pub fn market_coverage(&self) -> Result<Vec<CoverageBar>> {
        const TABLES: &[(&str, &str, &str)] = &[
            ("klines", "日K线", "kline_bars"),
            ("quotes", "行情快照", "quote_snapshots"),
            ("minutes", "分时", "minute_bars"),
            ("ticks", "逐笔成交", "trade_ticks"),
            ("financials", "财务快照", "financial_snapshots"),
        ];
        let conn = self.read()?;
        let total: i64 =
            conn.query_row("SELECT COUNT(DISTINCT code) FROM kline_bars", [], |row| {
                row.get(0)
            })?;
        let mut out = Vec::with_capacity(TABLES.len());
        for (key, label, table) in TABLES {
            let present: i64 = conn.query_row(
                &format!("SELECT COUNT(DISTINCT code) FROM {table}"),
                [],
                |row| row.get(0),
            )?;
            out.push(CoverageBar {
                key: (*key).to_owned(),
                label: (*label).to_owned(),
                present,
                total,
            });
        }
        Ok(out)
    }

    pub fn upsert_quote_snapshot(
        &self,
        row: &QuoteSnapshotRow,
        depth: Option<&Value>,
        run_id: Option<i64>,
    ) -> Result<()> {
        self.write_batch(|batch| batch.upsert_quote_snapshot(row, depth, run_id))
    }

    pub fn count_quote_snapshots(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM quote_snapshots", [], |row| row.get(0))?)
    }

    pub fn count_minutes(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM minute_bars", [], |row| row.get(0))?)
    }

    pub fn count_ticks(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM trade_ticks", [], |row| row.get(0))?)
    }

    pub fn count_f10_documents(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM f10_documents", [], |row| row.get(0))?)
    }

    pub fn append_change(
        &self,
        dataset: &str,
        scope_key: &str,
        op: &str,
        row_key: &str,
        payload: &Value,
    ) -> Result<i64> {
        let payload_json = serde_json::to_string(payload)?;
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO change_log(dataset, scope_key, op, row_key, payload_json, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW})"
            ),
            params![dataset, scope_key, op, row_key, payload_json],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn recent_changes(&self, after_seq: i64, limit: i64) -> Result<Vec<ChangeEntry>> {
        self.changes_since(after_seq, None, limit)
    }

    /// Change rows after `after_seq`, optionally narrowed to one dataset.
    pub fn changes_since(
        &self,
        after_seq: i64,
        dataset: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ChangeEntry>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT seq, dataset, scope_key, op, row_key, payload_json, created_at \
             FROM change_log WHERE seq > ?1 AND (?2 IS NULL OR dataset = ?2) \
             ORDER BY seq LIMIT ?3",
        )?;
        let mut rows = statement.query(params![after_seq, dataset, limit.clamp(1, 1000)])?;
        let mut changes = Vec::new();
        while let Some(row) = rows.next()? {
            let payload_json: String = row.get(5)?;
            changes.push(ChangeEntry {
                seq: row.get(0)?,
                dataset: row.get(1)?,
                scope_key: row.get(2)?,
                op: row.get(3)?,
                row_key: row.get(4)?,
                payload: serde_json::from_str(&payload_json)?,
                created_at: row.get(6)?,
            });
        }
        Ok(changes)
    }

    pub fn latest_change_seq(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM change_log", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn append_audit(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        detail: &Value,
        ip: Option<&str>,
    ) -> Result<i64> {
        let detail_json = serde_json::to_string(detail)?;
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO audit_log(ts, actor, action, target, detail_json, ip) \
                 VALUES ({NOW}, ?1, ?2, ?3, ?4, ?5)"
            ),
            params![actor, action, target, detail_json, ip],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn recent_audit(&self, limit: i64) -> Result<Vec<AuditEntry>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, ts, actor, action, target, detail_json, ip \
             FROM audit_log ORDER BY id DESC LIMIT ?1",
        )?;
        let mut rows = statement.query(params![limit])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let detail_json: String = row.get(5)?;
            entries.push(AuditEntry {
                id: row.get(0)?,
                ts: row.get(1)?,
                actor: row.get(2)?,
                action: row.get(3)?,
                target: row.get(4)?,
                detail: serde_json::from_str(&detail_json)?,
                ip: row.get(6)?,
            });
        }
        Ok(entries)
    }

    pub fn upsert_news_channel(
        &self,
        source: &str,
        channel_id: i64,
        name: &str,
        group_name: Option<&str>,
        enabled: bool,
    ) -> Result<()> {
        if source.trim().is_empty() || name.trim().is_empty() {
            return Err(StoreError::Invalid(
                "news channel source and name must not be empty".to_owned(),
            ));
        }
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO news_channels(source, channel_id, name, group_name, enabled, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW}) \
                 ON CONFLICT(source, channel_id) DO UPDATE SET name = excluded.name, \
                 group_name = excluded.group_name, enabled = excluded.enabled, \
                 updated_at = excluded.updated_at"
            ),
            params![source, channel_id, name, group_name, i64::from(enabled)],
        )?;
        Ok(())
    }

    /// Remove one channel. Returns `false` when it was already gone.
    pub fn delete_news_channel(&self, source: &str, channel_id: i64) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "DELETE FROM news_channels WHERE source = ?1 AND channel_id = ?2",
            params![source, channel_id],
        )?;
        Ok(changed > 0)
    }

    pub fn list_news_channels(&self, enabled_only: bool) -> Result<Vec<NewsChannel>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT source, channel_id, name, group_name, enabled, updated_at \
             FROM news_channels WHERE (?1 = 0 OR enabled = 1) \
             ORDER BY group_name, channel_id",
        )?;
        let mut rows = statement.query(params![i64::from(enabled_only)])?;
        let mut channels = Vec::new();
        while let Some(row) = rows.next()? {
            channels.push(NewsChannel {
                source: row.get(0)?,
                channel_id: row.get(1)?,
                name: row.get(2)?,
                group_name: row.get(3)?,
                enabled: row.get::<_, i64>(4)? != 0,
                updated_at: row.get(5)?,
            });
        }
        Ok(channels)
    }

    /// Insert or update a news item and append its change event atomically.
    pub fn upsert_news_article(&self, article: &NewsArticleInput) -> Result<i64> {
        validate_news_article(article)?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existing = tx
            .query_row(
                "SELECT title, published_at, summary, info_src, url, attach_file, \
                 is_research, content_hash, stocks_json FROM news_articles \
                 WHERE source = ?1 AND scope_key = ?2 AND article_key = ?3",
                params![article.source, article.scope_key, article.article_key],
                |row| {
                    Ok(NewsSnapshot {
                        title: row.get(0)?,
                        published_at: row.get(1)?,
                        summary: row.get(2)?,
                        info_src: row.get(3)?,
                        url: row.get(4)?,
                        attach_file: row.get(5)?,
                        is_research: row.get::<_, i64>(6)? != 0,
                        content_hash: row.get(7)?,
                        stocks_json: row.get(8)?,
                    })
                },
            )
            .optional()?;
        let stocks_json = if article.stocks.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&article.stocks)?)
        };
        let changed = existing
            .as_ref()
            .map(|snapshot| news_changed(snapshot, article, stocks_json.as_deref()))
            .unwrap_or(true);

        tx.execute(
            &format!(
                "INSERT INTO news_articles(dataset, source, scope_type, scope_key, code, \
                 channel_id, kind, rec_id, article_key, title, published_at, summary, info_src, \
                 url, attach_file, is_research, content_hash, stocks_json, first_seen_at, \
                 last_seen_at, run_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                 ?16, ?17, ?18, {NOW}, {NOW}, ?19) \
                 ON CONFLICT(source, scope_key, article_key) DO UPDATE SET \
                 dataset = excluded.dataset, scope_type = excluded.scope_type, \
                 code = excluded.code, channel_id = excluded.channel_id, kind = excluded.kind, \
                 rec_id = excluded.rec_id, title = excluded.title, \
                 published_at = excluded.published_at, summary = excluded.summary, \
                 info_src = excluded.info_src, url = excluded.url, \
                 attach_file = excluded.attach_file, is_research = excluded.is_research, \
                 content_hash = excluded.content_hash, stocks_json = excluded.stocks_json, \
                 last_seen_at = excluded.last_seen_at, run_id = excluded.run_id"
            ),
            params![
                article.dataset,
                article.source,
                article.scope_type,
                article.scope_key,
                article.code,
                article.channel_id,
                article.kind,
                article.rec_id,
                article.article_key,
                article.title,
                article.published_at,
                article.summary,
                article.info_src,
                article.url,
                article.attach_file,
                i64::from(article.is_research),
                article.content_hash,
                stocks_json,
                article.run_id,
            ],
        )?;

        let id: i64 = tx.query_row(
            "SELECT id FROM news_articles WHERE source = ?1 AND scope_key = ?2 AND article_key = ?3",
            params![article.source, article.scope_key, article.article_key],
            |row| row.get(0),
        )?;

        if changed {
            let payload = serde_json::json!({
                "id": id,
                "dataset": &article.dataset,
                "scope_key": &article.scope_key,
                "code": &article.code,
                "kind": &article.kind,
                "title": &article.title,
                "published_at": &article.published_at,
            });
            tx.execute(
                &format!(
                    "INSERT INTO change_log(dataset, scope_key, op, row_key, payload_json, created_at) \
                     VALUES (?1, ?2, 'upsert', ?3, ?4, {NOW})"
                ),
                params![
                    article.dataset,
                    article.scope_key,
                    id.to_string(),
                    serde_json::to_string(&payload)?
                ],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn get_news_article_by_key(
        &self,
        source: &str,
        scope_key: &str,
        article_key: &str,
    ) -> Result<Option<NewsArticle>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(&format!(
            "SELECT {NEWS_COLUMNS} FROM news_articles \
             WHERE source = ?1 AND scope_key = ?2 AND article_key = ?3"
        ))?;
        let mut rows = statement.query(params![source, scope_key, article_key])?;
        match rows.next()? {
            Some(row) => Ok(Some(news_article_from_row(row)?)),
            None => Ok(None),
        }
    }

    /// Existing dedupe keys for one scope, used to stop pagination on a fully
    /// seen page without loading article bodies.
    pub fn list_news_keys(&self, source: &str, scope_key: &str) -> Result<Vec<String>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT article_key FROM news_articles WHERE source = ?1 AND scope_key = ?2",
        )?;
        let mut rows = statement.query(params![source, scope_key])?;
        let mut keys = Vec::new();
        while let Some(row) = rows.next()? {
            keys.push(row.get(0)?);
        }
        Ok(keys)
    }

    pub fn list_news(
        &self,
        dataset: Option<&str>,
        scope_key: Option<&str>,
        limit: i64,
    ) -> Result<Vec<NewsArticle>> {
        self.list_news_page(dataset, scope_key, limit, 0)
    }

    pub fn list_news_page(
        &self,
        dataset: Option<&str>,
        scope_key: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<NewsArticle>> {
        self.list_news_page_range(dataset, scope_key, None, None, limit, offset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_news_page_range(
        &self,
        dataset: Option<&str>,
        scope_key: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<NewsArticle>> {
        let conn = self.read()?;
        // 没有发布时间、或只有 `MM-DD` 等不完整日期的文章，按首次发现日
        // 归档，避免年度区间导出静默丢新闻。只取日期前 10 位，不做 UTC
        // 时区换算；`date(...)` 在这里只负责识别可解析的完整日期。
        let day = "CASE WHEN date(substr(published_at, 1, 10)) IS NOT NULL \
                   THEN substr(published_at, 1, 10) ELSE substr(first_seen_at, 1, 10) END";
        let sql = format!(
            "SELECT {NEWS_COLUMNS} FROM news_articles \
             WHERE (?1 IS NULL OR dataset = ?1) AND (?2 IS NULL OR scope_key = ?2) \
             AND (?3 IS NULL OR {day} >= ?3) AND (?4 IS NULL OR {day} <= ?4) \
             ORDER BY COALESCE(published_at, first_seen_at) DESC, id DESC LIMIT ?5 OFFSET ?6"
        );
        let mut statement = conn.prepare(&sql)?;
        let mut rows = statement.query(params![
            dataset,
            scope_key,
            from,
            to,
            limit.clamp(1, 1_000),
            offset.max(0)
        ])?;
        let mut articles = Vec::new();
        while let Some(row) = rows.next()? {
            articles.push(news_article_from_row(row)?);
        }
        Ok(articles)
    }

    /// News articles explicitly linked to one security (either the primary
    /// `code` column or the `stocks_json` mentions). Read-only helper for the
    /// decision console's local stock context; it never fetches upstream.
    #[allow(clippy::too_many_arguments)]
    pub fn list_news_page_range_for_code(
        &self,
        code: &str,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<NewsArticle>> {
        let trimmed = code.trim().to_ascii_lowercase();
        let mut variants: Vec<String> = Vec::new();
        if !trimmed.is_empty() {
            variants.push(trimmed.clone());
            if trimmed.len() == 8
                && matches!(&trimmed[..2], "sh" | "sz" | "bj")
                && trimmed[2..].bytes().all(|byte| byte.is_ascii_digit())
            {
                variants.push(trimmed[2..].to_owned());
            }
            if trimmed.len() == 6 && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
                for prefix in ["sh", "sz", "bj"] {
                    variants.push(format!("{prefix}{trimmed}"));
                }
            }
        }
        variants.sort();
        variants.dedup();
        if variants.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.read()?;
        let mut clauses: Vec<String> = Vec::new();
        let mut params_vec: Vec<SqlValue> = Vec::new();
        for variant in &variants {
            params_vec.push(SqlValue::Text(variant.clone()));
            clauses.push(format!("code = ?{}", params_vec.len()));
        }
        for variant in &variants {
            params_vec.push(SqlValue::Text(format!("%\"code\":\"{variant}\"%")));
            clauses.push(format!("stocks_json LIKE ?{}", params_vec.len()));
        }
        let from_idx = params_vec.len() + 1;
        params_vec.push(match from {
            Some(value) => SqlValue::Text(value.to_owned()),
            None => SqlValue::Null,
        });
        let to_idx = params_vec.len() + 1;
        params_vec.push(match to {
            Some(value) => SqlValue::Text(value.to_owned()),
            None => SqlValue::Null,
        });
        let limit_idx = params_vec.len() + 1;
        params_vec.push(SqlValue::Integer(limit.clamp(1, 1_000)));
        let offset_idx = params_vec.len() + 1;
        params_vec.push(SqlValue::Integer(offset.max(0)));
        let day = "CASE WHEN date(substr(published_at, 1, 10)) IS NOT NULL \
                   THEN substr(published_at, 1, 10) ELSE substr(first_seen_at, 1, 10) END";
        let sql = format!(
            "SELECT {NEWS_COLUMNS} FROM news_articles WHERE ({}) \
             AND (?{from_idx} IS NULL OR {day} >= ?{from_idx}) \
             AND (?{to_idx} IS NULL OR {day} <= ?{to_idx}) \
             ORDER BY COALESCE(published_at, first_seen_at) DESC, id DESC \
             LIMIT ?{limit_idx} OFFSET ?{offset_idx}",
            clauses.join(" OR ")
        );
        let mut statement = conn.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(params_vec))?;
        let mut articles = Vec::new();
        while let Some(row) = rows.next()? {
            articles.push(news_article_from_row(row)?);
        }
        Ok(articles)
    }

    pub fn count_news_articles(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM news_articles", [], |row| row.get(0))?)
    }

    pub fn upsert_news_body(
        &self,
        article_id: i64,
        detail_type: &str,
        content: &str,
        content_hash: Option<&str>,
        run_id: Option<i64>,
    ) -> Result<()> {
        if detail_type.trim().is_empty() {
            return Err(StoreError::Invalid(
                "news body detail_type must not be empty".to_owned(),
            ));
        }
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO news_bodies(article_id, detail_type, content, content_hash, \
                 fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, {NOW}, ?5) \
                 ON CONFLICT(article_id, detail_type) DO UPDATE SET content = excluded.content, \
                 content_hash = excluded.content_hash, fetched_at = excluded.fetched_at, \
                 run_id = excluded.run_id"
            ),
            params![article_id, detail_type, content, content_hash, run_id],
        )?;
        Ok(())
    }

    pub fn get_news_body(&self, article_id: i64, detail_type: &str) -> Result<Option<NewsBody>> {
        let conn = self.read()?;
        let body = conn
            .query_row(
                "SELECT article_id, detail_type, content, content_hash, fetched_at, run_id \
                 FROM news_bodies WHERE article_id = ?1 AND detail_type = ?2",
                params![article_id, detail_type],
                |row| {
                    Ok(NewsBody {
                        article_id: row.get(0)?,
                        detail_type: row.get(1)?,
                        content: row.get(2)?,
                        content_hash: row.get(3)?,
                        fetched_at: row.get(4)?,
                        run_id: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(body)
    }

    pub fn count_news_bodies(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM news_bodies", [], |row| row.get(0))?)
    }

    pub fn get_news_media_cache(&self, url_hash: &str) -> Result<Option<NewsMediaCacheEntry>> {
        let conn = self.read()?;
        let entry = conn
            .query_row(
                "SELECT url_hash, url, content_type, byte_size, data, fetched_at \
                 FROM news_media_cache WHERE url_hash = ?1",
                params![url_hash],
                |row| {
                    Ok(NewsMediaCacheEntry {
                        url_hash: row.get(0)?,
                        url: row.get(1)?,
                        content_type: row.get(2)?,
                        byte_size: row.get(3)?,
                        data: row.get(4)?,
                        fetched_at: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(entry)
    }

    /// Store one fetched image unless it is empty or larger than the per-entry
    /// ceiling. Oldest entries are evicted to keep the cache bounded by both
    /// entry count and total bytes.
    pub fn put_news_media_cache(
        &self,
        url_hash: &str,
        url: &str,
        content_type: &str,
        data: &[u8],
    ) -> Result<()> {
        self.put_news_media_cache_with_limits(
            url_hash,
            url,
            content_type,
            data,
            NEWS_MEDIA_CACHE_MAX_ENTRIES,
            NEWS_MEDIA_CACHE_MAX_BYTES,
        )
    }

    pub(crate) fn put_news_media_cache_with_limits(
        &self,
        url_hash: &str,
        url: &str,
        content_type: &str,
        data: &[u8],
        max_entries: usize,
        max_bytes: usize,
    ) -> Result<()> {
        if url_hash.trim().is_empty()
            || url.trim().is_empty()
            || content_type.trim().is_empty()
            || data.is_empty()
        {
            return Err(StoreError::Invalid(
                "news media cache entry requires hash, url, content type and data".to_owned(),
            ));
        }
        let size = i64::try_from(data.len())
            .map_err(|_| StoreError::Invalid("news media size exceeds i64".to_owned()))?;
        let max_entries = i64::try_from(max_entries).unwrap_or(i64::MAX);
        let max_bytes = i64::try_from(max_bytes).unwrap_or(i64::MAX);
        if max_entries <= 0 || size > max_bytes {
            return Err(StoreError::Invalid(
                "news media cache entry exceeds capacity".to_owned(),
            ));
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            &format!(
                "INSERT INTO news_media_cache(url_hash, url, content_type, byte_size, data, fetched_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, {NOW}) \
                 ON CONFLICT(url_hash) DO UPDATE SET url = excluded.url, \
                 content_type = excluded.content_type, byte_size = excluded.byte_size, \
                 data = excluded.data, fetched_at = excluded.fetched_at"
            ),
            params![url_hash, url, content_type, size, data],
        )?;
        let existing: Vec<(String, i64)> = {
            let mut statement = tx.prepare(
                "SELECT url_hash, byte_size FROM news_media_cache \
                 WHERE url_hash <> ?1 ORDER BY fetched_at ASC, url_hash ASC",
            )?;
            let rows = statement.query_map(params![url_hash], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut count = i64::try_from(existing.len()).unwrap_or(i64::MAX);
        count = count.saturating_add(1);
        let mut total = existing
            .iter()
            .fold(size, |acc, (_, old_size)| acc.saturating_add(*old_size));
        for (old_hash, old_size) in existing {
            if count <= max_entries && total <= max_bytes {
                break;
            }
            tx.execute(
                "DELETE FROM news_media_cache WHERE url_hash = ?1",
                params![old_hash],
            )?;
            count = count.saturating_sub(1);
            total = total.saturating_sub(old_size);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn prune_news_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM news_articles WHERE rowid IN \
             (SELECT rowid FROM news_articles WHERE last_seen_at < ?1 LIMIT ?2)",
            before,
        )
    }

    pub fn prune_news_bodies_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM news_bodies WHERE rowid IN \
             (SELECT rowid FROM news_bodies WHERE fetched_at < ?1 LIMIT ?2)",
            before,
        )
    }

    pub fn prune_payloads_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM collected_payloads WHERE rowid IN \
             (SELECT rowid FROM collected_payloads WHERE fetched_at < ?1 LIMIT ?2)",
            before,
        )
    }

    pub fn prune_quote_snapshots_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM quote_snapshots WHERE rowid IN \
             (SELECT rowid FROM quote_snapshots WHERE ts < ?1 LIMIT ?2)",
            before,
        )
    }

    pub fn prune_change_log_keep(&self, keep: i64) -> Result<usize> {
        let keep = keep.max(0);
        let conn = self.conn()?;
        if keep == 0 {
            return Ok(conn.execute("DELETE FROM change_log", [])?);
        }
        // Everything below the keep-th newest seq is outside the window.
        // Ordering by the primary key keeps this a short index scan; the old
        // `NOT IN (SELECT ... ORDER BY seq DESC)` compared every row.
        Ok(conn.execute(
            "DELETE FROM change_log WHERE seq < \
             (SELECT seq FROM change_log ORDER BY seq DESC LIMIT 1 OFFSET ?1)",
            params![keep - 1],
        )?)
    }

    pub fn prune_audit_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM audit_log WHERE rowid IN \
             (SELECT rowid FROM audit_log WHERE ts < ?1 LIMIT ?2)",
            before,
        )
    }

    /// Prunes ticks outside the market window, while keeping watch-list codes
    /// for the longer window.
    ///
    /// Two passes, not one: a single `CASE` predicate cannot use the PK index
    /// for both halves. `trade_date` is `YYYY-MM-DD`, whose lexicographic order
    /// equals its chronological order, so a string compare is the correct and
    /// index-friendly form.
    ///
    /// `trade_ticks` is a rowid table today. If it is ever rebuilt
    /// `WITHOUT ROWID` (the storage plan's phase three), this must switch to a
    /// key-based delete.
    pub fn prune_ticks_before(&self, market_cutoff: &str, watch_cutoff: &str) -> Result<usize> {
        let market = self.delete_market_chunks(
            "DELETE FROM trade_ticks WHERE rowid IN \
             (SELECT rowid FROM trade_ticks WHERE trade_date < ?1 \
              AND code NOT IN (SELECT code FROM watch_codes) LIMIT ?2)",
            market_cutoff,
        )?;
        let watch = self.delete_market_chunks(
            "DELETE FROM trade_ticks WHERE rowid IN \
             (SELECT rowid FROM trade_ticks WHERE trade_date < ?1 \
              AND code IN (SELECT code FROM watch_codes) LIMIT ?2)",
            watch_cutoff,
        )?;
        Ok(market + watch)
    }

    pub fn prune_minutes_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM minute_bars WHERE rowid IN \
             (SELECT rowid FROM minute_bars WHERE trade_date < ?1 LIMIT ?2)",
            before,
        )
    }

    /// Prunes kline rows older than `before`.
    ///
    /// Deletes from `kline_bars_v2`, never from the `kline_bars` view. Two
    /// reasons, both fatal to the obvious form: SQLite refuses to delete
    /// through a view without an `INSTEAD OF` trigger, and the view only
    /// exposes rows with `known_to IS NULL` — so even a working delete would
    /// leave every superseded version behind forever.
    ///
    /// `v2` is `WITHOUT ROWID`, so the chunk has to be bounded by the primary
    /// key instead of `rowid`. The tuple matches the PK exactly, which is what
    /// lets the delete find its rows by index.
    pub fn prune_klines_before(&self, before: &str) -> Result<usize> {
        self.delete_expired(
            "DELETE FROM kline_bars_v2 \
             WHERE (code, source, period, adjust, trade_date, known_from) IN \
             (SELECT code, source, period, adjust, trade_date, known_from \
              FROM kline_bars_v2 WHERE trade_date < ?1 LIMIT ?2)",
            before,
        )
    }

    /// Prunes rows last written by any non-deleted run of `task_id`.
    ///
    /// Typed tables and payloads only carry `run_id`, not `task_id`. A row is
    /// therefore attributed to the task whose run last upserted it; rows
    /// written by another task, legacy rows with `run_id IS NULL`, and rows
    /// whose run was removed with the task are left for the global policy.
    /// `fetched_before` bounds UTC timestamp columns, `date_before` bounds
    /// trading-date columns, and `watch_before` is the longer cutoff keeping
    /// watch-list ticks alive.
    pub fn prune_task_data_before(
        &self,
        task_id: i64,
        fetched_before: &str,
        date_before: &str,
        watch_before: &str,
    ) -> Result<usize> {
        let mut removed = 0_usize;
        removed += self.delete_for_task(SQL_TASK_PAYLOADS, task_id, fetched_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_SNAPSHOTS, task_id, fetched_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_KLINES, task_id, date_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_MINUTES, task_id, date_before, 20_000)?;
        removed += self.delete_for_task(SQL_TASK_TICKS, task_id, date_before, 20_000)?;
        removed += self.delete_for_task(SQL_TASK_TICKS_WATCH, task_id, watch_before, 20_000)?;
        removed += self.delete_for_task(SQL_TASK_F10, task_id, fetched_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_COMPANY_INFO, task_id, fetched_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_BOND_METRICS, task_id, date_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_FUND_COMPONENTS, task_id, date_before, 2_000)?;
        removed +=
            self.delete_for_task(SQL_TASK_FINANCIAL_SNAPSHOTS, task_id, date_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_CAPITAL_CHANGES, task_id, date_before, 2_000)?;
        removed +=
            self.delete_for_task(SQL_TASK_FINANCIAL_REPORTS, task_id, fetched_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_NEWS_ARTICLES, task_id, fetched_before, 2_000)?;
        removed += self.delete_for_task(SQL_TASK_NEWS_BODIES, task_id, fetched_before, 2_000)?;
        Ok(removed)
    }

    /// Chunked delete for task-scoped pruning; SQL takes `?1 task_id`,
    /// `?2 cutoff`, `?3 chunk`.
    fn delete_for_task(
        &self,
        sql: &'static str,
        task_id: i64,
        boundary: &str,
        chunk: i64,
    ) -> Result<usize> {
        let mut total = 0_usize;
        loop {
            let removed = {
                let conn = self.conn()?;
                conn.execute(sql, params![task_id, boundary, chunk])?
            };
            total += removed;
            if removed < chunk as usize {
                return Ok(total);
            }
        }
    }

    /// Rows on the watch list, for the policy preview.
    pub fn list_watch_codes(&self) -> Result<Vec<String>> {
        let conn = self.read()?;
        let mut statement = conn.prepare("SELECT code FROM watch_codes ORDER BY code")?;
        let mut rows = statement.query([])?;
        let mut codes = Vec::new();
        while let Some(row) = rows.next()? {
            codes.push(row.get(0)?);
        }
        Ok(codes)
    }

    /// Watch-list rows with their note, for the console.
    ///
    /// Kept separate from [`Self::list_watch_codes`] rather than widening it:
    /// the retention pass only needs the codes, and returning a note there
    /// would make every prune pay for a column it never reads.
    pub fn watch_entries(&self) -> Result<Vec<(String, Option<String>)>> {
        let conn = self.read()?;
        let mut statement = conn.prepare("SELECT code, note FROM watch_codes ORDER BY code")?;
        let mut rows = statement.query([])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            entries.push((row.get(0)?, row.get(1)?));
        }
        Ok(entries)
    }

    pub fn add_watch_code(&self, code: &str, note: Option<&str>) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO watch_codes(code, note, created_at) VALUES (?1, ?2, {NOW}) \
                 ON CONFLICT(code) DO UPDATE SET note = excluded.note"
            ),
            params![code, note],
        )?;
        Ok(())
    }

    pub fn remove_watch_code(&self, code: &str) -> Result<bool> {
        let conn = self.conn()?;
        let removed = conn.execute("DELETE FROM watch_codes WHERE code = ?1", params![code])?;
        Ok(removed > 0)
    }

    /// The current `auto_vacuum` mode: 0 = none, 1 = full, 2 = incremental.
    ///
    /// Only 2 makes `incremental_vacuum` reclaim anything. A database created
    /// before this was set keeps returning 0 forever, because the PRAGMA is a
    /// no-op on an existing file — that is why pruning used to delete rows
    /// without shrinking the file.
    pub fn auto_vacuum_mode(&self) -> Result<i64> {
        let conn = self.read()?;
        let mode: i64 = conn.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
        Ok(mode)
    }

    /// Runs one chunked delete until no rows match, returning the total.
    ///
    /// Each chunk is its own transaction and re-acquires the writer lock, so a
    /// prune of millions of rows interleaves with collection instead of holding
    /// the lock for the whole sweep. The write lock itself is not chunked: the
    /// guard is dropped between chunks on purpose.
    fn delete_expired(&self, sql: &'static str, before: &str) -> Result<usize> {
        const CHUNK: i64 = 2_000;
        let mut total = 0_usize;
        loop {
            let removed = {
                let conn = self.conn()?;
                conn.execute(sql, params![before, CHUNK])?
            };
            total += removed;
            if removed < CHUNK as usize {
                return Ok(total);
            }
        }
    }

    /// Same chunked sweep for a date-range predicate with one bound.
    fn delete_market_chunks(&self, sql: &'static str, cutoff: &str) -> Result<usize> {
        const CHUNK: i64 = 20_000;
        let mut total = 0_usize;
        loop {
            let removed = {
                let conn = self.conn()?;
                conn.execute(sql, params![cutoff, CHUNK])?
            };
            total += removed;
            if removed < CHUNK as usize {
                return Ok(total);
            }
            // Tick tables are ~100x larger than the payload tables, so the
            // chunk is larger and the yield between chunks matters more; the
            // goal is to let a waiting collector commit.
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    // ---------------------------------------------------------- data browsing

    pub fn list_payloads(
        &self,
        dataset: Option<&str>,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<PayloadRow>> {
        self.list_payloads_range(dataset, code, None, None, limit, offset)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_payloads_range(
        &self,
        dataset: Option<&str>,
        code: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<PayloadRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            // `bytes` is the *logical* size. `length()` alone would report the
            // compressed size for rows written after v11, so a full-market run
            // would appear to have shrunk — true on disk, misleading in a table
            // where the operator is comparing against what was collected.
            "SELECT id, dataset, code, trade_date, fetched_at, \
             COALESCE(payload_raw_bytes, length(CAST(payload_json AS BLOB))), run_id \
             FROM collected_payloads \
             WHERE (?1 IS NULL OR dataset = ?1) AND (?2 IS NULL OR code = ?2) \
             AND (?3 IS NULL OR trade_date >= ?3) AND (?4 IS NULL OR trade_date <= ?4) \
             ORDER BY id DESC LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            dataset,
            code,
            from,
            to,
            limit.clamp(1, 1000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(PayloadRow {
                id: row.get(0)?,
                dataset: row.get(1)?,
                code: row.get(2)?,
                trade_date: row.get(3)?,
                fetched_at: row.get(4)?,
                bytes: row.get(5)?,
                run_id: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn get_payload(&self, id: i64) -> Result<Option<Value>> {
        let conn = self.read()?;
        // Read as a rusqlite `Value` rather than `String`: after v11 the column
        // holds a BLOB for compressed rows, and asking for a `String` turns a
        // perfectly good row into a type error that reads like corruption.
        let row: Option<(SqlValue, i64, Option<i64>)> = conn
            .query_row(
                "SELECT payload_json, payload_enc, payload_raw_bytes \
                 FROM collected_payloads WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((stored, enc, raw_bytes)) = row else {
            return Ok(None);
        };
        let text = match stored {
            SqlValue::Blob(bytes) if enc == crate::compress::ENC_ZLIB => {
                let raw = crate::compress::inflate_sized(&bytes, raw_bytes)?;
                String::from_utf8(raw).map_err(|error| {
                    StoreError::Invalid(format!("payload {id} is not valid UTF-8: {error}"))
                })?
            }
            SqlValue::Text(text) => text,
            other => {
                // Either a blob with no flag or a flag with no blob. Both mean
                // the row and its metadata disagree, which is worth surfacing
                // rather than guessing which side to trust.
                return Err(StoreError::Invalid(format!(
                    "payload {id} has an unexpected shape (enc={enc}, column={other:?})"
                )));
            }
        };
        Ok(Some(serde_json::from_str(&text)?))
    }

    /// The version of a bar that was current at `as_of`.
    ///
    /// This is the only correct read for a backtest: `list_klines` returns
    /// today's values for a date in the past, which silently rewrites history
    /// whenever a bar is revised.
    pub fn kline_as_of(
        &self,
        code: &str,
        period: &str,
        adjust: &str,
        trade_date: &str,
        as_of: &str,
    ) -> Result<Option<KlineRow>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT code, source, period, adjust, trade_date, open, high, low, close, \
                 volume, amount FROM kline_bars_v2 \
                 WHERE code = ?1 AND period = ?2 AND adjust = ?3 AND trade_date = ?4 \
                 AND known_from <= ?5 AND (known_to IS NULL OR known_to > ?5) \
                 ORDER BY known_from DESC LIMIT 1",
                params![code, period, adjust, trade_date, as_of],
                |row| {
                    Ok(KlineRow {
                        code: row.get(0)?,
                        source: row.get(1)?,
                        period: row.get(2)?,
                        adjust: row.get(3)?,
                        trade_date: row.get(4)?,
                        open: row.get(5)?,
                        high: row.get(6)?,
                        low: row.get(7)?,
                        close: row.get(8)?,
                        volume: row.get(9)?,
                        amount: row.get(10)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Every version of one bar, newest first.
    ///
    /// "This trade date was revised twice" is the answer to most reconciliation
    /// questions, and it costs one indexed lookup.
    pub fn kline_history(&self, code: &str, trade_date: &str) -> Result<Vec<KlineVersion>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, period, adjust, trade_date, known_from, known_to, \
             open, high, low, close, volume, amount, run_id \
             FROM kline_bars_v2 WHERE code = ?1 AND trade_date = ?2 \
             ORDER BY known_from DESC",
        )?;
        let mut rows = statement.query(params![code, trade_date])?;
        let mut versions = Vec::new();
        while let Some(row) = rows.next()? {
            versions.push(KlineVersion {
                code: row.get(0)?,
                period: row.get(1)?,
                adjust: row.get(2)?,
                trade_date: row.get(3)?,
                known_from: row.get(4)?,
                known_to: row.get(5)?,
                open: row.get(6)?,
                high: row.get(7)?,
                low: row.get(8)?,
                close: row.get(9)?,
                volume: row.get(10)?,
                amount: row.get(11)?,
                run_id: row.get(12)?,
            });
        }
        Ok(versions)
    }

    pub fn list_klines(
        &self,
        code: Option<&str>,
        period: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<KlineRow>> {
        self.list_klines_range(code, period, None, None, limit, offset)
    }

    /// 导出用的交易日区间，`from`/`to` 均含端点，在排序分页前过滤。
    #[allow(clippy::too_many_arguments)]
    pub fn list_klines_range(
        &self,
        code: Option<&str>,
        period: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<KlineRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, source, period, adjust, trade_date, open, high, low, close, volume, amount \
             FROM kline_bars \
             WHERE (?1 IS NULL OR code = ?1) AND (?2 IS NULL OR period = ?2) \
             AND (?3 IS NULL OR trade_date >= ?3) AND (?4 IS NULL OR trade_date <= ?4) \
             ORDER BY trade_date DESC, code LIMIT ?5 OFFSET ?6",
        )?;
        let mut rows = statement.query(params![
            code,
            period,
            from,
            to,
            limit.clamp(1, 5000),
            offset.max(0)
        ])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(KlineRow {
                code: row.get(0)?,
                source: row.get(1)?,
                period: row.get(2)?,
                adjust: row.get(3)?,
                trade_date: row.get(4)?,
                open: row.get(5)?,
                high: row.get(6)?,
                low: row.get(7)?,
                close: row.get(8)?,
                volume: row.get(9)?,
                amount: row.get(10)?,
            });
        }
        Ok(out)
    }

    /// Distinct stored trading dates for one code, for coverage reports.
    pub fn distinct_kline_dates(&self, code: &str, from: &str, to: &str) -> Result<Vec<String>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT DISTINCT trade_date FROM kline_bars \
             WHERE code = ?1 AND trade_date >= ?2 AND trade_date <= ?3 \
             ORDER BY trade_date",
        )?;
        let mut rows = statement.query(params![code, from, to])?;
        let mut dates = Vec::new();
        while let Some(row) = rows.next()? {
            dates.push(row.get(0)?);
        }
        Ok(dates)
    }

    /// Distinct publication dates present in the news tables.
    pub fn distinct_news_dates(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT DISTINCT substr(published_at, 1, 10) AS day FROM news_articles \
             WHERE substr(published_at, 1, 10) >= ?1 AND substr(published_at, 1, 10) <= ?2 \
             ORDER BY day",
        )?;
        let mut rows = statement.query(params![from, to])?;
        let mut dates = Vec::new();
        while let Some(row) = rows.next()? {
            dates.push(row.get(0)?);
        }
        Ok(dates)
    }

    pub fn list_quote_snapshots(
        &self,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<QuoteSnapshotRow>> {
        self.list_quote_snapshots_range(code, None, None, limit, offset)
    }

    pub fn list_quote_snapshots_range(
        &self,
        code: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<QuoteSnapshotRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, ts, price, pre_close, open, high, low, volume, amount \
             FROM quote_snapshots WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR substr(ts, 1, 10) >= ?2) \
             AND (?3 IS NULL OR substr(ts, 1, 10) <= ?3) \
             ORDER BY ts DESC, code LIMIT ?4 OFFSET ?5",
        )?;
        let mut rows =
            statement.query(params![code, from, to, limit.clamp(1, 5000), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(QuoteSnapshotRow {
                code: row.get(0)?,
                ts: row.get(1)?,
                price: row.get(2)?,
                pre_close: row.get(3)?,
                open: row.get(4)?,
                high: row.get(5)?,
                low: row.get(6)?,
                volume: row.get(7)?,
                amount: row.get(8)?,
            });
        }
        Ok(out)
    }

    // ------------------------------------------------------------- mcp catalog

    pub fn list_mcp_tool_states(&self) -> Result<Vec<McpToolState>> {
        let conn = self.read()?;
        let mut statement = conn
            .prepare("SELECT tool_name, enabled, updated_at FROM mcp_tools ORDER BY tool_name")?;
        let mut rows = statement.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(McpToolState {
                tool_name: row.get(0)?,
                enabled: row.get::<_, i64>(1)? == 1,
                updated_at: row.get(2)?,
            });
        }
        Ok(out)
    }

    /// Whether an MCP tool may run. Unknown tools default to enabled, which is
    /// what the console already shows before an operator changes anything.
    pub fn mcp_tool_enabled(&self, tool_name: &str) -> Result<bool> {
        let states = self.list_mcp_tool_states()?;
        Ok(states
            .iter()
            .find(|state| state.tool_name == tool_name)
            .is_none_or(|state| state.enabled))
    }

    pub fn set_mcp_tool_enabled(&self, tool_name: &str, enabled: bool) -> Result<()> {
        if tool_name.trim().is_empty() {
            return Err(StoreError::Invalid(
                "mcp tool name must not be empty".to_owned(),
            ));
        }
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO mcp_tools(tool_name, enabled, updated_at) VALUES (?1, ?2, {NOW}) \
                 ON CONFLICT(tool_name) DO UPDATE SET enabled = excluded.enabled, \
                 updated_at = excluded.updated_at"
            ),
            params![tool_name.trim(), i64::from(enabled)],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn log_mcp_call(
        &self,
        tool: &str,
        params_digest: &str,
        duration_ms: i64,
        ok: bool,
        error_code: Option<&str>,
    ) -> Result<i64> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO mcp_call_log(tool, params_digest, started_at, duration_ms, ok, error_code) \
                 VALUES (?1, ?2, {NOW}, ?3, ?4, ?5)"
            ),
            params![tool, params_digest, duration_ms.max(0), i64::from(ok), error_code],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn recent_mcp_calls(&self, limit: i64) -> Result<Vec<McpCallRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, tool, params_digest, started_at, duration_ms, ok, error_code \
             FROM mcp_call_log ORDER BY id DESC LIMIT ?1",
        )?;
        let mut rows = statement.query(params![limit.clamp(1, 1000)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(McpCallRow {
                id: row.get(0)?,
                tool: row.get(1)?,
                params_digest: row.get(2)?,
                started_at: row.get(3)?,
                duration_ms: row.get(4)?,
                ok: row.get::<_, i64>(5)? == 1,
                error_code: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn incremental_vacuum(&self) -> Result<()> {
        let conn = self.conn()?;
        conn.execute_batch("PRAGMA incremental_vacuum;")?;
        Ok(())
    }

    // -------------------------------------------------- offline maintenance

    /// Whole-file page accounting. Three PRAGMAs, no table scan.
    pub fn page_stats(&self) -> Result<PageStats> {
        let conn = self.read()?;
        let page_size: i64 = conn.query_row("PRAGMA page_size", [], |row| row.get(0))?;
        let page_count: i64 = conn.query_row("PRAGMA page_count", [], |row| row.get(0))?;
        let freelist_count: i64 = conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
        let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
        Ok(PageStats {
            page_size,
            page_count,
            freelist_count,
            auto_vacuum,
        })
    }

    /// Bytes per schema object, measured from `dbstat`.
    ///
    /// Returns an empty vector when the SQLite build has no `dbstat` vtab
    /// rather than failing the whole report: the other measurements are still
    /// valid, and the tool states which section is missing.
    pub fn table_footprints(&self) -> Result<Vec<TableFootprint>> {
        let conn = self.read()?;
        let mut statement = match conn.prepare(
            "SELECT d.name, COALESCE(m.type, 'table') AS kind, \
             COUNT(*) AS pages, SUM(d.pgsize) AS bytes \
             FROM dbstat d LEFT JOIN sqlite_master m ON m.name = d.name \
             GROUP BY d.name ORDER BY bytes DESC",
        ) {
            Ok(statement) => statement,
            Err(_) => return Ok(Vec::new()),
        };
        let mut rows = statement.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(TableFootprint {
                name: row.get(0)?,
                kind: row.get(1)?,
                pages: row.get(2)?,
                bytes: row.get(3)?,
            });
        }
        Ok(out)
    }

    /// Compression coverage over `collected_payloads`.
    ///
    /// Split into two statements on purpose: the first is a covering scan over
    /// the flag columns, the second touches `payload_json` only for rows already
    /// compressed. A single statement would read every blob to compute a number
    /// that does not need them.
    pub fn payload_stats(&self) -> Result<PayloadStats> {
        let conn = self.read()?;
        let (rows, compressed_rows, pending_rows): (i64, i64, i64) = conn.query_row(
            "SELECT count(*), \
             COALESCE(sum(payload_enc = 1), 0), \
             COALESCE(sum(payload_enc = 0 AND payload_raw_bytes IS NULL), 0) \
             FROM collected_payloads",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let (packed_bytes, logical_bytes): (i64, i64) = conn.query_row(
            "SELECT COALESCE(sum(length(CAST(payload_json AS BLOB))), 0), \
             COALESCE(sum(payload_raw_bytes), 0) \
             FROM collected_payloads WHERE payload_enc = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(PayloadStats {
            rows,
            compressed_rows,
            pending_rows,
            packed_bytes,
            logical_bytes,
        })
    }

    /// Compresses up to `limit` uncompressed payloads at or above `min_bytes`.
    ///
    /// Each batch is one transaction, so an interrupted run leaves every
    /// completed batch converted and no row half-written. Resumability comes
    /// from the `payload_raw_bytes IS NULL` predicate rather than from a
    /// checkpoint: re-running simply picks up whatever is still unevaluated.
    pub fn compress_payloads(&self, limit: i64, min_bytes: i64) -> Result<CompressProgress> {
        let mut progress = CompressProgress::default();
        let conn = self.conn()?;
        let batch: Vec<(i64, SqlValue)> = {
            let mut statement = conn.prepare(
                "SELECT id, payload_json FROM collected_payloads \
                 WHERE payload_enc = 0 AND payload_raw_bytes IS NULL \
                 AND length(CAST(payload_json AS BLOB)) >= ?1 \
                 ORDER BY id LIMIT ?2",
            )?;
            let mapped = statement.query_map(params![min_bytes, limit.max(1)], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if batch.is_empty() {
            return Ok(progress);
        }
        let tx = conn.unchecked_transaction()?;
        for (id, stored) in batch {
            progress.scanned += 1;
            // A blob under enc=0 should not exist; treating it as "cannot
            // improve" keeps the pass idempotent instead of erroring out on a
            // single odd row and abandoning the rest of the batch.
            let SqlValue::Text(text) = stored else {
                progress.skipped += 1;
                continue;
            };
            let before = i64::try_from(text.len()).unwrap_or(i64::MAX);
            progress.bytes_before += before;
            match crate::compress::deflate(text.as_bytes())? {
                Some(packed) => {
                    progress.bytes_after += i64::try_from(packed.len()).unwrap_or(i64::MAX);
                    tx.execute(
                        "UPDATE collected_payloads SET payload_json = ?1, payload_enc = 1, \
                         payload_raw_bytes = ?2 WHERE id = ?3",
                        params![packed, before, id],
                    )?;
                    progress.converted += 1;
                }
                None => {
                    // Stamp the size so this row is not rescanned forever, but
                    // leave it as text: re-encoding a payload that does not
                    // shrink makes every future read pay for nothing.
                    progress.bytes_after += before;
                    progress.skipped += 1;
                    tx.execute(
                        "UPDATE collected_payloads SET payload_raw_bytes = ?1 WHERE id = ?2",
                        params![before, id],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(progress)
    }

    /// Reverses [`Self::compress_payloads`] for up to `limit` rows.
    ///
    /// This exists because a compression bug would otherwise be unrecoverable
    /// without restoring a backup, and a restore throws away every collection
    /// run since it was taken.
    pub fn decompress_payloads(&self, limit: i64) -> Result<i64> {
        let conn = self.conn()?;
        let batch: Vec<(i64, Vec<u8>, Option<i64>)> = {
            let mut statement = conn.prepare(
                "SELECT id, payload_json, payload_raw_bytes FROM collected_payloads \
                 WHERE payload_enc = 1 ORDER BY id LIMIT ?1",
            )?;
            let mapped = statement.query_map(params![limit.max(1)], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if batch.is_empty() {
            return Ok(0);
        }
        let tx = conn.unchecked_transaction()?;
        let mut restored = 0_i64;
        for (id, blob, raw_bytes) in batch {
            let raw = crate::compress::inflate_sized(&blob, raw_bytes)?;
            let text = String::from_utf8(raw).map_err(|error| {
                StoreError::Invalid(format!("payload {id} is not valid UTF-8: {error}"))
            })?;
            tx.execute(
                "UPDATE collected_payloads SET payload_json = ?1, payload_enc = 0, \
                 payload_raw_bytes = NULL WHERE id = ?2",
                params![text, id],
            )?;
            restored += 1;
        }
        tx.commit()?;
        Ok(restored)
    }

    /// Rewrites the whole file. Needs free space roughly equal to the current
    /// size and cannot run inside a transaction, which is why it lives behind
    /// the offline tool rather than an HTTP endpoint.
    ///
    /// This is also the only way to change `auto_vacuum` on an existing file:
    /// the PRAGMA is read at open time and is a no-op afterwards.
    pub fn full_vacuum(&self) -> Result<()> {
        let conn = self.conn()?;
        conn.execute_batch("VACUUM;")?;
        Ok(())
    }

    /// Ids of compressed payloads, page-wise, for the verification sweep.
    ///
    /// Returns ids rather than values so the caller controls how much it holds
    /// in memory: a full-market run has millions of payloads, and inflating
    /// them all into one `Vec` would need the database size again in RAM.
    pub fn compressed_payload_ids(&self, limit: i64, offset: i64) -> Result<Vec<i64>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id FROM collected_payloads WHERE payload_enc = 1 \
             ORDER BY id LIMIT ?1 OFFSET ?2",
        )?;
        let mut rows = statement.query(params![limit.max(1), offset.max(0)])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(row.get(0)?);
        }
        Ok(out)
    }

    /// `PRAGMA integrity_check`, returning the joined lines.
    ///
    /// A healthy database answers with the single row `ok`; anything else is a
    /// list of what is wrong. Returned rather than asserted so the tool can
    /// print it and still exit non-zero.
    pub fn integrity_check(&self) -> Result<String> {
        let conn = self.read()?;
        let mut statement = conn.prepare("PRAGMA integrity_check")?;
        let mut rows = statement.query([])?;
        let mut lines = Vec::new();
        while let Some(row) = rows.next()? {
            lines.push(row.get::<_, String>(0)?);
        }
        Ok(lines.join("; "))
    }
}

fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON; \
         PRAGMA synchronous = NORMAL; \
         PRAGMA auto_vacuum = INCREMENTAL;",
    )?;
    let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    Ok(())
}

/// Whether `table` already has `column`, used to keep additive migrations
/// idempotent. Table and column names come from the migration constants, never
/// from user input, so the interpolation cannot be injected.
fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let count: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
        params![column],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// Whether `name` is a table (as opposed to a view or an index).
fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![name],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// Single reader for the `collection_runs` projection shared by the list and
/// the per-run endpoint.
fn read_run_summary(row: &Row<'_>) -> rusqlite::Result<RunSummary> {
    Ok(RunSummary {
        id: row.get(0)?,
        task_id: row.get(1)?,
        trigger: row.get(2)?,
        mode: row.get(3)?,
        status: row.get(4)?,
        rows: row.get(5)?,
        bytes: row.get(6)?,
        pages: row.get(7)?,
        total_shards: row.get(8)?,
        watermark_before: row.get(9)?,
        watermark_after: row.get(10)?,
        started_at: row.get(11)?,
        finished_at: row.get(12)?,
        duration_ms: row.get(13)?,
        error: row.get(14)?,
    })
}

/// Single reader for the `dataset_state` projection.
///
/// Both `get_dataset_state` and `list_dataset_states` select the same twelve
/// columns in the same order; keeping the mapping in one place is what stops the
/// two from drifting the way the status writers did.
fn read_dataset_state(row: &Row<'_>) -> rusqlite::Result<DatasetState> {
    Ok(DatasetState {
        dataset: row.get(0)?,
        scope_key: row.get(1)?,
        watermark: row.get(2)?,
        last_full_at: row.get(3)?,
        last_incremental_at: row.get(4)?,
        last_run_id: row.get(5)?,
        status: row.get(6)?,
        rows: row.get(7)?,
        last_attempt_at: row.get(8)?,
        last_error: row.get(9)?,
        consecutive_failures: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn validate_new_task(task: &NewTask) -> Result<()> {
    if task.name.trim().is_empty() {
        return Err(StoreError::Invalid(
            "task name must not be empty".to_owned(),
        ));
    }
    if task.dataset.trim().is_empty() {
        return Err(StoreError::Invalid(
            "task dataset must not be empty".to_owned(),
        ));
    }
    if task.method.trim().is_empty() {
        return Err(StoreError::Invalid(
            "task method must not be empty".to_owned(),
        ));
    }
    if task.port == 0 {
        return Err(StoreError::Invalid("task port must be non-zero".to_owned()));
    }
    if task.shard_size <= 0 {
        return Err(StoreError::Invalid(
            "task shard_size must be positive".to_owned(),
        ));
    }
    if task.concurrency <= 0 {
        return Err(StoreError::Invalid(
            "task concurrency must be positive".to_owned(),
        ));
    }
    Ok(())
}

fn task_from_row(row: &Row<'_>) -> Result<CollectionTask> {
    let params_json: String = row.get(5)?;
    let mode: String = row.get(6)?;
    Ok(CollectionTask {
        id: row.get(0)?,
        name: row.get(1)?,
        port: row.get::<_, i64>(2)? as u16,
        dataset: row.get(3)?,
        method: row.get(4)?,
        params: serde_json::from_str(&params_json)?,
        mode: CollectionMode::from_str(&mode)?,
        watermark_type: row.get(7)?,
        overlap_days: row.get(8)?,
        shard_size: row.get(9)?,
        max_pages: row.get(10)?,
        max_records: row.get(11)?,
        schedule_kind: row.get(12)?,
        schedule_expr: row.get(13)?,
        enabled: row.get::<_, i64>(14)? != 0,
        timeout_ms: row.get(15)?,
        retry: row.get(16)?,
        concurrency: row.get(17)?,
        retention_days: row.get(18)?,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
    })
}

fn news_article_from_row(row: &Row<'_>) -> Result<NewsArticle> {
    Ok(NewsArticle {
        id: row.get(0)?,
        dataset: row.get(1)?,
        source: row.get(2)?,
        scope_type: row.get(3)?,
        scope_key: row.get(4)?,
        code: row.get(5)?,
        channel_id: row.get(6)?,
        kind: row.get(7)?,
        rec_id: row.get(8)?,
        article_key: row.get(9)?,
        title: row.get(10)?,
        published_at: row.get(11)?,
        summary: row.get(12)?,
        info_src: row.get(13)?,
        url: row.get(14)?,
        attach_file: row.get(15)?,
        is_research: row.get::<_, i64>(16)? != 0,
        content_hash: row.get(17)?,
        first_seen_at: row.get(18)?,
        last_seen_at: row.get(19)?,
        run_id: row.get(20)?,
        stocks: news_stocks_from_column(row.get(21)?),
    })
}

fn news_stocks_from_column(raw: Option<String>) -> Vec<NewsStock> {
    raw.and_then(|text| serde_json::from_str::<Vec<NewsStock>>(&text).ok())
        .unwrap_or_default()
}

struct NewsSnapshot {
    title: String,
    published_at: Option<String>,
    summary: Option<String>,
    info_src: Option<String>,
    url: Option<String>,
    attach_file: Option<String>,
    is_research: bool,
    content_hash: Option<String>,
    stocks_json: Option<String>,
}

fn news_changed(
    snapshot: &NewsSnapshot,
    article: &NewsArticleInput,
    stocks_json: Option<&str>,
) -> bool {
    snapshot.title != article.title
        || snapshot.published_at != article.published_at
        || snapshot.summary != article.summary
        || snapshot.info_src != article.info_src
        || snapshot.url != article.url
        || snapshot.attach_file != article.attach_file
        || snapshot.is_research != article.is_research
        || snapshot.content_hash != article.content_hash
        || snapshot.stocks_json.as_deref() != stocks_json
}

const SQL_TASK_PAYLOADS: &str = "DELETE FROM collected_payloads WHERE rowid IN \
     (SELECT p.rowid FROM collected_payloads p WHERE p.fetched_at < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = p.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_SNAPSHOTS: &str = "DELETE FROM quote_snapshots WHERE rowid IN \
     (SELECT s.rowid FROM quote_snapshots s WHERE s.ts < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = s.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_KLINES: &str = "DELETE FROM kline_bars_v2 \
     WHERE (code, source, period, adjust, trade_date, known_from) IN \
     (SELECT k.code, k.source, k.period, k.adjust, k.trade_date, k.known_from \
      FROM kline_bars_v2 k WHERE k.trade_date < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = k.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_MINUTES: &str = "DELETE FROM minute_bars WHERE rowid IN \
     (SELECT m.rowid FROM minute_bars m WHERE m.trade_date < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = m.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_TICKS: &str = "DELETE FROM trade_ticks WHERE rowid IN \
     (SELECT t.rowid FROM trade_ticks t WHERE t.trade_date < ?2 \
      AND t.code NOT IN (SELECT code FROM watch_codes) \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = t.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_TICKS_WATCH: &str = "DELETE FROM trade_ticks WHERE rowid IN \
     (SELECT t.rowid FROM trade_ticks t WHERE t.trade_date < ?2 \
      AND t.code IN (SELECT code FROM watch_codes) \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = t.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_F10: &str = "DELETE FROM f10_documents WHERE rowid IN \
     (SELECT d.rowid FROM f10_documents d WHERE d.fetched_at < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = d.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_COMPANY_INFO: &str = "DELETE FROM company_info_sections WHERE rowid IN \
     (SELECT c.rowid FROM company_info_sections c WHERE c.fetched_at < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = c.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_BOND_METRICS: &str = "DELETE FROM bond_metrics WHERE rowid IN \
     (SELECT b.rowid FROM bond_metrics b WHERE b.trade_date < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = b.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_FUND_COMPONENTS: &str = "DELETE FROM fund_components WHERE rowid IN \
     (SELECT f.rowid FROM fund_components f WHERE f.report_date < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = f.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_FINANCIAL_SNAPSHOTS: &str = "DELETE FROM financial_snapshots WHERE rowid IN \
     (SELECT f.rowid FROM financial_snapshots f WHERE f.updated_date < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = f.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_CAPITAL_CHANGES: &str = "DELETE FROM capital_changes WHERE rowid IN \
     (SELECT c.rowid FROM capital_changes c WHERE c.change_date < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = c.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_FINANCIAL_REPORTS: &str = "DELETE FROM financial_reports WHERE rowid IN \
     (SELECT f.rowid FROM financial_reports f WHERE f.fetched_at < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = f.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_NEWS_ARTICLES: &str = "DELETE FROM news_articles WHERE rowid IN \
     (SELECT a.rowid FROM news_articles a WHERE a.last_seen_at < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = a.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

const SQL_TASK_NEWS_BODIES: &str = "DELETE FROM news_bodies WHERE rowid IN \
     (SELECT b.rowid FROM news_bodies b WHERE b.fetched_at < ?2 \
      AND EXISTS (SELECT 1 FROM collection_runs r WHERE r.id = b.run_id AND r.task_id = ?1) \
      LIMIT ?3)";

fn validate_news_article(article: &NewsArticleInput) -> Result<()> {
    if !article.dataset.starts_with("news.") {
        return Err(StoreError::Invalid(
            "news dataset must start with news.".to_owned(),
        ));
    }
    for (value, label) in [
        (&article.source, "source"),
        (&article.scope_type, "scope_type"),
        (&article.scope_key, "scope_key"),
        (&article.kind, "kind"),
        (&article.rec_id, "rec_id"),
        (&article.article_key, "article_key"),
        (&article.title, "title"),
    ] {
        if value.trim().is_empty() {
            return Err(StoreError::Invalid(format!(
                "news {label} must not be empty"
            )));
        }
    }
    if article.channel_id.is_some_and(|id| id <= 0) {
        return Err(StoreError::Invalid(
            "news channel_id must be positive".to_owned(),
        ));
    }
    if article.stocks.len() > 32 {
        return Err(StoreError::Invalid(
            "news article stocks must not exceed 32 entries".to_owned(),
        ));
    }
    for stock in &article.stocks {
        if stock.code.trim().is_empty() || stock.code.chars().count() > 32 {
            return Err(StoreError::Invalid(
                "news stock code must be 1..=32 characters".to_owned(),
            ));
        }
        if stock.name.chars().count() > 80 {
            return Err(StoreError::Invalid(
                "news stock name must not exceed 80 characters".to_owned(),
            ));
        }
        if stock.change_percent.is_some_and(|value| !value.is_finite()) {
            return Err(StoreError::Invalid(
                "news stock change_percent must be finite".to_owned(),
            ));
        }
    }
    Ok(())
}

const CNINFO_DOCUMENT_CACHE_MAX_ENTRIES: usize = 200;
const CNINFO_DOCUMENT_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;
const CNINFO_DOCUMENT_MAX_BYTES: usize = 10 * 1024 * 1024;

impl Store {
    pub fn upsert_cninfo_company(&self, row: &CninfoCompanyRow) -> Result<()> {
        validate_cninfo_company(row)?;
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO cninfo_companies(code, name, pinyin, category, org_id, exchange, \
                 delisted, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, {NOW}) \
                 ON CONFLICT(code) DO UPDATE SET name = excluded.name, \
                 pinyin = excluded.pinyin, category = excluded.category, \
                 org_id = excluded.org_id, exchange = excluded.exchange, \
                 delisted = excluded.delisted, updated_at = excluded.updated_at"
            ),
            params![
                row.code.trim(),
                row.name.trim(),
                row.pinyin.trim(),
                row.category.trim(),
                row.org_id.trim(),
                row.exchange.trim(),
                i64::from(row.delisted),
            ],
        )?;
        Ok(())
    }

    pub fn upsert_cninfo_companies(&self, rows: &[CninfoCompanyRow]) -> Result<usize> {
        for row in rows {
            validate_cninfo_company(row)?;
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        {
            let mut statement = tx.prepare(&format!(
                "INSERT INTO cninfo_companies(code, name, pinyin, category, org_id, exchange, \
                 delisted, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, {NOW}) \
                 ON CONFLICT(code) DO UPDATE SET name = excluded.name, \
                 pinyin = excluded.pinyin, category = excluded.category, \
                 org_id = excluded.org_id, exchange = excluded.exchange, \
                 delisted = excluded.delisted, updated_at = excluded.updated_at"
            ))?;
            for row in rows {
                statement.execute(params![
                    row.code.trim(),
                    row.name.trim(),
                    row.pinyin.trim(),
                    row.category.trim(),
                    row.org_id.trim(),
                    row.exchange.trim(),
                    i64::from(row.delisted),
                ])?;
            }
        }
        tx.commit()?;
        Ok(rows.len())
    }

    pub fn get_cninfo_company(&self, code: &str) -> Result<Option<CninfoCompanyRow>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT code, name, pinyin, category, org_id, exchange, delisted, updated_at \
                 FROM cninfo_companies WHERE code = ?1",
                params![code.trim()],
                cninfo_company_from_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_cninfo_companies(
        &self,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CninfoCompanyRow>> {
        let limit = i64::try_from(limit.clamp(1, 200))
            .map_err(|_| StoreError::Invalid("CNINFO company limit is invalid".to_owned()))?;
        let needle = query.map(str::trim).unwrap_or_default();
        let pattern = format!("%{}%", escape_like(needle));
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, name, pinyin, category, org_id, exchange, delisted, updated_at \
             FROM cninfo_companies \
             WHERE ?1 = '' OR code LIKE ?2 ESCAPE '\\' OR name LIKE ?2 ESCAPE '\\' \
                OR pinyin LIKE ?2 ESCAPE '\\' \
             ORDER BY code ASC LIMIT ?3",
        )?;
        let rows = statement.query_map(params![needle, pattern, limit], cninfo_company_from_row)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    /// Upsert one CNINFO announcement and report whether its content changed.
    /// Repeated observations update `last_seen_at`/`run_id` without counting as
    /// an update.
    pub fn upsert_cninfo_announcement(&self, row: &CninfoAnnouncementRow) -> Result<bool> {
        validate_cninfo_announcement(row)?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existing = tx
            .query_row(
                "SELECT code, sec_name, title, published_at, announcement_type, pdf_url \
                 FROM cninfo_announcements WHERE announcement_id = ?1",
                params![row.announcement_id.trim()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let changed = match existing.as_ref() {
            Some((code, sec_name, title, published_at, announcement_type, pdf_url)) => {
                !(code == row.code.trim()
                    && sec_name == row.sec_name.trim()
                    && title == row.title.trim()
                    && published_at == row.published_at.trim()
                    && announcement_type.as_deref() == row.announcement_type.as_deref()
                    && pdf_url.as_deref() == row.pdf_url.as_deref())
            }
            None => true,
        };
        if !changed {
            tx.execute(
                &format!(
                    "UPDATE cninfo_announcements SET last_seen_at = {NOW}, run_id = ?2 \
                     WHERE announcement_id = ?1"
                ),
                params![row.announcement_id.trim(), row.run_id],
            )?;
            tx.commit()?;
            return Ok(false);
        }
        tx.execute(
            &format!(
                "INSERT INTO cninfo_announcements(announcement_id, code, sec_name, org_id, \
                 title, published_at, timestamp_ms, category, column_id, page_column, \
                 announcement_type, pdf_url, detail_url, adjunct_size, adjunct_type, \
                 content_hash, first_seen_at, last_seen_at, run_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                 ?16, {NOW}, {NOW}, ?17) \
                 ON CONFLICT(announcement_id) DO UPDATE SET code = excluded.code, \
                 sec_name = excluded.sec_name, org_id = excluded.org_id, title = excluded.title, \
                 published_at = excluded.published_at, timestamp_ms = excluded.timestamp_ms, \
                 category = excluded.category, column_id = excluded.column_id, \
                 page_column = excluded.page_column, announcement_type = excluded.announcement_type, \
                 pdf_url = excluded.pdf_url, detail_url = excluded.detail_url, \
                 adjunct_size = excluded.adjunct_size, adjunct_type = excluded.adjunct_type, \
                 content_hash = excluded.content_hash, last_seen_at = excluded.last_seen_at, \
                 run_id = excluded.run_id"
            ),
            params![
                row.announcement_id.trim(),
                row.code.trim(),
                row.sec_name.trim(),
                row.org_id.trim(),
                row.title.trim(),
                row.published_at.trim(),
                row.timestamp_ms,
                row.category.as_deref().map(str::trim).filter(|value| !value.is_empty()),
                row.column_id.as_deref().map(str::trim).filter(|value| !value.is_empty()),
                row.page_column.as_deref().map(str::trim).filter(|value| !value.is_empty()),
                row.announcement_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty()),
                row.pdf_url.as_deref().map(str::trim).filter(|value| !value.is_empty()),
                row.detail_url.trim(),
                row.adjunct_size,
                row.adjunct_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty()),
                row.content_hash
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty()),
                row.run_id,
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn upsert_cninfo_announcements(
        &self,
        rows: &[CninfoAnnouncementRow],
    ) -> Result<CninfoUpsertStats> {
        for row in rows {
            validate_cninfo_announcement(row)?;
        }
        let mut stats = CninfoUpsertStats::default();
        for row in rows {
            let existed = self
                .get_cninfo_announcement(&row.announcement_id)?
                .is_some();
            let changed = self.upsert_cninfo_announcement(row)?;
            match (existed, changed) {
                (false, _) => stats.inserted += 1,
                (true, true) => stats.updated += 1,
                (true, false) => stats.unchanged += 1,
            }
        }
        Ok(stats)
    }

    pub fn get_cninfo_announcement(
        &self,
        announcement_id: &str,
    ) -> Result<Option<CninfoAnnouncementRow>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT announcement_id, code, sec_name, org_id, title, published_at, \
                 timestamp_ms, category, column_id, page_column, announcement_type, pdf_url, \
                 detail_url, adjunct_size, adjunct_type, content_hash, first_seen_at, \
                 last_seen_at, run_id FROM cninfo_announcements WHERE announcement_id = ?1",
                params![announcement_id.trim()],
                cninfo_announcement_from_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_cninfo_announcements(
        &self,
        filter: &CninfoAnnouncementFilter,
    ) -> Result<Vec<CninfoAnnouncementRow>> {
        let limit = i64::try_from(filter.limit.clamp(1, 10_000))
            .map_err(|_| StoreError::Invalid("CNINFO announcement limit is invalid".to_owned()))?;
        let offset = i64::try_from(filter.offset).unwrap_or(i64::MAX);
        let code = filter.code.as_deref().map(str::trim).unwrap_or_default();
        let keyword = filter.keyword.as_deref().map(str::trim).unwrap_or_default();
        let pattern = format!("%{}%", escape_like(keyword));
        let category = filter
            .category
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        let announcement_type = filter
            .announcement_type
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        let from = filter.from.as_deref().map(str::trim).unwrap_or_default();
        let to = filter.to.as_deref().map(str::trim).unwrap_or_default();
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT announcement_id, code, sec_name, org_id, title, published_at, \
             timestamp_ms, category, column_id, page_column, announcement_type, pdf_url, \
             detail_url, adjunct_size, adjunct_type, content_hash, first_seen_at, \
             last_seen_at, run_id FROM cninfo_announcements \
             WHERE (?1 = '' OR code = ?1) \
               AND (?2 = '' OR title LIKE ?3 ESCAPE '\\' OR sec_name LIKE ?3 ESCAPE '\\') \
               AND (?4 = '' OR category = ?4 OR announcement_type LIKE ?5 ESCAPE '\\') \
               AND (?6 = '' OR announcement_type LIKE ?7 ESCAPE '\\') \
               AND (?8 = '' OR substr(published_at, 1, 10) >= ?8) \
               AND (?9 = '' OR substr(published_at, 1, 10) <= ?9) \
             ORDER BY published_at DESC, announcement_id DESC LIMIT ?10 OFFSET ?11",
        )?;
        let category_pattern = format!("%{}%", escape_like(category));
        let type_pattern = format!("%{}%", escape_like(announcement_type));
        let rows = statement.query_map(
            params![
                code,
                keyword,
                pattern,
                category,
                category_pattern,
                announcement_type,
                type_pattern,
                from,
                to,
                limit,
                offset,
            ],
            cninfo_announcement_from_row,
        )?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn count_cninfo_announcements(&self, filter: &CninfoAnnouncementFilter) -> Result<i64> {
        let code = filter.code.as_deref().map(str::trim).unwrap_or_default();
        let keyword = filter.keyword.as_deref().map(str::trim).unwrap_or_default();
        let pattern = format!("%{}%", escape_like(keyword));
        let category = filter
            .category
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        let category_pattern = format!("%{}%", escape_like(category));
        let announcement_type = filter
            .announcement_type
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        let type_pattern = format!("%{}%", escape_like(announcement_type));
        let from = filter.from.as_deref().map(str::trim).unwrap_or_default();
        let to = filter.to.as_deref().map(str::trim).unwrap_or_default();
        let conn = self.read()?;
        let count = conn.query_row(
            "SELECT COUNT(*) FROM cninfo_announcements \
             WHERE (?1 = '' OR code = ?1) \
               AND (?2 = '' OR title LIKE ?3 ESCAPE '\\' OR sec_name LIKE ?3 ESCAPE '\\') \
               AND (?4 = '' OR category = ?4 OR announcement_type LIKE ?5 ESCAPE '\\') \
               AND (?6 = '' OR announcement_type LIKE ?7 ESCAPE '\\') \
               AND (?8 = '' OR substr(published_at, 1, 10) >= ?8) \
               AND (?9 = '' OR substr(published_at, 1, 10) <= ?9)",
            params![
                code,
                keyword,
                pattern,
                category,
                category_pattern,
                announcement_type,
                type_pattern,
                from,
                to,
            ],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub fn get_cninfo_document_cache(
        &self,
        announcement_id: &str,
    ) -> Result<Option<CninfoDocumentCacheEntry>> {
        let conn = self.read()?;
        let entry = conn
            .query_row(
                "SELECT announcement_id, url, content_type, byte_size, data, fetched_at \
                 FROM cninfo_document_cache WHERE announcement_id = ?1",
                params![announcement_id.trim()],
                |row| {
                    Ok(CninfoDocumentCacheEntry {
                        announcement_id: row.get(0)?,
                        url: row.get(1)?,
                        content_type: row.get(2)?,
                        byte_size: row.get(3)?,
                        data: row.get(4)?,
                        fetched_at: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(entry)
    }

    pub fn put_cninfo_document_cache(&self, entry: &CninfoDocumentCacheEntry) -> Result<()> {
        if entry.announcement_id.trim().is_empty()
            || entry.url.trim().is_empty()
            || entry.content_type.trim().is_empty()
            || entry.data.is_empty()
        {
            return Err(StoreError::Invalid(
                "CNINFO document cache entry requires id, url, content type and data".to_owned(),
            ));
        }
        let size = i64::try_from(entry.data.len())
            .map_err(|_| StoreError::Invalid("CNINFO document size exceeds i64".to_owned()))?;
        if entry.data.len() > CNINFO_DOCUMENT_MAX_BYTES {
            return Err(StoreError::Invalid(
                "CNINFO document exceeds 10 MiB cache limit".to_owned(),
            ));
        }
        let max_entries = CNINFO_DOCUMENT_CACHE_MAX_ENTRIES as i64;
        let max_bytes = CNINFO_DOCUMENT_CACHE_MAX_BYTES as i64;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            &format!(
                "INSERT INTO cninfo_document_cache(announcement_id, url, content_type, \
                 byte_size, data, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, {NOW}) \
                 ON CONFLICT(announcement_id) DO UPDATE SET url = excluded.url, \
                 content_type = excluded.content_type, byte_size = excluded.byte_size, \
                 data = excluded.data, fetched_at = excluded.fetched_at"
            ),
            params![
                entry.announcement_id.trim(),
                entry.url.trim(),
                entry.content_type.trim(),
                size,
                entry.data,
            ],
        )?;
        let existing: Vec<(String, i64)> = {
            let mut statement = tx.prepare(
                "SELECT announcement_id, byte_size FROM cninfo_document_cache \
                 WHERE announcement_id <> ?1 ORDER BY fetched_at ASC, announcement_id ASC",
            )?;
            let rows = statement.query_map(params![entry.announcement_id.trim()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut count = i64::try_from(existing.len())
            .unwrap_or(i64::MAX)
            .saturating_add(1);
        let mut total = existing
            .iter()
            .fold(size, |acc, (_, old_size)| acc.saturating_add(*old_size));
        for (old_id, old_size) in existing {
            if count <= max_entries && total <= max_bytes {
                break;
            }
            tx.execute(
                "DELETE FROM cninfo_document_cache WHERE announcement_id = ?1",
                params![old_id],
            )?;
            count = count.saturating_sub(1);
            total = total.saturating_sub(old_size);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn cninfo_company_count(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM cninfo_companies", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn cninfo_cache_stats(&self) -> Result<(i64, i64)> {
        let conn = self.read()?;
        let (entries, bytes) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(byte_size), 0) FROM cninfo_document_cache",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((entries, bytes))
    }

    pub fn upsert_cninfo_irm_question(&self, row: &CninfoIrmQuestionRow) -> Result<bool> {
        validate_cninfo_irm_question(row)?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existing = tx
            .query_row(
                "SELECT sec_name, question, answer, asked_at, answered_at, asked_ms, \
                 answered_ms, source_url FROM cninfo_irm_questions WHERE question_id = ?1",
                params![row.question_id.trim()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()?;
        let changed = match existing.as_ref() {
            Some((
                sec_name,
                question,
                answer,
                asked_at,
                answered_at,
                asked_ms,
                answered_ms,
                source_url,
            )) => {
                !(sec_name == row.sec_name.trim()
                    && question == row.question.trim()
                    && answer == row.answer.trim()
                    && asked_at == row.asked_at.trim()
                    && answered_at == row.answered_at.trim()
                    && *asked_ms == row.asked_ms
                    && *answered_ms == row.answered_ms
                    && source_url == row.source_url.trim())
            }
            None => true,
        };
        if !changed {
            tx.execute(
                &format!(
                    "UPDATE cninfo_irm_questions SET last_seen_at = {NOW}, run_id = ?2 \
                     WHERE question_id = ?1"
                ),
                params![row.question_id.trim(), row.run_id],
            )?;
            tx.commit()?;
            return Ok(false);
        }
        tx.execute(
            &format!(
                "INSERT INTO cninfo_irm_questions(question_id, code, sec_name, question, \
                 answer, answered, asked_at, answered_at, asked_ms, answered_ms, source_url, \
                 first_seen_at, last_seen_at, run_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, {NOW}, {NOW}, ?12) \
                 ON CONFLICT(question_id) DO UPDATE SET code = excluded.code, \
                 sec_name = excluded.sec_name, question = excluded.question, \
                 answer = excluded.answer, answered = excluded.answered, \
                 asked_at = excluded.asked_at, answered_at = excluded.answered_at, \
                 asked_ms = excluded.asked_ms, answered_ms = excluded.answered_ms, \
                 source_url = excluded.source_url, last_seen_at = excluded.last_seen_at, \
                 run_id = excluded.run_id"
            ),
            params![
                row.question_id.trim(),
                row.code.trim(),
                row.sec_name.trim(),
                row.question.trim(),
                row.answer.trim(),
                i64::from(row.answered),
                row.asked_at.trim(),
                row.answered_at.trim(),
                row.asked_ms,
                row.answered_ms,
                row.source_url.trim(),
                row.run_id,
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn upsert_cninfo_irm_questions(
        &self,
        rows: &[CninfoIrmQuestionRow],
    ) -> Result<CninfoUpsertStats> {
        for row in rows {
            validate_cninfo_irm_question(row)?;
        }
        let mut stats = CninfoUpsertStats::default();
        for row in rows {
            let existed = self.get_cninfo_irm_question(&row.question_id)?.is_some();
            let changed = self.upsert_cninfo_irm_question(row)?;
            match (existed, changed) {
                (false, _) => stats.inserted += 1,
                (true, true) => stats.updated += 1,
                (true, false) => stats.unchanged += 1,
            }
        }
        Ok(stats)
    }

    pub fn get_cninfo_irm_question(
        &self,
        question_id: &str,
    ) -> Result<Option<CninfoIrmQuestionRow>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT question_id, code, sec_name, question, answer, answered, asked_at, \
                 answered_at, asked_ms, answered_ms, source_url, first_seen_at, last_seen_at, \
                 run_id FROM cninfo_irm_questions WHERE question_id = ?1",
                params![question_id.trim()],
                cninfo_irm_question_from_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_cninfo_irm_questions(
        &self,
        filter: &CninfoIrmQuestionFilter,
    ) -> Result<Vec<CninfoIrmQuestionRow>> {
        let limit = i64::try_from(filter.limit.clamp(1, 10_000))
            .map_err(|_| StoreError::Invalid("CNINFO IRM limit is invalid".to_owned()))?;
        let offset = i64::try_from(filter.offset).unwrap_or(i64::MAX);
        let code = filter.code.as_deref().map(str::trim).unwrap_or_default();
        let keyword = filter.keyword.as_deref().map(str::trim).unwrap_or_default();
        let pattern = format!("%{}%", escape_like(keyword));
        let answered = match filter.answered {
            Some(true) => 1_i64,
            Some(false) => 0_i64,
            None => -1_i64,
        };
        let from = filter.from.as_deref().map(str::trim).unwrap_or_default();
        let to = filter.to.as_deref().map(str::trim).unwrap_or_default();
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT question_id, code, sec_name, question, answer, answered, asked_at, \
             answered_at, asked_ms, answered_ms, source_url, first_seen_at, last_seen_at, \
             run_id FROM cninfo_irm_questions \
             WHERE (?1 = '' OR code = ?1) \
               AND (?2 = '' OR question LIKE ?3 ESCAPE '\\' OR answer LIKE ?3 ESCAPE '\\' \
                    OR sec_name LIKE ?3 ESCAPE '\\') \
               AND (?4 = -1 OR answered = ?4) \
               AND (?5 = '' OR substr(asked_at, 1, 10) >= ?5) \
               AND (?6 = '' OR substr(asked_at, 1, 10) <= ?6) \
             ORDER BY asked_at DESC, question_id DESC LIMIT ?7 OFFSET ?8",
        )?;
        let rows = statement.query_map(
            params![code, keyword, pattern, answered, from, to, limit, offset],
            cninfo_irm_question_from_row,
        )?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn count_cninfo_irm_questions(&self, filter: &CninfoIrmQuestionFilter) -> Result<i64> {
        let code = filter.code.as_deref().map(str::trim).unwrap_or_default();
        let keyword = filter.keyword.as_deref().map(str::trim).unwrap_or_default();
        let pattern = format!("%{}%", escape_like(keyword));
        let answered = match filter.answered {
            Some(true) => 1_i64,
            Some(false) => 0_i64,
            None => -1_i64,
        };
        let from = filter.from.as_deref().map(str::trim).unwrap_or_default();
        let to = filter.to.as_deref().map(str::trim).unwrap_or_default();
        let conn = self.read()?;
        let count = conn.query_row(
            "SELECT COUNT(*) FROM cninfo_irm_questions \
             WHERE (?1 = '' OR code = ?1) \
               AND (?2 = '' OR question LIKE ?3 ESCAPE '\\' OR answer LIKE ?3 ESCAPE '\\' \
                    OR sec_name LIKE ?3 ESCAPE '\\') \
               AND (?4 = -1 OR answered = ?4) \
               AND (?5 = '' OR substr(asked_at, 1, 10) >= ?5) \
               AND (?6 = '' OR substr(asked_at, 1, 10) <= ?6)",
            params![code, keyword, pattern, answered, from, to],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub fn upsert_cninfo_company_profile(&self, row: &CninfoCompanyProfileRow) -> Result<()> {
        validate_cninfo_company_profile(row)?;
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO cninfo_company_profiles(code, name, short_name, full_name, org_id, \
                 stock_type, industry, market, website, email, phone, address, office_address, \
                 business_scope, company_intro, main_business, registered_capital, founded_at, \
                 listed_at, legal_representative, chairman, controller, concepts, region, \
                 raw_introduction, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                 ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, {NOW}) \
                 ON CONFLICT(code) DO UPDATE SET name = excluded.name, \
                 short_name = excluded.short_name, full_name = excluded.full_name, \
                 org_id = excluded.org_id, stock_type = excluded.stock_type, \
                 industry = excluded.industry, market = excluded.market, \
                 website = excluded.website, email = excluded.email, phone = excluded.phone, \
                 address = excluded.address, office_address = excluded.office_address, \
                 business_scope = excluded.business_scope, company_intro = excluded.company_intro, \
                 main_business = excluded.main_business, \
                 registered_capital = excluded.registered_capital, \
                 founded_at = excluded.founded_at, listed_at = excluded.listed_at, \
                 legal_representative = excluded.legal_representative, \
                 chairman = excluded.chairman, controller = excluded.controller, \
                 concepts = excluded.concepts, region = excluded.region, \
                 raw_introduction = excluded.raw_introduction, updated_at = excluded.updated_at"
            ),
            params![
                row.code.trim(),
                row.name.trim(),
                row.short_name.trim(),
                row.full_name.trim(),
                row.org_id.trim(),
                row.stock_type.trim(),
                row.industry.trim(),
                row.market.trim(),
                row.website.trim(),
                row.email.trim(),
                row.phone.trim(),
                row.address.trim(),
                row.office_address.trim(),
                row.business_scope.trim(),
                row.company_intro.trim(),
                row.main_business.trim(),
                row.registered_capital.trim(),
                row.founded_at.trim(),
                row.listed_at.trim(),
                row.legal_representative.trim(),
                row.chairman.trim(),
                row.controller.trim(),
                row.concepts.trim(),
                row.region.trim(),
                row.raw_introduction.trim(),
            ],
        )?;
        Ok(())
    }

    pub fn get_cninfo_company_profile(
        &self,
        code: &str,
    ) -> Result<Option<CninfoCompanyProfileRow>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT code, name, short_name, full_name, org_id, stock_type, industry, \
                 market, website, email, phone, address, office_address, business_scope, \
                 company_intro, main_business, registered_capital, founded_at, listed_at, \
                 legal_representative, chairman, controller, concepts, region, \
                 raw_introduction, updated_at FROM cninfo_company_profiles WHERE code = ?1",
                params![code.trim()],
                cninfo_company_profile_from_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn replace_cninfo_datacenter_records(
        &self,
        code: &str,
        dataset: &str,
        rows: &[CninfoDataCenterRecordRow],
    ) -> Result<usize> {
        let code = code.trim();
        let dataset = dataset.trim();
        if code.is_empty() || code.chars().count() > 16 {
            return Err(StoreError::Invalid(
                "CNINFO data-center code must be 1..=16 characters".to_owned(),
            ));
        }
        if dataset.is_empty() || dataset.chars().count() > 64 {
            return Err(StoreError::Invalid(
                "CNINFO data-center dataset must be 1..=64 characters".to_owned(),
            ));
        }
        for row in rows {
            validate_cninfo_datacenter_record(row)?;
            if row.code.trim() != code || row.dataset.trim() != dataset {
                return Err(StoreError::Invalid(
                    "CNINFO data-center row does not match the target code/dataset".to_owned(),
                ));
            }
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM cninfo_datacenter_records WHERE code = ?1 AND dataset = ?2",
            params![code, dataset],
        )?;
        {
            let mut statement = tx.prepare(&format!(
                "INSERT INTO cninfo_datacenter_records(code, dataset, record_key, period, \
                 payload_json, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, {NOW}) \
                 ON CONFLICT(code, dataset, record_key) DO UPDATE SET period = excluded.period, \
                 payload_json = excluded.payload_json, updated_at = excluded.updated_at"
            ))?;
            for row in rows {
                statement.execute(params![
                    row.code.trim(),
                    row.dataset.trim(),
                    row.record_key.trim(),
                    row.period.trim(),
                    row.payload_json.trim(),
                ])?;
            }
        }
        tx.execute(
            &format!(
                "INSERT INTO cninfo_datacenter_sync(code, dataset, fetched_at, record_count) \
                 VALUES (?1, ?2, {NOW}, ?3) \
                 ON CONFLICT(code, dataset) DO UPDATE SET fetched_at = excluded.fetched_at, \
                 record_count = excluded.record_count"
            ),
            params![code, dataset, rows.len() as i64],
        )?;
        tx.commit()?;
        Ok(rows.len())
    }

    pub fn list_cninfo_datacenter_records(
        &self,
        code: &str,
        dataset: &str,
    ) -> Result<Vec<CninfoDataCenterRecordRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, dataset, record_key, period, payload_json, updated_at \
             FROM cninfo_datacenter_records WHERE code = ?1 AND dataset = ?2 \
             ORDER BY period DESC, record_key ASC",
        )?;
        let rows = statement.query_map(params![code.trim(), dataset.trim()], |row| {
            Ok(CninfoDataCenterRecordRow {
                code: row.get(0)?,
                dataset: row.get(1)?,
                record_key: row.get(2)?,
                period: row.get(3)?,
                payload_json: row.get(4)?,
                updated_at: row.get(5)?,
            })
        })?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn get_cninfo_datacenter_sync(
        &self,
        code: &str,
        dataset: &str,
    ) -> Result<Option<CninfoDataCenterSyncRow>> {
        let conn = self.read()?;
        let row = conn
            .query_row(
                "SELECT code, dataset, fetched_at, record_count FROM cninfo_datacenter_sync \
                 WHERE code = ?1 AND dataset = ?2",
                params![code.trim(), dataset.trim()],
                |row| {
                    Ok(CninfoDataCenterSyncRow {
                        code: row.get(0)?,
                        dataset: row.get(1)?,
                        fetched_at: row.get(2)?,
                        record_count: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn cninfo_irm_question_count(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM cninfo_irm_questions", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn cninfo_profile_count(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM cninfo_company_profiles", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn cninfo_datacenter_record_count(&self) -> Result<i64> {
        let conn = self.read()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM cninfo_datacenter_records",
            [],
            |row| row.get(0),
        )?)
    }

    // -----------------------------------------------------------------------
    // Sector Center
    // -----------------------------------------------------------------------

    pub fn upsert_sector_catalog(&self, row: &SectorCatalogRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_sector_catalog(row))
    }

    /// Inserts a minimal catalog row only when `sector_id` is missing. Never
    /// overwrites an existing name/category.
    pub fn upsert_sector_catalog_minimal(&self, row: &SectorCatalogRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_sector_catalog_minimal(row))
    }

    pub fn get_sector_catalog(&self, sector_id: &str) -> Result<Option<SectorCatalogRow>> {
        let conn = self.read()?;
        crate::sector::get_sector_catalog(&conn, sector_id)
    }

    pub fn list_sector_catalog(
        &self,
        filter: &SectorCatalogFilter,
    ) -> Result<(Vec<SectorCatalogRow>, i64)> {
        let conn = self.read()?;
        crate::sector::list_sector_catalog(&conn, filter)
    }

    pub fn replace_sector_members(
        &self,
        sector_id: &str,
        source: &str,
        rows: &[SectorMemberRow],
    ) -> Result<usize> {
        self.write_batch(|batch| batch.replace_sector_members(sector_id, source, rows))
    }

    pub fn list_sector_members(
        &self,
        sector_id: &str,
        q: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<SectorMemberRow>, i64)> {
        let conn = self.read()?;
        crate::sector::list_sector_members(&conn, sector_id, q, limit, offset)
    }

    pub fn list_sector_members_paged(
        &self,
        sector_id: &str,
        q: Option<&str>,
        source: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<SectorMemberRow>, i64)> {
        let conn = self.read()?;
        crate::sector::list_sector_members_paged(&conn, sector_id, q, source, limit, offset)
    }

    pub fn list_sectors_for_stock(&self, stock_code: &str) -> Result<Vec<SectorMembershipRow>> {
        let conn = self.read()?;
        crate::sector::list_sectors_for_stock(&conn, stock_code)
    }

    pub fn upsert_sector_snapshot(&self, row: &SectorSnapshotRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_sector_snapshot(row))
    }

    pub fn list_sector_snapshots(
        &self,
        sector_id: &str,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SectorSnapshotRow>> {
        let conn = self.read()?;
        crate::sector::list_sector_snapshots(&conn, sector_id, from, to, limit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_sector_snapshots_windowed(
        &self,
        sector_id: &str,
        source: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        days: Option<i64>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<SectorSnapshotRow>> {
        let conn = self.read()?;
        crate::sector::list_sector_snapshots_windowed(
            &conn, sector_id, source, from, to, days, limit, offset,
        )
    }

    pub fn list_sector_series(
        &self,
        sector_id: &str,
        as_of: &str,
        days: i64,
        source: Option<&str>,
    ) -> Result<SectorSeries> {
        let conn = self.read()?;
        crate::sector::list_sector_series(&conn, sector_id, as_of, days, source)
    }

    pub fn upsert_sector_flow(&self, row: &SectorFlowRow) -> Result<()> {
        self.write_batch(|batch| batch.upsert_sector_flow(row))
    }

    pub fn list_sector_flows(
        &self,
        sector_id: &str,
        scope: SectorFlowScope,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SectorFlowRow>> {
        let conn = self.read()?;
        crate::sector::list_sector_flows(&conn, sector_id, scope, from, to, limit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn list_sector_flows_filtered(
        &self,
        sector_id: &str,
        scope: SectorFlowScope,
        source: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<SectorFlowRow>> {
        let conn = self.read()?;
        crate::sector::list_sector_flows_filtered(
            &conn, sector_id, scope, source, from, to, limit, offset,
        )
    }

    pub fn list_sector_flow_series(
        &self,
        sector_id: &str,
        scope: SectorFlowScope,
        as_of: &str,
        days: i64,
        source: Option<&str>,
    ) -> Result<SectorFlowSeries> {
        let conn = self.read()?;
        crate::sector::list_sector_flow_series(&conn, sector_id, scope, as_of, days, source)
    }

    pub fn list_sector_overview(
        &self,
        query: &SectorOverviewQuery,
    ) -> Result<(Vec<SectorOverviewRow>, i64)> {
        let conn = self.read()?;
        crate::sector::list_sector_overview(&conn, query)
    }

    pub fn add_sector_watch(
        &self,
        sector_id: &str,
        note: Option<&str>,
    ) -> Result<(SectorWatchRow, bool)> {
        self.write_batch(|batch| batch.upsert_sector_watch(sector_id, note))
    }

    pub fn remove_sector_watch(&self, sector_id: &str) -> Result<bool> {
        self.write_batch(|batch| batch.remove_sector_watch(sector_id))
    }

    pub fn list_sector_watch(&self) -> Result<Vec<SectorWatchRow>> {
        let conn = self.read()?;
        crate::sector::list_sector_watch(&conn)
    }

    pub fn get_sector_watch(&self, sector_id: &str) -> Result<Option<SectorWatchRow>> {
        let conn = self.read()?;
        crate::sector::get_sector_watch(&conn, sector_id)
    }

    pub fn add_sector_alias(
        &self,
        sector_id: &str,
        alias: &str,
        note: Option<&str>,
    ) -> Result<(SectorAliasRow, bool)> {
        self.write_batch(|batch| batch.upsert_sector_alias(sector_id, alias, note))
    }

    pub fn remove_sector_alias(&self, sector_id: &str, alias_key: &str) -> Result<bool> {
        self.write_batch(|batch| batch.remove_sector_alias(sector_id, alias_key))
    }

    pub fn list_sector_aliases(&self, sector_id: &str) -> Result<Vec<SectorAliasRow>> {
        let conn = self.read()?;
        crate::sector::list_sector_aliases(&conn, sector_id)
    }

    pub fn list_all_sector_aliases(&self) -> Result<Vec<SectorAliasRow>> {
        let conn = self.read()?;
        crate::sector::list_all_sector_aliases(&conn)
    }

    pub fn find_sectors_by_alias_key(&self, alias_key: &str) -> Result<Vec<SectorAliasRow>> {
        let conn = self.read()?;
        crate::sector::find_sectors_by_alias_key(&conn, alias_key)
    }

    pub fn get_sector_detail(&self, sector_id: &str) -> Result<Option<SectorDetailRow>> {
        let conn = self.read()?;
        crate::sector::get_sector_detail(&conn, sector_id)
    }

    pub fn sector_counts(&self) -> Result<SectorCounts> {
        let conn = self.read()?;
        crate::sector::sector_counts(&conn)
    }

    pub fn list_recent_sector_ids(
        &self,
        limit: usize,
        exclude_watched: bool,
    ) -> Result<Vec<String>> {
        let conn = self.read()?;
        crate::sector::list_recent_sector_ids(&conn, limit, exclude_watched)
    }

    pub fn list_sector_news_matches(
        &self,
        terms: &[SectorNewsTerm],
        from: Option<&str>,
        to: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<SectorNewsMatch>, i64)> {
        let conn = self.read()?;
        crate::sector_news::list_sector_news_matches(&conn, terms, from, to, limit, offset)
    }

    pub fn prune_sector_snapshots_before(&self, date: &str) -> Result<usize> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let removed = crate::sector::prune_sector_snapshots_before(&tx, date)?;
        tx.commit()?;
        Ok(removed)
    }

    pub fn prune_sector_flows_before(&self, date: &str) -> Result<usize> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let removed = crate::sector::prune_sector_flows_before(&tx, date)?;
        tx.commit()?;
        Ok(removed)
    }
}

fn cninfo_irm_question_from_row(row: &Row<'_>) -> rusqlite::Result<CninfoIrmQuestionRow> {
    Ok(CninfoIrmQuestionRow {
        question_id: row.get(0)?,
        code: row.get(1)?,
        sec_name: row.get(2)?,
        question: row.get(3)?,
        answer: row.get(4)?,
        answered: row.get::<_, i64>(5)? != 0,
        asked_at: row.get(6)?,
        answered_at: row.get(7)?,
        asked_ms: row.get(8)?,
        answered_ms: row.get(9)?,
        source_url: row.get(10)?,
        first_seen_at: row.get(11)?,
        last_seen_at: row.get(12)?,
        run_id: row.get(13)?,
    })
}

fn cninfo_company_profile_from_row(row: &Row<'_>) -> rusqlite::Result<CninfoCompanyProfileRow> {
    Ok(CninfoCompanyProfileRow {
        code: row.get(0)?,
        name: row.get(1)?,
        short_name: row.get(2)?,
        full_name: row.get(3)?,
        org_id: row.get(4)?,
        stock_type: row.get(5)?,
        industry: row.get(6)?,
        market: row.get(7)?,
        website: row.get(8)?,
        email: row.get(9)?,
        phone: row.get(10)?,
        address: row.get(11)?,
        office_address: row.get(12)?,
        business_scope: row.get(13)?,
        company_intro: row.get(14)?,
        main_business: row.get(15)?,
        registered_capital: row.get(16)?,
        founded_at: row.get(17)?,
        listed_at: row.get(18)?,
        legal_representative: row.get(19)?,
        chairman: row.get(20)?,
        controller: row.get(21)?,
        concepts: row.get(22)?,
        region: row.get(23)?,
        raw_introduction: row.get(24)?,
        updated_at: row.get(25)?,
    })
}

fn validate_cninfo_irm_question(row: &CninfoIrmQuestionRow) -> Result<()> {
    if row.question_id.trim().is_empty() || row.question_id.chars().count() > 64 {
        return Err(StoreError::Invalid(
            "CNINFO IRM question_id must be 1..=64 characters".to_owned(),
        ));
    }
    if row.code.trim().is_empty() || row.code.chars().count() > 16 {
        return Err(StoreError::Invalid(
            "CNINFO IRM code must be 1..=16 characters".to_owned(),
        ));
    }
    if row.question.trim().is_empty() || row.question.chars().count() > 20_000 {
        return Err(StoreError::Invalid(
            "CNINFO IRM question must be 1..=20000 characters".to_owned(),
        ));
    }
    if row.answer.chars().count() > 20_000 {
        return Err(StoreError::Invalid(
            "CNINFO IRM answer must not exceed 20000 characters".to_owned(),
        ));
    }
    if row.source_url.trim().is_empty() || row.source_url.chars().count() > 2048 {
        return Err(StoreError::Invalid(
            "CNINFO IRM source_url must be 1..=2048 characters".to_owned(),
        ));
    }
    Ok(())
}

fn validate_cninfo_company_profile(row: &CninfoCompanyProfileRow) -> Result<()> {
    if row.code.trim().is_empty() || row.code.chars().count() > 16 {
        return Err(StoreError::Invalid(
            "CNINFO company profile code must be 1..=16 characters".to_owned(),
        ));
    }
    if row.name.chars().count() > 128 || row.full_name.chars().count() > 256 {
        return Err(StoreError::Invalid(
            "CNINFO company profile name is too long".to_owned(),
        ));
    }
    if row.org_id.chars().count() > 64 {
        return Err(StoreError::Invalid(
            "CNINFO company profile org_id is too long".to_owned(),
        ));
    }
    Ok(())
}

fn validate_cninfo_datacenter_record(row: &CninfoDataCenterRecordRow) -> Result<()> {
    if row.record_key.trim().is_empty() || row.record_key.chars().count() > 256 {
        return Err(StoreError::Invalid(
            "CNINFO data-center record_key must be 1..=256 characters".to_owned(),
        ));
    }
    if row.payload_json.trim().is_empty() {
        return Err(StoreError::Invalid(
            "CNINFO data-center payload_json must not be empty".to_owned(),
        ));
    }
    serde_json::from_str::<Value>(&row.payload_json).map_err(|error| {
        StoreError::Invalid(format!(
            "CNINFO data-center payload_json is not valid JSON: {error}"
        ))
    })?;
    Ok(())
}

fn cninfo_company_from_row(row: &Row<'_>) -> rusqlite::Result<CninfoCompanyRow> {
    Ok(CninfoCompanyRow {
        code: row.get(0)?,
        name: row.get(1)?,
        pinyin: row.get(2)?,
        category: row.get(3)?,
        org_id: row.get(4)?,
        exchange: row.get(5)?,
        delisted: row.get::<_, i64>(6)? != 0,
        updated_at: row.get(7)?,
    })
}

fn cninfo_announcement_from_row(row: &Row<'_>) -> rusqlite::Result<CninfoAnnouncementRow> {
    Ok(CninfoAnnouncementRow {
        announcement_id: row.get(0)?,
        code: row.get(1)?,
        sec_name: row.get(2)?,
        org_id: row.get(3)?,
        title: row.get(4)?,
        published_at: row.get(5)?,
        timestamp_ms: row.get(6)?,
        category: row.get(7)?,
        column_id: row.get(8)?,
        page_column: row.get(9)?,
        announcement_type: row.get(10)?,
        pdf_url: row.get(11)?,
        detail_url: row.get(12)?,
        adjunct_size: row.get(13)?,
        adjunct_type: row.get(14)?,
        content_hash: row.get(15)?,
        first_seen_at: row.get(16)?,
        last_seen_at: row.get(17)?,
        run_id: row.get(18)?,
    })
}

fn validate_cninfo_company(row: &CninfoCompanyRow) -> Result<()> {
    if row.code.trim().is_empty() || row.code.chars().count() > 16 {
        return Err(StoreError::Invalid(
            "CNINFO company code must be 1..=16 characters".to_owned(),
        ));
    }
    if row.name.trim().is_empty() || row.name.chars().count() > 128 {
        return Err(StoreError::Invalid(
            "CNINFO company name must be 1..=128 characters".to_owned(),
        ));
    }
    if row.org_id.trim().is_empty() || row.org_id.chars().count() > 64 {
        return Err(StoreError::Invalid(
            "CNINFO company org_id must be 1..=64 characters".to_owned(),
        ));
    }
    if !matches!(row.exchange.trim(), "szse" | "sse" | "bj") {
        return Err(StoreError::Invalid(
            "CNINFO company exchange must be szse, sse or bj".to_owned(),
        ));
    }
    Ok(())
}

fn validate_cninfo_announcement(row: &CninfoAnnouncementRow) -> Result<()> {
    if row.announcement_id.trim().is_empty() || row.announcement_id.chars().count() > 64 {
        return Err(StoreError::Invalid(
            "CNINFO announcement_id must be 1..=64 characters".to_owned(),
        ));
    }
    if row.code.trim().is_empty() || row.code.chars().count() > 16 {
        return Err(StoreError::Invalid(
            "CNINFO announcement code must be 1..=16 characters".to_owned(),
        ));
    }
    if row.title.trim().is_empty() || row.title.chars().count() > 1024 {
        return Err(StoreError::Invalid(
            "CNINFO announcement title must be 1..=1024 characters".to_owned(),
        ));
    }
    if row.detail_url.trim().is_empty() || row.detail_url.chars().count() > 2048 {
        return Err(StoreError::Invalid(
            "CNINFO announcement detail_url must be 1..=2048 characters".to_owned(),
        ));
    }
    if let Some(url) = row.pdf_url.as_deref() {
        if !url.trim().is_empty() && url.chars().count() > 2048 {
            return Err(StoreError::Invalid(
                "CNINFO announcement pdf_url is too long".to_owned(),
            ));
        }
    }
    Ok(())
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}
