use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::Value;

use crate::batch::{self, Batch};
use crate::error::StoreError;
use crate::model::{
    AuditEntry, CapitalChangeRow, ChangeEntry, Checkpoint, CollectionMode, CollectionTask,
    DatasetState, F10Row, FinancialArchiveRow, FinancialReportRow, FinancialSnapshotRow, KlineRow,
    McpCallRow, McpToolState, MinuteRow, NewTask, NewsArticle, NewsArticleInput, NewsBody,
    NewsChannel, PayloadRow, QuoteSnapshotRow, RunStatus, RunSummary, TickRow,
};
use crate::schema::{
    MIGRATION_1, MIGRATION_2, MIGRATION_3, MIGRATION_4, MIGRATION_5, MIGRATION_6,
    MIGRATION_6_ADD_SHARDS, SCHEMA_VERSION,
};

pub type Result<T> = std::result::Result<T, StoreError>;

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";
const TASK_COLUMNS: &str = "id, name, port, dataset, method, params_json, mode, watermark_type, \
    overlap_days, shard_size, max_pages, max_records, schedule_kind, schedule_expr, enabled, \
    timeout_ms, retry, concurrency, retention_days, created_at, updated_at";
const NEWS_COLUMNS: &str = "id, dataset, source, scope_type, scope_key, code, channel_id, kind, \
    rec_id, article_key, title, published_at, summary, info_src, url, attach_file, is_research, \
    content_hash, first_seen_at, last_seen_at, run_id";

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

    #[allow(clippy::too_many_arguments)]
    pub fn start_run(
        &self,
        task_id: i64,
        trigger: &str,
        mode: CollectionMode,
        range_start: Option<&str>,
        range_end: Option<&str>,
        watermark_before: Option<&str>,
        resumed_from: Option<i64>,
    ) -> Result<i64> {
        self.begin_run(
            task_id,
            trigger,
            mode,
            range_start,
            range_end,
            watermark_before,
            resumed_from,
            None,
        )
    }

    /// Opens a run row and snapshots the shard count it is about to work through.
    ///
    /// The count is stored rather than derived on read: the console used to
    /// recompute it from the task definition every time, so editing a task
    /// rewrote the progress denominator of runs that had already finished.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_run(
        &self,
        task_id: i64,
        trigger: &str,
        mode: CollectionMode,
        range_start: Option<&str>,
        range_end: Option<&str>,
        watermark_before: Option<&str>,
        resumed_from: Option<i64>,
        total_shards: Option<i64>,
    ) -> Result<i64> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO collection_runs(task_id, \"trigger\", mode, range_start, range_end, \
                 watermark_before, resumed_from, started_at, status, total_shards) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, {NOW}, 'running', ?8)"
            ),
            params![
                task_id,
                trigger,
                mode.as_str(),
                range_start,
                range_end,
                watermark_before,
                resumed_from,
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
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, trade_date, minute, price, volume, amount, avg_price \
             FROM minute_bars WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR trade_date = ?2) \
             ORDER BY trade_date DESC, minute ASC LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows = statement.query(params![
            code,
            trade_date,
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
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, trade_date, seq, time, price, volume, side FROM trade_ticks \
             WHERE (?1 IS NULL OR code = ?1) AND (?2 IS NULL OR trade_date = ?2) \
             ORDER BY trade_date DESC, seq ASC LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows = statement.query(params![
            code,
            trade_date,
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
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, entry, section, fetched_at FROM f10_documents \
             WHERE (?1 IS NULL OR code = ?1) AND (?2 IS NULL OR entry = ?2) \
             ORDER BY fetched_at DESC, code LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows =
            statement.query(params![code, entry, limit.clamp(1, 2000), offset.max(0)])?;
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

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_financial_snapshot(
        &self,
        code: &str,
        updated_date: &str,
        ipo_date: Option<&str>,
        eps: Option<f64>,
        bvps: Option<f64>,
        total_assets: Option<f64>,
        net_assets: Option<f64>,
        revenue: Option<f64>,
        net_profit: Option<f64>,
        operating_profit: Option<f64>,
        total_shares: Option<f64>,
        float_shares: Option<f64>,
        shareholders: Option<i64>,
        province_code: Option<i64>,
        industry_code: Option<i64>,
        run_id: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn()?;
        batch::write_financial_snapshot(
            &conn,
            &batch::FinancialSnapshot {
                code,
                updated_date,
                ipo_date,
                eps,
                bvps,
                total_assets,
                net_assets,
                revenue,
                net_profit,
                operating_profit,
                total_shares,
                float_shares,
                shareholders,
                province_code,
                industry_code,
            },
            run_id,
        )
    }

    pub fn list_financial_snapshots(
        &self,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<FinancialSnapshotRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, updated_date, ipo_date, eps, bvps, total_assets, net_assets, revenue, \
             net_profit, operating_profit, total_shares, float_shares, shareholders, \
             province_code, industry_code FROM financial_snapshots \
             WHERE (?1 IS NULL OR code = ?1) \
             ORDER BY updated_date DESC, code LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 2000), offset.max(0)])?;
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

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_capital_change(
        &self,
        code: &str,
        change_date: &str,
        category: i64,
        category_name: Option<&str>,
        c1: Option<f64>,
        c2: Option<f64>,
        c3: Option<f64>,
        c4: Option<f64>,
        run_id: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn()?;
        batch::write_capital_change(
            &conn,
            &CapitalChangeRow {
                code: code.to_owned(),
                change_date: change_date.to_owned(),
                category,
                category_name: category_name.map(str::to_owned),
                c1,
                c2,
                c3,
                c4,
            },
            run_id,
        )
    }

    pub fn list_capital_changes(
        &self,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<CapitalChangeRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, change_date, category, category_name, c1, c2, c3, c4 FROM capital_changes \
             WHERE (?1 IS NULL OR code = ?1) \
             ORDER BY change_date DESC, code LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 5000), offset.max(0)])?;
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
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, market_id, report_date, field_count, source_file, fetched_at \
             FROM financial_reports WHERE (?1 IS NULL OR code = ?1) \
             AND (?2 IS NULL OR report_date = ?2) \
             ORDER BY report_date DESC, code LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows = statement.query(params![
            code,
            report_date,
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
            runs.push(RunSummary {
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
            });
        }
        Ok(runs)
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
                 last_run_id, status, rows, updated_at \
                 FROM dataset_state WHERE dataset = ?1 AND scope_key = ?2",
                params![dataset, scope_key],
                |row| {
                    Ok(DatasetState {
                        dataset: row.get(0)?,
                        scope_key: row.get(1)?,
                        watermark: row.get(2)?,
                        last_full_at: row.get(3)?,
                        last_incremental_at: row.get(4)?,
                        last_run_id: row.get(5)?,
                        status: row.get(6)?,
                        rows: row.get(7)?,
                        updated_at: row.get(8)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_dataset_state(&self, state: &DatasetState) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, watermark, last_full_at, \
                 last_incremental_at, last_run_id, status, rows, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 watermark = excluded.watermark, last_full_at = excluded.last_full_at, \
                 last_incremental_at = excluded.last_incremental_at, \
                 last_run_id = excluded.last_run_id, status = excluded.status, \
                 rows = excluded.rows, updated_at = excluded.updated_at"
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
            ],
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
                 last_run_id, status, rows, updated_at) \
                 VALUES (?1, ?2, ?3, {NOW}, ?4, 'success', 0, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 watermark = excluded.watermark, last_incremental_at = excluded.last_incremental_at, \
                 last_run_id = excluded.last_run_id, status = 'success', updated_at = excluded.updated_at"
            ),
            params![dataset, scope_key, watermark, run_id],
        )?;
        Ok(())
    }

    pub fn mark_full(&self, dataset: &str, scope_key: &str, run_id: i64, rows: i64) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            &format!(
                "INSERT INTO dataset_state(dataset, scope_key, last_full_at, last_run_id, status, \
                 rows, updated_at) VALUES (?1, ?2, {NOW}, ?3, 'success', ?4, {NOW}) \
                 ON CONFLICT(dataset, scope_key) DO UPDATE SET \
                 last_full_at = excluded.last_full_at, last_run_id = excluded.last_run_id, \
                 status = 'success', rows = excluded.rows, updated_at = excluded.updated_at"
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

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_payload(
        &self,
        run_id: Option<i64>,
        port: u16,
        dataset: &str,
        code: &str,
        trade_date: &str,
        params_hash: &str,
        payload: &Value,
    ) -> Result<()> {
        self.write_batch(|batch| {
            batch.upsert_payload(
                run_id,
                port,
                dataset,
                code,
                trade_date,
                params_hash,
                payload,
            )
        })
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

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_quote_snapshot(
        &self,
        code: &str,
        ts: &str,
        price: Option<f64>,
        pre_close: Option<f64>,
        open: Option<f64>,
        high: Option<f64>,
        low: Option<f64>,
        volume: Option<f64>,
        amount: Option<f64>,
        depth: Option<&Value>,
        run_id: Option<i64>,
    ) -> Result<()> {
        self.write_batch(|batch| {
            batch.upsert_quote_snapshot(
                code, ts, price, pre_close, open, high, low, volume, amount, depth, run_id,
            )
        })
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
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT seq, dataset, scope_key, op, row_key, payload_json, created_at \
             FROM change_log WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let mut rows = statement.query(params![after_seq, limit])?;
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
                 is_research, content_hash FROM news_articles \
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
                    })
                },
            )
            .optional()?;
        let changed = existing
            .as_ref()
            .map(|snapshot| news_changed(snapshot, article))
            .unwrap_or(true);

        tx.execute(
            &format!(
                "INSERT INTO news_articles(dataset, source, scope_type, scope_key, code, \
                 channel_id, kind, rec_id, article_key, title, published_at, summary, info_src, \
                 url, attach_file, is_research, content_hash, first_seen_at, last_seen_at, run_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                 ?16, ?17, {NOW}, {NOW}, ?18) \
                 ON CONFLICT(source, scope_key, article_key) DO UPDATE SET \
                 dataset = excluded.dataset, scope_type = excluded.scope_type, \
                 code = excluded.code, channel_id = excluded.channel_id, kind = excluded.kind, \
                 rec_id = excluded.rec_id, title = excluded.title, \
                 published_at = excluded.published_at, summary = excluded.summary, \
                 info_src = excluded.info_src, url = excluded.url, \
                 attach_file = excluded.attach_file, is_research = excluded.is_research, \
                 content_hash = excluded.content_hash, last_seen_at = excluded.last_seen_at, \
                 run_id = excluded.run_id"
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
        let conn = self.read()?;
        let mut statement = conn.prepare(&format!(
            "SELECT {NEWS_COLUMNS} FROM news_articles \
             WHERE (?1 IS NULL OR dataset = ?1) AND (?2 IS NULL OR scope_key = ?2) \
             ORDER BY COALESCE(published_at, first_seen_at) DESC, id DESC LIMIT ?3 OFFSET ?4"
        ))?;
        let mut rows = statement.query(params![
            dataset,
            scope_key,
            limit.clamp(1, 1_000),
            offset.max(0)
        ])?;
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

    // ---------------------------------------------------------- data browsing

    pub fn list_payloads(
        &self,
        dataset: Option<&str>,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<PayloadRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT id, dataset, code, trade_date, fetched_at, length(payload_json), run_id \
             FROM collected_payloads \
             WHERE (?1 IS NULL OR dataset = ?1) AND (?2 IS NULL OR code = ?2) \
             ORDER BY id DESC LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows =
            statement.query(params![dataset, code, limit.clamp(1, 1000), offset.max(0)])?;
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
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM collected_payloads WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        match payload {
            Some(text) => Ok(Some(serde_json::from_str(&text)?)),
            None => Ok(None),
        }
    }

    pub fn list_klines(
        &self,
        code: Option<&str>,
        period: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<KlineRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, source, period, adjust, trade_date, open, high, low, close, volume, amount \
             FROM kline_bars \
             WHERE (?1 IS NULL OR code = ?1) AND (?2 IS NULL OR period = ?2) \
             ORDER BY trade_date DESC, code LIMIT ?3 OFFSET ?4",
        )?;
        let mut rows =
            statement.query(params![code, period, limit.clamp(1, 5000), offset.max(0)])?;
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

    pub fn list_quote_snapshots(
        &self,
        code: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<QuoteSnapshotRow>> {
        let conn = self.read()?;
        let mut statement = conn.prepare(
            "SELECT code, ts, price, pre_close, open, high, low, volume, amount \
             FROM quote_snapshots WHERE (?1 IS NULL OR code = ?1) \
             ORDER BY ts DESC, code LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = statement.query(params![code, limit.clamp(1, 5000), offset.max(0)])?;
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
    })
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
}

fn news_changed(snapshot: &NewsSnapshot, article: &NewsArticleInput) -> bool {
    snapshot.title != article.title
        || snapshot.published_at != article.published_at
        || snapshot.summary != article.summary
        || snapshot.info_src != article.info_src
        || snapshot.url != article.url
        || snapshot.attach_file != article.attach_file
        || snapshot.is_research != article.is_research
        || snapshot.content_hash != article.content_hash
}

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
    Ok(())
}
