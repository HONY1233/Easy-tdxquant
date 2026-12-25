//! Task execution: shard a collection task across codes, call the data plane
//! with per-request timeouts and retries, persist every payload, and close the
//! run with checkpoints plus dataset state.
//!
//! Scope of this slice: one gateway call per shard. Paging stays with the
//! dataset-specific collectors (news already has one); generic methods that
//! page must be modelled explicitly rather than guessed from a response shape,
//! so nothing here silently drops later pages.
#![allow(clippy::items_after_test_module)]

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use etdx::pacing::{PaceError, PaceOutcome, UpstreamSource};
use etdx::sector::{
    self, F10HistoryLimiter, ParsedSectorData, SectorCatalogRecord, SectorFlowRecord, SectorKind,
    SectorMemberRecord, SectorRateGate, SectorSnapshotRecord, SectorValidationError,
};
use etdx::OperationOptions;
use etdx_store::{
    CollectionMode, CollectionTask, NewPayload, RunStart, RunStatus, SectorCatalogRow,
    SectorFlowRow, SectorMemberRow, SectorSnapshotRow, Store, StoreError,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::clock::{
    civil_from_days, days_from_civil, format_iso_utc, now_epoch, shanghai_date as shanghai_date_at,
};
use crate::datasets::TypedOutcome;
use crate::news::{scope_from_params, NewsScope, StopReason};
use crate::news_collect::{collect_news_scope, NewsBodyOptions, NewsRpc, NewsRunOptions};

/// Boxed RPC future so the engine can stay object-safe and spawnable.
pub type RpcFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

/// Async boundary onto the local gateway. Implemented for `GatewayHandle` in
/// production and by deterministic mocks in tests.
pub trait Rpc: Send + Sync {
    fn call(&self, method: &str, params: Value) -> RpcFuture<'_>;
}

#[derive(Debug, Error)]
pub enum CollectError {
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("task {0} does not exist")]
    TaskNotFound(i64),
    #[error("task {task_id} is disabled")]
    TaskDisabled { task_id: i64 },
    #[error("task {task_id} has no gateway method")]
    MissingMethod { task_id: i64 },
    #[error("task {task_id}: {detail}")]
    InvalidWindow { task_id: i64, detail: String },
    #[error("task {task_id}: {detail}")]
    InvalidNewsScope { task_id: i64, detail: String },
    #[error("news: {0}")]
    News(String),
    #[error("cninfo: {0}")]
    Cninfo(String),
    #[error("sector: {0}")]
    Sector(String),
    #[error("task {task_id}: sector execution requires a SectorRpc execution context")]
    SectorRpcUnavailable { task_id: i64 },
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub trigger: String,
    pub resumed_from: Option<i64>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            trigger: "manual".to_owned(),
            resumed_from: None,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RunReport {
    pub run_id: i64,
    pub task_id: i64,
    pub status: String,
    pub shards: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub rows: i64,
    pub typed_rows: i64,
    pub bytes: i64,
    pub retries: u32,
    pub duration_ms: u64,
    pub error: Option<String>,
}

struct ShardOutcome {
    rows: i64,
    typed_rows: i64,
    watermark: Option<String>,
    bytes: i64,
    retries: u32,
    /// Set when the dataset owns a typed table but the payload did not match
    /// it. Carried up to the run so the skip becomes auditable instead of
    /// disappearing into a successful-looking shard.
    typed_skipped: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct ShardLimits<'a> {
    /// Rows left before `max_records` stops this shard's paging.
    remaining: Option<i64>,
    /// Shard/page keys a resumed run already committed.
    skip: &'a HashSet<String>,
}

/// Splits a code list into fixed-size shards; anything else is a single unit.
///
/// The shard key has to match what the gateway method actually declares. Every
/// series method binds `code` (singular) and accepts either a string or an
/// array, and `Arguments::bind` rejects any keyword outside the signature — so a
/// `codes` parameter reaches the method as `unexpected keyword argument` and no
/// shard can ever succeed. `codes` stays readable as a fallback for tasks
/// written before this, and the key is preserved on write so old checkpoints
/// keep their identity. A string `code` is never sharded: the gateway returns a
/// bare object for a string and a per-code map for an array, and splitting would
/// silently change that shape.
pub fn build_shards(task: &CollectionTask) -> Vec<(String, Value)> {
    // Sector tasks iterate their own sector list/date window; generic sharding
    // would split params.codes into unrelated shards.
    if task.dataset.starts_with("sector.") || task.method.starts_with("sector.") {
        return vec![("all".to_owned(), task.params.clone())];
    }
    let found = ["code", "codes"].into_iter().find_map(|key| {
        let codes = task
            .params
            .get(key)?
            .as_array()
            .filter(|items| !items.is_empty())?;
        Some((key, codes))
    });
    let Some((key, codes)) = found else {
        return vec![("all".to_owned(), task.params.clone())];
    };
    let size = usize::try_from(task.shard_size.max(1)).unwrap_or(1);
    codes
        .chunks(size.max(1))
        .map(|chunk| {
            let mut params = task.params.clone();
            if let Some(map) = params.as_object_mut() {
                map.insert(key.to_owned(), Value::Array(chunk.to_vec()));
            }
            let first = chunk
                .first()
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            (format!("{key}:{first}"), params)
        })
        .collect()
}

/// Rows carried by a gateway result: the array length, a known envelope's
/// array, or one scalar record.
///
/// A multi-code response is a map of per-security objects, so counting it as a
/// single record would under-report the shard by the whole basket. The map is
/// unfolded first and each security counted on its own.
pub fn count_rows(value: &Value) -> i64 {
    if let Some(items) = crate::datasets::expand_code_map(value) {
        return items.iter().map(count_rows).sum();
    }
    match value {
        Value::Null => 0,
        Value::Array(items) => items.len() as i64,
        Value::Object(map) => {
            // `points` (minutes) and `ticks` (trades) are the series envelopes;
            // omitting them made a 1.3 MB tick page count as a single record.
            for key in [
                "rows", "items", "records", "bars", "data", "list", "points", "ticks",
            ] {
                if let Some(Value::Array(items)) = map.get(key) {
                    return items.len() as i64;
                }
            }
            if map.is_empty() {
                0
            } else {
                1
            }
        }
        _ => 1,
    }
}

/// Opens a run row before any network work so the console can show progress.
///
/// The shard count is frozen here, not recomputed on read: a task edit must not
/// change the progress denominator of a run that already finished.
pub async fn start_run(
    store: &Arc<Store>,
    task: &CollectionTask,
    options: &RunOptions,
) -> Result<i64, CollectError> {
    let store = Arc::clone(store);
    let task = task.clone();
    let total_shards = i64::try_from(build_shards(&task).len()).map_or(i64::MAX, |count| count);
    let trigger = options.trigger.clone();
    let resumed_from = options.resumed_from;
    let dataset = task.dataset.clone();
    let scope_key = format!("port:{}", task.port);
    // The run row and the dataset state are written in one blocking hop: a
    // `running` state that lags its run by a scheduler tick would show a stale
    // green while the shards are already in flight.
    let run_id = tokio::task::spawn_blocking(move || -> Result<i64, StoreError> {
        let run_id = store.begin_run(
            &RunStart {
                task_id: task.id,
                trigger: &trigger,
                mode: task.mode,
                range_start: None,
                range_end: None,
                watermark_before: None,
                resumed_from,
            },
            Some(total_shards),
        )?;
        store.mark_dataset_running(&dataset, &scope_key, run_id)?;
        Ok(run_id)
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;
    Ok(run_id)
}

/// Runs an already-open run row to completion without a cancellation handle.
pub async fn execute_run<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    task: CollectionTask,
    run_id: i64,
) -> Result<RunReport, CollectError> {
    execute_run_cancellable(store, rpc, task, run_id, Arc::new(AtomicBool::new(false))).await
}

/// Runs an already-open run row, honouring a cooperative cancellation flag.
///
/// The flag is checked between shard batches, so in-flight requests finish and
/// their payloads are kept; the run is then closed as `cancelled`.
pub async fn execute_run_cancellable<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
) -> Result<RunReport, CollectError> {
    execute_run_controlled(
        store,
        rpc,
        task,
        run_id,
        cancel,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .await
}

/// Full execution entry point: cancellation, cooperative pause and optional
/// resume from an earlier run's successful checkpoints.
///
/// Sector tasks require [`SectorExecutionContext`]; calling this legacy entry
/// point for a `sector.*` task fails without sending any request.
pub async fn execute_run_controlled<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    resume_from: Option<i64>,
) -> Result<RunReport, CollectError> {
    execute_run_controlled_with_context(store, rpc, task, run_id, cancel, pause, resume_from, None)
        .await
}

/// Full execution entry point with an optional structured Sector context.
/// Non-sector tasks ignore `sector_context` and keep the historical generic
/// RPC mock path.
#[allow(clippy::too_many_arguments)]
pub async fn execute_run_controlled_with_context<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    mut task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    resume_from: Option<i64>,
    sector_context: Option<SectorExecutionContext>,
) -> Result<RunReport, CollectError> {
    // CNINFO tasks use the dedicated disclosure page loop, not the gateway
    // one-call-per-shard path.
    if task.dataset.starts_with("cninfo.") || task.method.starts_with("cninfo.") {
        let cninfo = sector_context
            .as_ref()
            .and_then(|context| context.cninfo.clone());
        return execute_cninfo_run(store, task, run_id, cancel, pause, cninfo).await;
    }
    // Sector Center tasks use their own structured RPC and rate gate. They
    // never fall back to the generic `Rpc` string adapter.
    if task.dataset.starts_with("sector.") || task.method.starts_with("sector.") {
        let Some(context) = sector_context else {
            let error = CollectError::SectorRpcUnavailable { task_id: task.id };
            let message = error.to_string();
            finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
            record_dataset_failure(&store, &task, run_id, &message).await;
            return Err(error);
        };
        return execute_sector_run_inner(store, context, task, run_id, cancel, pause, resume_from)
            .await;
    }
    // News datasets use the dedicated page loop, not the generic one-call-per-
    // shard path: only that loop knows the page/dedup/watermark rules.
    let news_scope = match scope_from_params(&task.dataset, &task.method, &task.params) {
        Ok(scope) => scope,
        Err(detail) => {
            let error = CollectError::InvalidNewsScope {
                task_id: task.id,
                detail,
            };
            let message = error.to_string();
            finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
            record_dataset_failure(&store, &task, run_id, &message).await;
            return Err(error);
        }
    };
    if let Some(scope) = news_scope {
        return execute_news_run(store, rpc, task, run_id, cancel, pause, resume_from, scope).await;
    }
    if task.method.trim().is_empty() {
        let error = CollectError::MissingMethod { task_id: task.id };
        finish(
            &store,
            run_id,
            RunStatus::Failed,
            0,
            0,
            Some(&error.to_string()),
        )
        .await?;
        // The pre-flight rejection is a failed attempt like any other: leaving
        // the state at its previous `success` is the exact false green that
        // `last_attempt_at` exists to prevent.
        record_dataset_failure(&store, &task, run_id, &error.to_string()).await;
        return Err(error);
    }

    // Resolve the request window before sharding: every shard inherits the same
    // start/end, and an explicit task parameter always wins over the watermark.
    let window = match resolve_window(&store, &task).await {
        Ok(window) => window,
        Err(error) => {
            let message = error.to_string();
            finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
            record_dataset_failure(&store, &task, run_id, &message).await;
            return Err(error);
        }
    };
    let resume_skip = match load_resume_skip(&store, resume_from).await {
        Ok(skip) => skip,
        Err(error) => {
            let message = error.to_string();
            finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
            record_dataset_failure(&store, &task, run_id, &message).await;
            return Err(error);
        }
    };
    if let Some(plan) = window {
        if let Some(map) = task.params.as_object_mut() {
            for (key, value) in plan {
                map.insert(key, value);
            }
        }
    }
    let record_cap = task.max_records.filter(|value| *value > 0);

    let started = Instant::now();
    let shards = build_shards(&task);
    let concurrency = usize::try_from(task.concurrency.max(1)).unwrap_or(1);
    let mut succeeded = 0_usize;
    let mut failed = 0_usize;
    let mut rows = 0_i64;
    let mut typed_rows = 0_i64;
    let mut watermark: Option<String> = None;
    let mut bytes = 0_i64;
    let mut retries = 0_u32;
    let mut first_error: Option<String> = None;
    let mut cancelled = false;
    let mut paused = false;
    let mut capped = false;
    // A dataset whose typed table stayed empty while the payload arrived is a
    // contract drift, not a normal outcome. Collected per run so it lands in the
    // audit log exactly once instead of once per shard.
    let mut typed_skipped: Option<&'static str> = None;
    let mut typed_skipped_shards = 0_usize;

    for batch in shards.chunks(concurrency) {
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        if pause.load(Ordering::SeqCst) {
            paused = true;
            break;
        }
        if record_cap.is_some_and(|cap| rows >= cap) {
            capped = true;
            break;
        }
        let remaining = record_cap.map(|cap| (cap - rows).max(1));
        let mut set = tokio::task::JoinSet::new();
        for (key, params) in batch {
            let store = Arc::clone(&store);
            let rpc = rpc.clone();
            let task = task.clone();
            let key = key.clone();
            let params = params.clone();
            let skip = resume_skip.clone();
            set.spawn(async move {
                let limits = ShardLimits {
                    remaining,
                    skip: &skip,
                };
                run_shard(&store, &rpc, &task, run_id, &key, params, limits).await
            });
        }
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(Ok(outcome)) => {
                    succeeded += 1;
                    if outcome.typed_skipped.is_some() {
                        typed_skipped_shards += 1;
                        if typed_skipped.is_none() {
                            typed_skipped = outcome.typed_skipped;
                        }
                    }
                    rows += outcome.rows;
                    typed_rows += outcome.typed_rows;
                    if let Some(value) = outcome.watermark {
                        if watermark
                            .as_deref()
                            .is_none_or(|current| value.as_str() > current)
                        {
                            watermark = Some(value);
                        }
                    }
                    bytes += outcome.bytes;
                    retries += outcome.retries;
                }
                Ok(Err(message)) => {
                    failed += 1;
                    if first_error.is_none() {
                        first_error = Some(message);
                    }
                }
                Err(error) => {
                    failed += 1;
                    if first_error.is_none() {
                        first_error = Some(format!("shard task failed: {error}"));
                    }
                }
            }
        }
        // Heartbeat: a batch just settled, so the row/page counters the console
        // polls are now real. Failures are ignored on purpose — progress is a
        // display concern and must never abort a collection run.
        let store_progress = Arc::clone(&store);
        let done = (succeeded + failed) as i64;
        let _ = tokio::task::spawn_blocking(move || {
            store_progress.touch_run_progress(run_id, done, rows, bytes)
        })
        .await;
    }

    let status = if cancelled {
        RunStatus::Cancelled
    } else if paused {
        RunStatus::Paused
    } else if failed == 0 {
        RunStatus::Success
    } else {
        // Partial collection is reported as a failure: the dataset is
        // incomplete and must not look like a clean run.
        RunStatus::Failed
    };
    let error = if cancelled {
        Some("cancelled before the remaining shards ran".to_owned())
    } else if paused {
        Some(format!(
            "paused after {}/{} shards; resume to finish the rest",
            succeeded + failed,
            shards.len()
        ))
    } else {
        first_error.map(|message| {
            // Quantify every partial failure, not just multi-shard ones: a run
            // where one shard of two failed used to report only the bare error,
            // which reads exactly like a total outage in the monitor.
            if failed >= shards.len() {
                message
            } else {
                format!(
                    "{failed}/{} shards failed; first error: {message}",
                    shards.len()
                )
            }
        })
    };

    let store_write = Arc::clone(&store);
    let dataset = task.dataset.clone();
    let port = task.port;
    let mode = task.mode;
    let shard_total = shards.len();
    let success = succeeded;
    let was_paused = paused;
    let was_capped = capped;
    let error_for_run = error.clone();
    let advance = task.watermark_type.is_some() && failed == 0 && !cancelled && !paused;
    let watermark_after = if advance { watermark.clone() } else { None };
    let skipped_reason = typed_skipped;
    let skipped_shards = typed_skipped_shards;
    tokio::task::spawn_blocking(move || -> Result<(), StoreError> {
        store_write.finish_run(
            run_id,
            status,
            rows,
            bytes,
            error_for_run.as_deref(),
            watermark_after.as_deref(),
        )?;
        // Best effort: the run row is already final, and an audit write that
        // fails must not turn a completed collection into an error.
        if let Some(reason) = skipped_reason {
            let _ = store_write.append_audit(
                "system",
                "collect.typed_skipped",
                &format!("dataset:{dataset}"),
                &json!({
                    "dataset": dataset.clone(),
                    "reason": reason,
                    "shards_skipped": skipped_shards,
                    "shards_total": shard_total,
                    "run_id": run_id,
                    "rows": rows,
                }),
                None,
            );
        }
        let scope_key = format!("port:{port}");
        if was_capped {
            let _ = store_write.append_audit(
                "system",
                "collect.max_records",
                &format!("dataset:{dataset}"),
                &json!({
                    "dataset": dataset.clone(),
                    "run_id": run_id,
                    "rows": rows,
                    "max_records": task.max_records,
                    "shards_total": shard_total,
                }),
                None,
            );
        }
        if was_paused {
            // A pause is an intentional stop, not a failed attempt: keep the
            // watermark where it was and leave the dataset status resumable.
            store_write.mark_dataset_paused(&dataset, &scope_key, run_id)?;
        } else if failed == 0 && !cancelled {
            if mode == CollectionMode::Full {
                store_write.mark_full(&dataset, &scope_key, run_id, rows)?;
            } else {
                let state = etdx_store::DatasetState {
                    dataset: dataset.clone(),
                    scope_key: scope_key.clone(),
                    watermark: watermark_after.clone(),
                    last_full_at: None,
                    last_incremental_at: Some(now_iso()),
                    last_run_id: Some(run_id),
                    status: "success".to_owned(),
                    rows,
                    last_attempt_at: Some(now_iso()),
                    last_error: None,
                    consecutive_failures: 0,
                    updated_at: now_iso(),
                };
                store_write.upsert_dataset_state(&state)?;
            }
            if let Some(value) = watermark_after.as_deref() {
                store_write.advance_watermark(&dataset, &scope_key, value, run_id)?;
            }
        } else {
            // Partial and cancelled runs are failures for the dataset, not
            // successes: the shard set is incomplete, so `status` must stop
            // reading `success` and the attempt must be counted.
            let message = error_for_run
                .clone()
                .unwrap_or_else(|| "run finished without a clean shard set".to_owned());
            store_write.mark_dataset_failed(&dataset, &scope_key, run_id, &message)?;
        }
        Ok(())
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;

    // News arrives unlabelled; classifying it here is what makes the category
    // tree usable without anyone remembering to press a button. Incremental by
    // construction — the pass only touches rows with no category.
    if status == RunStatus::Success && is_news_dataset(&task.dataset) {
        classify_after_collect(&store, &task.dataset).await;
    }

    Ok(RunReport {
        run_id,
        task_id: task.id,
        status: status.as_str().to_owned(),
        shards: shard_total,
        succeeded: success,
        failed,
        cancelled,
        rows,
        typed_rows,
        bytes,
        retries,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        error,
    })
}

/// Adapter from the generic gateway boundary to the news page loop.
struct NewsRpcAdapter<'a, R: Rpc> {
    inner: &'a R,
}

impl<R: Rpc> NewsRpc for NewsRpcAdapter<'_, R> {
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.inner.call(method, params).await
    }
}

/// Executes one news scope through the page/dedup/watermark loop.
#[allow(clippy::too_many_arguments)]
async fn execute_news_run<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    resume_from: Option<i64>,
    scope: NewsScope,
) -> Result<RunReport, CollectError> {
    let started = Instant::now();
    let scope_key = scope.scope_key();
    let dataset = scope.dataset().to_owned();
    let is_telegraph = matches!(scope, NewsScope::ClsTelegraph { .. } | NewsScope::SinaLive);

    let settings_store = Arc::clone(&store);
    let (body_enabled, detail_type) = tokio::task::spawn_blocking(move || {
        let enabled = settings_store
            .get_setting("news.body.enabled")?
            .map(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "on" | "yes"
                )
            })
            .unwrap_or(false);
        let detail_type = settings_store
            .get_setting("news.body.detail_type")?
            .unwrap_or_default();
        Ok::<_, StoreError>((enabled, detail_type))
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;

    let mut start_page = task
        .params
        .get("start_page")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    let mut start_cursor = None;
    if let Some(previous) = resume_from {
        let checkpoint_store = Arc::clone(&store);
        let key = scope_key.clone();
        let checkpoints =
            tokio::task::spawn_blocking(move || checkpoint_store.list_checkpoints(previous))
                .await
                .map_err(|error| StoreError::Invalid(error.to_string()))??;
        if let Some(checkpoint) = checkpoints
            .into_iter()
            .find(|point| point.shard_key == key && point.status != "success")
        {
            if let Some(page) = checkpoint.cursor.get("page").and_then(Value::as_i64) {
                start_page = page + 1;
            }
            start_cursor = checkpoint
                .cursor
                .get("last_time")
                .or_else(|| checkpoint.cursor.get("cursor"))
                .and_then(Value::as_i64)
                .filter(|value| *value > 0);
        }
    }

    let body = (!is_telegraph && body_enabled)
        .then_some(NewsBodyOptions {
            detail_type: detail_type.clone(),
        })
        .filter(|body| !body.detail_type.trim().is_empty());
    let body_unknown = !is_telegraph && body_enabled && body.is_none();
    let raw_page_size = task
        .params
        .get("page_size")
        .and_then(Value::as_i64)
        .unwrap_or(50);
    let page_size = if is_telegraph {
        raw_page_size.clamp(1, 50)
    } else {
        raw_page_size.clamp(1, 200)
    };

    let options = NewsRunOptions {
        page_size,
        max_pages: task.max_pages.unwrap_or(20).clamp(1, 1000),
        start_page,
        start_cursor,
        watermark: None,
        run_id: Some(run_id),
        advance_watermark: true,
        save_checkpoints: true,
        cancel: Some(Arc::clone(&cancel)),
        pause: Some(Arc::clone(&pause)),
        body,
    };

    let adapter = NewsRpcAdapter { inner: &rpc };
    let report = match collect_news_scope(store.as_ref(), &adapter, &scope, &options).await {
        Ok(report) => report,
        Err(error) => {
            let message = error.to_string();
            finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
            record_dataset_failure(&store, &task, run_id, &message).await;
            return Err(CollectError::News(message));
        }
    };

    let status = match report.stop_reason {
        StopReason::Cancelled => RunStatus::Cancelled,
        StopReason::Paused => RunStatus::Paused,
        _ => RunStatus::Success,
    };
    let rows = i64::try_from(report.items).unwrap_or(i64::MAX);
    let error = match status {
        RunStatus::Cancelled => Some("cancelled before the news feed finished".to_owned()),
        RunStatus::Paused => Some("paused between news pages; resume to continue".to_owned()),
        _ => None,
    };
    let store_write = Arc::clone(&store);
    let dataset_write = dataset.clone();
    let key_write = scope_key.clone();
    let error_write = error.clone();
    tokio::task::spawn_blocking(move || -> Result<(), StoreError> {
        store_write.finish_run(run_id, status, rows, 0, error_write.as_deref(), None)?;
        match status {
            RunStatus::Success => {
                store_write.mark_dataset_success(&dataset_write, &key_write, run_id, rows)?
            }
            RunStatus::Paused => {
                store_write.mark_dataset_paused(&dataset_write, &key_write, run_id)?
            }
            _ => store_write.mark_dataset_failed(
                &dataset_write,
                &key_write,
                run_id,
                error_write.as_deref().unwrap_or("news run did not finish"),
            )?,
        }
        Ok(())
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;

    let audit_store = Arc::clone(&store);
    let target = format!("dataset:{dataset}");
    let detail = json!({
        "scope_key": scope_key,
        "pages": report.pages,
        "items": report.items,
        "inserted": report.inserted,
        "refreshed": report.refreshed,
        "skipped": report.skipped,
        "bodies": report.bodies,
        "body_changes": report.body_changes,
        "body_failures": report.body_failures,
        "stop_reason": format!("{:?}", report.stop_reason),
        "watermark_after": report.watermark_after,
    });
    let _ = tokio::task::spawn_blocking(move || {
        audit_store.append_audit("system", "news.collect", &target, &detail, None)
    })
    .await;
    if body_unknown {
        let audit_store = Arc::clone(&store);
        let target = format!("dataset:{dataset}");
        let _ = tokio::task::spawn_blocking(move || {
            audit_store.append_audit(
                "system",
                "news.body_unknown",
                &target,
                &json!({
                    "reason": "news.body.enabled is on but news.body.detail_type is empty",
                }),
                None,
            )
        })
        .await;
    }
    if status == RunStatus::Success {
        classify_after_collect(&store, &dataset).await;
    }

    Ok(RunReport {
        run_id,
        task_id: task.id,
        status: status.as_str().to_owned(),
        shards: 1,
        succeeded: 1,
        failed: 0,
        cancelled: status == RunStatus::Cancelled,
        rows,
        typed_rows: i64::try_from(report.inserted).unwrap_or(i64::MAX),
        bytes: 0,
        retries: 0,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        error,
    })
}

/// Datasets whose rows the classifier can label.
fn is_news_dataset(dataset: &str) -> bool {
    dataset.starts_with("news")
}

/// Runs one bounded classification pass after a successful news collection.
///
/// Best effort by design: the collection already succeeded, and a classifier
/// problem must not turn that into a failed run. Failures are audited instead
/// of swallowed, because "the categories stopped updating" is otherwise
/// indistinguishable from "no news arrived".
async fn classify_after_collect(store: &Arc<Store>, dataset: &str) {
    let store_settings = Arc::clone(store);
    let limit = tokio::task::spawn_blocking(move || -> Option<i64> {
        let flag = store_settings
            .get_setting("news.classify.after_collect")
            .ok()
            .flatten();
        if matches!(flag.as_deref().map(str::trim), Some("0" | "false" | "off")) {
            return None;
        }
        Some(
            store_settings
                .get_setting("news.classify.batch")
                .ok()
                .flatten()
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(2_000)
                .clamp(1, 20_000),
        )
    })
    .await
    .ok()
    .flatten();
    let Some(limit) = limit else {
        return;
    };

    let store_pass = Arc::clone(store);
    let outcome = tokio::task::spawn_blocking(move || {
        crate::classify::classify_pending(&store_pass, limit, false)
    })
    .await;
    let (action, detail) = match outcome {
        Ok(Ok(summary)) => {
            // Nothing to say when there was nothing to do: an idle pass would
            // otherwise write one audit row per collection run, all identical.
            if summary.classified == 0 {
                return;
            }
            (
                "news.classify.auto",
                json!({
                    "classified": summary.classified,
                    "fallback": summary.fallback,
                    "remaining": summary.remaining,
                    "rules": summary.rules,
                    "invalid_rules": summary.invalid_rules.len(),
                }),
            )
        }
        Ok(Err(error)) => (
            "news.classify.auto_failed",
            json!({ "error": error.to_string() }),
        ),
        Err(error) => (
            "news.classify.auto_failed",
            json!({ "error": error.to_string() }),
        ),
    };
    let store_audit = Arc::clone(store);
    let target = format!("dataset:{dataset}");
    let _ = tokio::task::spawn_blocking(move || {
        store_audit.append_audit("system", action, &target, &detail, None)
    })
    .await;
}

/// Explicit paging declaration carried in `params.page`.
///
/// ```json
/// {"page": {"param": "start", "size_param": "count", "size": 800, "start": 0}}
/// ```
///
/// Paging only activates when `max_pages > 1`: the runner never guesses a
/// method's cursor parameter, so a task without this block stays single-page.
struct PagePlan {
    param: String,
    size_param: Option<String>,
    size: i64,
    start: i64,
    max_pages: i64,
}

fn page_plan(task: &CollectionTask) -> Option<PagePlan> {
    let config = task.params.get("page")?;
    let param = config
        .get("param")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())?
        .to_owned();
    let size = config
        .get("size")
        .and_then(Value::as_i64)
        .filter(|value| *value > 0)
        .unwrap_or(800);
    let size_param = config
        .get("size_param")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let start = config.get("start").and_then(Value::as_i64).unwrap_or(0);
    let max_pages = task.max_pages.unwrap_or(1).max(1);
    if max_pages <= 1 {
        return None;
    }
    Some(PagePlan {
        param,
        size_param,
        size,
        start,
        max_pages,
    })
}

/// Task params minus the console-only `page` and `window` blocks.
fn gateway_params(params: &Value) -> Value {
    let mut params = params.clone();
    if let Some(map) = params.as_object_mut() {
        map.remove("page");
        map.remove("window");
    }
    params
}

/// A historical request names its date; without one the payload belongs to the
/// current Shanghai trading day.
fn requested_trade_date(params: &Value) -> Option<String> {
    ["trading_date", "trade_date", "date"]
        .iter()
        .find_map(|key| {
            params
                .get(*key)
                .and_then(Value::as_str)
                .filter(|value| value.len() >= 10)
                .map(|value| value[..10].to_owned())
        })
}

/// Declares how a dataset turns its watermark into request parameters.
///
/// Kept explicit instead of guessing every method's cursor names: a task can
/// provide `params.window`, and a few common shapes infer a sensible default.
/// An unrecognised shape gets no injection rather than a wrong one.
#[derive(Debug, Clone)]
struct WindowConfig {
    start_param: Option<String>,
    end_param: Option<String>,
    anchor_param: Option<String>,
    /// Literal end value, or `today` (default) for the current Shanghai date.
    end_value: String,
}

fn window_config(task: &CollectionTask) -> Option<WindowConfig> {
    if let Some(config) = task.params.get("window").and_then(Value::as_object) {
        let string = |key: &str| {
            config
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let start_param = string("start_param");
        let anchor_param = string("anchor_param");
        if start_param.is_none() && anchor_param.is_none() {
            return None;
        }
        return Some(WindowConfig {
            start_param,
            end_param: string("end_param"),
            anchor_param,
            end_value: string("end").unwrap_or_else(|| "today".to_owned()),
        });
    }

    // Inferred shapes: the task already names the parameter, or the method
    // family has one canonical shape.
    if task.params.get("start_date").is_some() || task.params.get("end_date").is_some() {
        return Some(WindowConfig {
            start_param: Some("start_date".to_owned()),
            end_param: Some("end_date".to_owned()),
            anchor_param: None,
            end_value: "today".to_owned(),
        });
    }
    if task.params.get("anchor_date").is_some() || task.method.starts_with("bars.") {
        return Some(WindowConfig {
            start_param: None,
            end_param: None,
            anchor_param: Some("anchor_date".to_owned()),
            end_value: "today".to_owned(),
        });
    }
    let dated = task.dataset.starts_with("news")
        || task.method.starts_with("f10.")
        || task.method.contains("money_flow");
    if dated {
        return Some(WindowConfig {
            start_param: Some("start_date".to_owned()),
            end_param: Some("end_date".to_owned()),
            anchor_param: None,
            end_value: "today".to_owned(),
        });
    }
    None
}

/// True when the task already pins a fixed-adjustment mode, which is the only
/// mode that accepts `anchor_date`.
fn fixed_adjust(params: &Value) -> bool {
    matches!(
        params
            .get("adjust")
            .and_then(Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Some("fixed_qfq" | "fixed_front" | "fixed_hfq" | "fixed_back")
    )
}

/// `YYYY-MM-DD` shifted by whole days; `None` when the text is not a date.
fn shift_date(value: &str, days: i64) -> Option<String> {
    let date = value.trim().get(..10)?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (year, month, day) = civil_from_days(days_from_civil(year, month, day) + days);
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Resolves the request window for this run.
///
/// `full` and `refresh` never inject a window. `incremental` starts at
/// `watermark - overlap_days`; `backfill` must already carry its explicit range
/// and fails loudly when it does not. Explicit task parameters always win.
async fn resolve_window(
    store: &Arc<Store>,
    task: &CollectionTask,
) -> Result<Option<Vec<(String, Value)>>, CollectError> {
    if matches!(task.mode, CollectionMode::Full | CollectionMode::Refresh) {
        return Ok(None);
    }
    let config = window_config(task);
    if task.mode == CollectionMode::Backfill {
        let Some(config) = config else {
            return Err(CollectError::InvalidWindow {
                task_id: task.id,
                detail: "backfill requires an explicit start_date/anchor_date or params.window; \
                         use mode=full to run the template as-is"
                    .to_owned(),
            });
        };
        let has = |param: &Option<String>| {
            param
                .as_ref()
                .is_some_and(|name| task.params.get(name).is_some())
        };
        let explicit_start = has(&config.start_param);
        let explicit_anchor = has(&config.anchor_param);
        let missing = [
            config.start_param.as_ref().filter(|_| !explicit_start),
            config.anchor_param.as_ref().filter(|_| !explicit_anchor),
        ]
        .into_iter()
        .flatten()
        .map(|name| name.as_str())
        .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(CollectError::InvalidWindow {
                task_id: task.id,
                detail: format!(
                    "backfill requires explicit {}; add it to params or use mode=full",
                    missing.join("/")
                ),
            });
        }
        if explicit_anchor && !fixed_adjust(&task.params) {
            return Err(CollectError::InvalidWindow {
                task_id: task.id,
                detail: "anchor_date requires adjust=fixed_qfq or fixed_hfq".to_owned(),
            });
        }
        return Ok(None);
    }
    let Some(config) = config else {
        return Ok(None);
    };
    // Anchor-based windows only exist for fixed-adjustment K-line queries; the
    // gateway rejects `anchor_date` together with adjust=none. Switching the
    // adjustment mode behind the operator's back would change the prices they
    // store, so run the template unchanged instead.
    if config.anchor_param.as_deref() == Some("anchor_date") && !fixed_adjust(&task.params) {
        return Ok(None);
    }
    let has = |param: &Option<String>| {
        param
            .as_ref()
            .is_some_and(|name| task.params.get(name).is_some())
    };
    let explicit_start = has(&config.start_param);
    let explicit_end = has(&config.end_param);
    let explicit_anchor = has(&config.anchor_param);

    // Incremental: an explicit bound is the operator's decision, not ours.
    if explicit_start || explicit_anchor {
        return Ok(None);
    }
    let store = Arc::clone(store);
    let dataset = task.dataset.clone();
    let scope_key = format!("port:{}", task.port);
    let state = tokio::task::spawn_blocking(move || store.get_dataset_state(&dataset, &scope_key))
        .await
        .map_err(|error| StoreError::Invalid(error.to_string()))??;
    let Some(watermark) = state.and_then(|state| state.watermark) else {
        // First incremental run: behave like the template, then record a
        // watermark from the rows that arrive.
        return Ok(None);
    };
    let today = shanghai_date_at(now_epoch());
    let end_value = if config.end_value == "today" {
        today.clone()
    } else {
        config.end_value.clone()
    };
    let mut inserts = Vec::new();
    if let Some(param) = config.start_param {
        let start = shift_date(&watermark, -task.overlap_days).ok_or_else(|| {
            CollectError::InvalidWindow {
                task_id: task.id,
                detail: format!(
                    "watermark {watermark:?} is not a date; set params.window or watermark_type"
                ),
            }
        })?;
        inserts.push((param, Value::String(start)));
    }
    if let Some(param) = config.end_param {
        if !explicit_end {
            inserts.push((param, Value::String(end_value.clone())));
        }
    }
    if let Some(param) = config.anchor_param {
        inserts.push((param, Value::String(end_value)));
    }
    Ok((!inserts.is_empty()).then_some(inserts))
}

async fn load_resume_skip(
    store: &Arc<Store>,
    resume_from: Option<i64>,
) -> Result<HashSet<String>, CollectError> {
    let Some(run_id) = resume_from else {
        return Ok(HashSet::new());
    };
    let store = Arc::clone(store);
    let checkpoints = tokio::task::spawn_blocking(move || store.list_checkpoints(run_id))
        .await
        .map_err(|error| StoreError::Invalid(error.to_string()))??;
    Ok(checkpoints
        .into_iter()
        .filter(|point| point.status == "success")
        .map(|point| point.shard_key)
        .collect())
}

async fn run_shard<R: Rpc>(
    store: &Arc<Store>,
    rpc: &R,
    task: &CollectionTask,
    run_id: i64,
    shard_key: &str,
    params: Value,
    limits: ShardLimits<'_>,
) -> Result<ShardOutcome, String> {
    let plan = page_plan(task);
    let pages = plan.as_ref().map(|plan| plan.max_pages).unwrap_or(1);
    let base = gateway_params(&params);
    let mut total = ShardOutcome {
        rows: 0,
        typed_rows: 0,
        watermark: None,
        bytes: 0,
        retries: 0,
        typed_skipped: None,
    };

    for page in 0..pages {
        let mut page_params = base.clone();
        if let Some(plan) = plan.as_ref() {
            if let Some(map) = page_params.as_object_mut() {
                let offset = plan.start + page * plan.size;
                map.insert(plan.param.clone(), json!(offset));
                if let Some(size_param) = plan.size_param.as_ref() {
                    map.insert(size_param.clone(), json!(plan.size));
                }
            }
        }
        let key = if pages > 1 {
            format!("{shard_key}#{}", page + 1)
        } else {
            shard_key.to_owned()
        };
        // Resume skips work that a previous run already committed. Checkpoint
        // keys are page-level, so a half-finished shard only redoes the failed
        // and later pages.
        if limits.skip.contains(&key) {
            continue;
        }
        let (value, retries) =
            call_with_retry(store, rpc, task, run_id, &key, &page_params).await?;
        let outcome = persist(store, task, run_id, &key, &page_params, &value).await?;
        total.rows += outcome.rows;
        total.typed_rows += outcome.typed_rows;
        total.bytes += outcome.bytes;
        total.retries += retries + outcome.retries;
        if total.typed_skipped.is_none() {
            total.typed_skipped = outcome.typed_skipped;
        }
        if let Some(value) = outcome.watermark {
            if total
                .watermark
                .as_deref()
                .is_none_or(|current| value.as_str() > current)
            {
                total.watermark = Some(value);
            }
        }
        if limits.remaining.is_some_and(|limit| total.rows >= limit) {
            break;
        }
        if let Some(plan) = plan.as_ref() {
            // A short page means the cursor ran out; stop instead of asking for
            // empty pages until max_pages.
            if outcome.rows < plan.size {
                break;
            }
        }
    }
    Ok(total)
}

/// One gateway call with timeout and bounded retries; failures land in the
/// checkpoint so a resume can see which shard page broke.
async fn call_with_retry<R: Rpc>(
    store: &Arc<Store>,
    rpc: &R,
    task: &CollectionTask,
    run_id: i64,
    shard_key: &str,
    params: &Value,
) -> Result<(Value, u32), String> {
    let timeout = Duration::from_millis(u64::try_from(task.timeout_ms.max(1)).unwrap_or(8000));
    let attempts = u32::try_from(task.retry.max(0))
        .unwrap_or(0)
        .saturating_add(1);
    let mut last_error = String::new();

    for attempt in 0..attempts {
        let call = rpc.call(&task.method, params.clone());
        match tokio::time::timeout(timeout, call).await {
            Ok(Ok(value)) => return Ok((value, attempt)),
            Ok(Err(message)) => last_error = message,
            Err(_) => last_error = format!("timed out after {} ms", timeout.as_millis()),
        }
        if attempt + 1 < attempts {
            tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt + 1))).await;
        }
    }

    let store = Arc::clone(store);
    let shard_key = shard_key.to_owned();
    let message = last_error.clone();
    let _ = tokio::task::spawn_blocking(move || {
        store.save_checkpoint(
            run_id,
            &shard_key,
            &json!({ "error": message }),
            "failed",
            0,
        )
    })
    .await;
    Err(last_error)
}

async fn persist(
    store: &Arc<Store>,
    task: &CollectionTask,
    run_id: i64,
    shard_key: &str,
    params: &Value,
    value: &Value,
) -> Result<ShardOutcome, String> {
    let rows = count_rows(value);
    let bytes = serde_json::to_vec(value)
        .map_err(|error| error.to_string())?
        .len() as i64;
    let params_hash = hash_params(params);
    // Series methods bind `code` (string or array); batch methods such as
    // `quotes.get_snapshots` bind `codes`. The payload row records whichever the
    // task actually sent, falling back to the shard key without its `key:` prefix.
    let code = ["code", "codes"]
        .into_iter()
        .find_map(|key| match params.get(key)? {
            Value::String(single) => Some(single.clone()),
            Value::Array(list) => list.first()?.as_str().map(str::to_owned),
            _ => None,
        })
        .unwrap_or_else(|| shard_key.rsplit(':').next().unwrap_or(shard_key).to_owned());
    let trade_date = requested_trade_date(params).unwrap_or_else(shanghai_date);

    let store = Arc::clone(store);
    let dataset = task.dataset.clone();
    let port = task.port;
    let payload = value.clone();
    let shard = shard_key.to_owned();
    let hash = params_hash.clone();
    let call_params = params.clone();
    let typed_date = trade_date.clone();
    let typed = tokio::task::spawn_blocking(move || -> Result<TypedOutcome, StoreError> {
        // Raw payload, typed projection and completion marker are one unit: a
        // shard that half-writes is indistinguishable from one never collected.
        store.write_batch(|batch| {
            batch.upsert_payload(&NewPayload {
                run_id: Some(run_id),
                port,
                dataset: &dataset,
                code: &code,
                trade_date: &trade_date,
                params_hash: &hash,
                payload: &payload,
            })?;
            let typed = crate::datasets::persist_typed_in(
                batch,
                &dataset,
                &payload,
                &call_params,
                &typed_date,
                run_id,
            )?;
            batch.append_change(
                &dataset,
                &code,
                "upsert",
                &shard,
                &json!({
                    "dataset": dataset,
                    "code": code,
                    "rows": rows,
                    "typed_rows": typed.rows,
                    "kind": typed.kind,
                }),
            )?;
            batch.save_checkpoint(
                run_id,
                &shard,
                &json!({
                    "params_hash": hash,
                    "rows": rows,
                    "typed_rows": typed.rows,
                    "bytes": bytes,
                }),
                "success",
                rows,
            )?;
            Ok(typed)
        })
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;

    Ok(ShardOutcome {
        rows,
        typed_rows: typed.rows,
        watermark: typed.watermark,
        bytes,
        retries: 0,
        typed_skipped: typed.skipped,
    })
}

async fn finish(
    store: &Arc<Store>,
    run_id: i64,
    status: RunStatus,
    rows: i64,
    bytes: i64,
    error: Option<&str>,
) -> Result<(), CollectError> {
    let store = Arc::clone(store);
    let error = error.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        store.finish_run(run_id, status, rows, bytes, error.as_deref(), None)
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;
    Ok(())
}

/// Records a failed attempt against the dataset state.
///
/// Deliberately best-effort: the run row already carries the error, and a state
/// write that fails must not replace the collection error that caused it. The
/// cost of a lost state write is a stale status until the next run; the cost of
/// propagating it here is reporting the wrong failure to the caller.
async fn record_dataset_failure(
    store: &Arc<Store>,
    task: &CollectionTask,
    run_id: i64,
    error: &str,
) {
    let store = Arc::clone(store);
    let dataset = task.dataset.clone();
    let scope_key = format!("port:{}", task.port);
    let error = error.to_owned();
    let _ = tokio::task::spawn_blocking(move || {
        store.mark_dataset_failed(&dataset, &scope_key, run_id, &error)
    })
    .await;
}

/// Loads a task, opens a run and executes it in one call (CLI and tests).
pub async fn run_task<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    task_id: i64,
    options: RunOptions,
) -> Result<RunReport, CollectError> {
    let task = {
        let store = Arc::clone(&store);
        tokio::task::spawn_blocking(move || store.get_task(task_id))
            .await
            .map_err(|error| StoreError::Invalid(error.to_string()))??
    };
    let task = task.ok_or(CollectError::TaskNotFound(task_id))?;
    if !task.enabled {
        return Err(CollectError::TaskDisabled { task_id });
    }
    let run_id = start_run(&store, &task, &options).await?;
    execute_run(store, rpc, task, run_id).await
}

fn hash_params(params: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(params).unwrap_or_default());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Current Shanghai date (`YYYY-MM-DD`), used as the payload partition key.
fn shanghai_date() -> String {
    shanghai_date_at(now_epoch())
}

fn now_iso() -> String {
    format_iso_utc(now_epoch())
}

#[allow(clippy::too_many_arguments)]
async fn finish_cninfo_run(
    store: &Arc<Store>,
    task_id: i64,
    run_id: i64,
    dataset: &str,
    scope_key: &str,
    pages: u32,
    fetched: usize,
    inserted: usize,
    updated: usize,
    unchanged: usize,
    status: RunStatus,
    last_error: Option<String>,
    started: Instant,
) -> Result<RunReport, CollectError> {
    let rows = i64::try_from(fetched).unwrap_or(i64::MAX);
    finish(store, run_id, status, rows, 0, last_error.as_deref()).await?;
    let store_write = Arc::clone(store);
    let dataset_write = dataset.to_owned();
    let key_write = scope_key.to_owned();
    let error_write = last_error.clone();
    tokio::task::spawn_blocking(move || -> Result<(), StoreError> {
        match status {
            RunStatus::Success => {
                store_write.mark_dataset_success(&dataset_write, &key_write, run_id, rows)?
            }
            RunStatus::Paused => {
                store_write.mark_dataset_paused(&dataset_write, &key_write, run_id)?
            }
            _ => store_write.mark_dataset_failed(
                &dataset_write,
                &key_write,
                run_id,
                error_write
                    .as_deref()
                    .unwrap_or("CNINFO run did not finish"),
            )?,
        }
        Ok(())
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;
    let audit_store = Arc::clone(store);
    let target = format!("dataset:{dataset}");
    let detail = json!({
        "scope_key": scope_key,
        "pages": pages,
        "items": fetched,
        "inserted": inserted,
        "updated": updated,
        "unchanged": unchanged,
        "status": status.as_str(),
        "error": last_error,
    });
    let _ = tokio::task::spawn_blocking(move || {
        audit_store.append_audit("system", "cninfo.collect", &target, &detail, None)
    })
    .await;
    let failed = usize::from(status == RunStatus::Failed);
    Ok(RunReport {
        run_id,
        task_id,
        status: status.as_str().to_owned(),
        shards: 1,
        succeeded: usize::from(status != RunStatus::Failed),
        failed,
        cancelled: status == RunStatus::Cancelled,
        rows,
        typed_rows: i64::try_from(inserted.saturating_add(updated)).unwrap_or(i64::MAX),
        bytes: 0,
        retries: 0,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        error: last_error,
    })
}

#[allow(clippy::too_many_arguments)]
async fn execute_cninfo_irm_run(
    store: Arc<Store>,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    client: etdx::cninfo::CninfoClient,
    company: etdx_store::CninfoCompanyRow,
    started: Instant,
) -> Result<RunReport, CollectError> {
    use etdx::cninfo::CninfoIrmQuestionQuery;

    let code = company.code.clone();
    let scope_key = format!("cninfo:code:{code}");
    let dataset = "cninfo.irm".to_owned();
    let from = task.params.get("from").and_then(Value::as_str);
    let to = task.params.get("to").and_then(Value::as_str);
    let keyword = task
        .params
        .get("keyword")
        .or_else(|| task.params.get("q"))
        .and_then(Value::as_str);
    let page_size = task
        .params
        .get("page_size")
        .and_then(Value::as_i64)
        .unwrap_or(30)
        .clamp(1, 30) as u32;
    let max_pages = task
        .params
        .get("max_pages")
        .and_then(Value::as_i64)
        .or(task.max_pages)
        .unwrap_or(5)
        .clamp(1, 20) as u32;
    let mut pages = 0_u32;
    let mut fetched = 0_usize;
    let mut inserted = 0_usize;
    let mut updated = 0_usize;
    let mut unchanged = 0_usize;
    let mut status = RunStatus::Success;
    let mut last_error: Option<String> = None;
    for page in 1..=max_pages {
        if cancel.load(Ordering::Relaxed) {
            status = RunStatus::Cancelled;
            last_error = Some("cancelled before the CNINFO IRM feed finished".to_owned());
            break;
        }
        if pause.load(Ordering::Relaxed) {
            status = RunStatus::Paused;
            last_error = Some("paused between CNINFO IRM pages; resume to continue".to_owned());
            break;
        }
        let mut query = CninfoIrmQuestionQuery::new(company.code.clone(), company.org_id.clone())
            .with_page(page)
            .with_page_size(page_size);
        if let Some(from) = from.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_date_from(from);
        }
        if let Some(to) = to.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_date_to(to);
        }
        if let Some(keyword) = keyword.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_keyword(keyword);
        }
        let query_client = client.clone();
        let result = tokio::task::spawn_blocking(move || {
            query_client.query_irm_questions(&query, &etdx::OperationOptions::default())
        })
        .await;
        let mut result = match result {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
            Err(error) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
        };
        result
            .items
            .retain(|item| crate::api_cninfo::date_within(&item.asked_at, from, to));
        pages += 1;
        fetched += result.items.len();
        let rows: Vec<etdx_store::CninfoIrmQuestionRow> = result
            .items
            .iter()
            .map(|item| {
                let mut row = crate::api_cninfo::irm_row_from_client(item);
                row.run_id = Some(run_id);
                row
            })
            .collect();
        let store_write = Arc::clone(&store);
        let stats = match tokio::task::spawn_blocking(move || {
            store_write.upsert_cninfo_irm_questions(&rows)
        })
        .await
        {
            Ok(Ok(stats)) => stats,
            Ok(Err(error)) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
            Err(error) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
        };
        inserted += stats.inserted;
        updated += stats.updated;
        unchanged += stats.unchanged;
        if !result.has_more || result.items.is_empty() {
            break;
        }
    }
    finish_cninfo_run(
        &store, task.id, run_id, &dataset, &scope_key, pages, fetched, inserted, updated,
        unchanged, status, last_error, started,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_cninfo_profile_run(
    store: Arc<Store>,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    client: etdx::cninfo::CninfoClient,
    company: etdx_store::CninfoCompanyRow,
    started: Instant,
) -> Result<RunReport, CollectError> {
    let scope_key = format!("cninfo:code:{}", company.code);
    let dataset = "cninfo.profile".to_owned();
    let mut status = RunStatus::Success;
    let mut last_error: Option<String> = None;
    let mut fetched = 0_usize;
    let mut inserted = 0_usize;
    let updated = 0_usize;
    if cancel.load(Ordering::Relaxed) {
        status = RunStatus::Cancelled;
        last_error = Some("cancelled before CNINFO company profile fetch".to_owned());
    } else if pause.load(Ordering::Relaxed) {
        status = RunStatus::Paused;
        last_error = Some("paused before CNINFO company profile fetch".to_owned());
    } else {
        let profile_client = client.clone();
        let profile_code = company.code.clone();
        let org_id = company.org_id.clone();
        let result = tokio::task::spawn_blocking(move || {
            profile_client.fetch_company_profile(
                &profile_code,
                &org_id,
                &etdx::OperationOptions::default(),
            )
        })
        .await;
        match result {
            Ok(Ok(profile)) => {
                let row = crate::api_cninfo::profile_row_from_client(&profile);
                let store_write = Arc::clone(&store);
                match tokio::task::spawn_blocking(move || {
                    store_write.upsert_cninfo_company_profile(&row)
                })
                .await
                {
                    Ok(Ok(())) => {
                        fetched = 1;
                        inserted = 1;
                    }
                    Ok(Err(error)) => {
                        status = RunStatus::Failed;
                        last_error = Some(error.to_string());
                    }
                    Err(error) => {
                        status = RunStatus::Failed;
                        last_error = Some(error.to_string());
                    }
                }
            }
            Ok(Err(error)) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
            }
            Err(error) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
            }
        }
    }
    finish_cninfo_run(
        &store, task.id, run_id, &dataset, &scope_key, 1, fetched, inserted, updated, 0, status,
        last_error, started,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_cninfo_datacenter_run(
    store: Arc<Store>,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    client: etdx::cninfo::CninfoClient,
    company: etdx_store::CninfoCompanyRow,
    started: Instant,
) -> Result<RunReport, CollectError> {
    use etdx::cninfo::CninfoDataCenterDataset;

    let scope_key = format!("cninfo:code:{}", company.code);
    let dataset = "cninfo.datacenter".to_owned();
    let dataset_key = task
        .params
        .get("datacenter_dataset")
        .and_then(Value::as_str)
        .unwrap_or("company_info");
    let Some(remote_dataset) = CninfoDataCenterDataset::from_key(dataset_key) else {
        let message = format!("unknown CNINFO data-center dataset {dataset_key}");
        finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
        return Err(CollectError::Cninfo(message));
    };
    let mut status = RunStatus::Success;
    let mut last_error: Option<String> = None;
    let mut fetched = 0_usize;
    let mut inserted = 0_usize;
    if cancel.load(Ordering::Relaxed) {
        status = RunStatus::Cancelled;
        last_error = Some("cancelled before CNINFO data-center fetch".to_owned());
    } else if pause.load(Ordering::Relaxed) {
        status = RunStatus::Paused;
        last_error = Some("paused before CNINFO data-center fetch".to_owned());
    } else {
        let data_client = client.clone();
        let code = company.code.clone();
        let result = tokio::task::spawn_blocking(move || {
            data_client.fetch_data_center(&code, remote_dataset, &etdx::OperationOptions::default())
        })
        .await;
        match result {
            Ok(Ok(page)) => {
                let rows = crate::api_cninfo::data_center_rows_from_records(
                    &company.code,
                    remote_dataset,
                    &page.records,
                );
                let count = rows.len();
                let store_write = Arc::clone(&store);
                let save_code = company.code.clone();
                match tokio::task::spawn_blocking(move || {
                    store_write.replace_cninfo_datacenter_records(
                        &save_code,
                        remote_dataset.key(),
                        &rows,
                    )
                })
                .await
                {
                    Ok(Ok(saved)) => {
                        fetched = count;
                        inserted = saved;
                    }
                    Ok(Err(error)) => {
                        status = RunStatus::Failed;
                        last_error = Some(error.to_string());
                    }
                    Err(error) => {
                        status = RunStatus::Failed;
                        last_error = Some(error.to_string());
                    }
                }
            }
            Ok(Err(error)) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
            }
            Err(error) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
            }
        }
    }
    finish_cninfo_run(
        &store, task.id, run_id, &dataset, &scope_key, 1, fetched, inserted, 0, 0, status,
        last_error, started,
    )
    .await
}

// ===========================================================================
// Sector Center collection
// ===========================================================================

/// Structured async boundary used by Sector Center collection.
///
/// Production implements this for `GatewayHandle`; tests implement it with a
/// deterministic mock returning structured `RpcError` values. It never converts
/// errors to bare strings, so cooldown/retry classification stays typed.
pub trait SectorRpc: Send + Sync {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, etdx_tools::rpc::RpcError>> + Send + 'a>>;
}

impl SectorRpc for etdx_tools::gateway::GatewayHandle {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, etdx_tools::rpc::RpcError>> + Send + 'a>> {
        let handle = self.clone();
        let method = method.to_owned();
        Box::pin(async move { handle.call(&method, params).await })
    }
}

/// Optional direct clients for adapters whose range endpoints are not in the
/// fixed gateway method list (Eastmoney sector K-line/fund-flow). Public market
/// methods already share the market rate-limiter queue.
#[derive(Clone, Default)]
pub struct SectorDirectClients {
    pub market: Option<etdx::market::MarketClient>,
    pub f10: Option<etdx::f10::F10Client>,
    pub tdx: Option<etdx::TdxClient>,
}

impl SectorDirectClients {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_market(mut self, client: etdx::market::MarketClient) -> Self {
        self.market = Some(client);
        self
    }

    pub fn with_f10(mut self, client: etdx::f10::F10Client) -> Self {
        self.f10 = Some(client);
        self
    }

    pub fn with_tdx(mut self, client: etdx::TdxClient) -> Self {
        self.tdx = Some(client);
        self
    }
}

/// Execution context for `sector.*` tasks and refreshes.
///
/// The same `gate` should also be installed on the production Market/F10
/// clients (`with_request_pacer`) so pagination/retries/redirects share one
/// queue. The F10 history limiter is independent (serial, >=300ms, daily cap).
#[derive(Clone)]
pub struct SectorExecutionContext {
    pub rpc: Arc<dyn SectorRpc>,
    pub gate: Arc<SectorRateGate>,
    pub f10_limiter: Arc<F10HistoryLimiter>,
    pub direct: SectorDirectClients,
    /// Shared CNINFO client owned by the console state. Tasks clone this client
    /// so their limiter, cooldown and diagnostics are the same instance used
    /// by API requests.
    pub cninfo: Option<etdx::cninfo::CninfoClient>,
}

impl SectorExecutionContext {
    pub fn new(rpc: Arc<dyn SectorRpc>, gate: Arc<SectorRateGate>) -> Self {
        Self {
            rpc,
            gate,
            f10_limiter: Arc::new(F10HistoryLimiter::new(
                sector::F10_HISTORY_DEFAULT_DAILY_CALL_LIMIT,
            )),
            direct: SectorDirectClients::default(),
            cninfo: None,
        }
    }

    pub fn with_cninfo(mut self, client: etdx::cninfo::CninfoClient) -> Self {
        self.cninfo = Some(client);
        self
    }

    pub fn with_f10_limiter(mut self, limiter: Arc<F10HistoryLimiter>) -> Self {
        self.f10_limiter = limiter;
        self
    }

    pub fn with_direct(mut self, direct: SectorDirectClients) -> Self {
        self.direct = direct;
        self
    }
}

impl std::fmt::Debug for SectorExecutionContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SectorExecutionContext")
            .field("gate", &self.gate)
            .field("f10_limiter", &self.f10_limiter)
            .field("has_direct_market", &self.direct.market.is_some())
            .field("has_cninfo", &self.cninfo.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
struct SectorCallError {
    message: String,
    status: Option<u16>,
    retryable: bool,
    cooldown: bool,
    retry_after_ms: Option<u64>,
    budget: bool,
}

impl SectorCallError {
    fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
            retryable: false,
            cooldown: false,
            retry_after_ms: None,
            budget: false,
        }
    }

    fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
            retryable: true,
            cooldown: false,
            retry_after_ms: None,
            budget: false,
        }
    }

    fn from_rpc(error: &etdx_tools::rpc::RpcError) -> Self {
        let status = error.status.as_u16();
        let code = Some(status);
        let cooldown = matches!(status, 403 | 429);
        let retryable = status >= 500;
        Self {
            message: error.message().to_owned(),
            status: code,
            retryable,
            cooldown,
            retry_after_ms: None,
            budget: false,
        }
    }

    fn from_pace(error: &PaceError) -> Self {
        let cooldown = error.is_cooldown();
        let budget = error.is_budget_exceeded();
        let daily = error.is_daily_limit();
        Self {
            message: error.to_string(),
            status: cooldown.then_some(429),
            retryable: !cooldown && !budget && !daily,
            cooldown,
            retry_after_ms: error.retry_after_ms().or_else(|| error.remaining_ms()),
            budget,
        }
    }

    fn from_etdx(error: &etdx::Error) -> Self {
        let status = error.http_status();
        let has_context = |key: &str, value: &str| {
            error
                .context()
                .iter()
                .any(|(name, current)| name == key && current == value)
        };
        let budget = has_context("pace_budget_exceeded", "true");
        let daily = has_context("f10_daily_limit", "true");
        let cooldown = matches!(status, Some(403 | 429)) || has_context("pace_cooldown", "true");
        let retryable = !budget
            && !daily
            && !cooldown
            && match status {
                Some(code) => code >= 500,
                None => true,
            };
        Self {
            message: error.message().to_owned(),
            status,
            retryable,
            cooldown,
            retry_after_ms: error.retry_after_ms(),
            budget,
        }
    }
}

/// One task attempt's parsed parameters.
#[derive(Debug, Clone, Default)]
struct SectorTaskParams {
    source: Option<String>,
    sector_ids: Vec<String>,
    codes: Vec<String>,
    date: Option<String>,
    from: Option<String>,
    to: Option<String>,
    arg: Option<String>,
    sector_type: Option<String>,
    zs_type: Option<String>,
}

impl SectorTaskParams {
    fn from_value(value: &Value) -> Self {
        let map = value.as_object();
        let text = |key: &str| {
            map.and_then(|map| map.get(key))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let strings = |key: &str| {
            map.and_then(|map| map.get(key))
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let normalize_date = |raw: Option<String>| {
            raw.and_then(|value| {
                sector::parse_calendar_date(&value).map(|date| date.format("%Y-%m-%d").to_string())
            })
        };
        Self {
            source: text("source"),
            sector_ids: strings("sector_ids"),
            codes: strings("codes")
                .into_iter()
                .filter_map(|raw| sector::normalize_stock_digits(&raw))
                .collect(),
            date: normalize_date(text("date")),
            from: normalize_date(text("from")),
            to: normalize_date(text("to")),
            arg: text("arg"),
            sector_type: text("sector_type"),
            zs_type: text("zs_type"),
        }
    }

    fn in_date_range(&self, date: &str) -> bool {
        if let Some(wanted) = self.date.as_deref() {
            if date != wanted {
                return false;
            }
        }
        if let Some(from) = self.from.as_deref() {
            if date < from {
                return false;
            }
        }
        if let Some(to) = self.to.as_deref() {
            if date > to {
                return false;
            }
        }
        true
    }
}

struct FetchedSector {
    payloads: Vec<Value>,
    parsed: ParsedSectorData,
}

impl FetchedSector {
    fn new(payload: Value, parsed: ParsedSectorData) -> Self {
        Self {
            payloads: vec![payload],
            parsed,
        }
    }

    fn trade_date(&self) -> String {
        self.parsed
            .snapshot_rows
            .iter()
            .map(|row| row.trade_date.as_str())
            .chain(
                self.parsed
                    .flow_rows
                    .iter()
                    .map(|row| row.trade_date.as_str()),
            )
            .max()
            .unwrap_or_default()
            .to_owned()
    }
}

async fn call_sector_rpc(
    rpc: &Arc<dyn SectorRpc>,
    gate: &Arc<SectorRateGate>,
    f10_limiter: Option<&Arc<F10HistoryLimiter>>,
    operation_started: Instant,
    method: &str,
    params: Value,
) -> Result<Value, SectorCallError> {
    let policy = gate.policy().clone();
    if let Err(error) = gate.check_operation_budget(operation_started) {
        return Err(SectorCallError::from_pace(&error));
    }
    let cooldown = gate.cooldown_remaining_ms();
    if cooldown > 0 {
        return Err(SectorCallError {
            message: format!("sector cooldown active; retry in {cooldown}ms"),
            status: Some(429),
            retryable: false,
            cooldown: true,
            retry_after_ms: Some(cooldown),
            budget: false,
        });
    }
    let attempts = policy.max_retries.saturating_add(1);
    let mut last = SectorCallError::permanent(format!("{method} was not attempted"));
    for attempt in 0..attempts {
        if let Err(error) = gate.check_operation_budget(operation_started) {
            return Err(SectorCallError::from_pace(&error));
        }
        let permit = match f10_limiter {
            Some(limiter) => Some(
                limiter
                    .acquire()
                    .map_err(|error| SectorCallError::from_pace(&error))?,
            ),
            None => None,
        };
        let call = rpc.call(method, params.clone());
        let result = tokio::time::timeout(policy.timeout(), call).await;
        let outcome: Result<Value, SectorCallError> = match result {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(SectorCallError::from_rpc(&error)),
            Err(_) => Err(SectorCallError::retryable(format!(
                "{method} timed out after {} ms",
                policy.timeout_ms
            ))),
        };
        if let Some(permit) = permit {
            let pace = match &outcome {
                Ok(_) => PaceOutcome::Success,
                Err(error) => match error.status {
                    Some(429 | 403) => PaceOutcome::RateLimited {
                        retry_after_ms: error.retry_after_ms,
                    },
                    Some(status) if status >= 500 => PaceOutcome::Retryable,
                    Some(status) if (400..500).contains(&status) => PaceOutcome::Permanent,
                    _ => PaceOutcome::Retryable,
                },
            };
            permit.finish(pace);
        }
        match outcome {
            Ok(value) => return Ok(value),
            Err(error) => {
                if error.cooldown {
                    let wait = error
                        .retry_after_ms
                        .map(Duration::from_millis)
                        .unwrap_or_else(|| policy.cooldown());
                    gate.start_cooldown(wait);
                    return Err(error);
                }
                if !error.retryable {
                    if error.status == Some(403) {
                        gate.start_cooldown(policy.cooldown());
                    }
                    return Err(error);
                }
                last = error;
                if attempt + 1 < attempts {
                    gate.record_retry();
                    if let Some(limiter) = f10_limiter {
                        limiter.record_retry();
                    }
                    let backoff = policy
                        .retry_base_delay()
                        .saturating_mul(1_u32.checked_shl(attempt.min(5)).unwrap_or(32));
                    tokio::time::sleep(backoff).await;
                }
            }
        }
    }
    gate.start_cooldown(transient_sector_cooldown(policy.cooldown()));
    Err(last)
}

fn transient_sector_cooldown(configured: Duration) -> Duration {
    configured.min(Duration::from_secs(60))
}

async fn direct_market_call<T, F>(
    gate: Arc<SectorRateGate>,
    client: etdx::market::MarketClient,
    operation_started: Instant,
    call: F,
) -> Result<T, SectorCallError>
where
    T: Send + 'static,
    F: FnOnce(&etdx::market::MarketClient) -> etdx::Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(move || -> Result<T, SectorCallError> {
        gate.check_operation_budget(operation_started)
            .map_err(|error| SectorCallError::from_pace(&error))?;
        let paced = client.has_request_pacer();
        let permit = if paced {
            None
        } else {
            Some(
                gate.acquire(UpstreamSource::Eastmoney)
                    .map_err(|error| SectorCallError::from_pace(&error))?,
            )
        };
        let result = call(&client);
        if let Some(permit) = permit {
            let outcome = match &result {
                Ok(_) => PaceOutcome::Success,
                Err(error) => match error.http_status() {
                    Some(429 | 403) => PaceOutcome::RateLimited {
                        retry_after_ms: error.retry_after_ms(),
                    },
                    Some(status) if status >= 500 => PaceOutcome::Retryable,
                    Some(status) if (400..500).contains(&status) => PaceOutcome::Permanent,
                    _ => PaceOutcome::Retryable,
                },
            };
            permit.finish(outcome);
        }
        result.map_err(|error| SectorCallError::from_etdx(&error))
    })
    .await
    .map_err(|error| SectorCallError::retryable(format!("direct market task failed: {error}")))?
}

fn filter_parsed_by_range(parsed: &mut ParsedSectorData, params: &SectorTaskParams) {
    parsed
        .snapshot_rows
        .retain(|row| params.in_date_range(&row.trade_date));
    parsed
        .flow_rows
        .retain(|row| params.in_date_range(&row.trade_date));
}

#[allow(clippy::too_many_arguments)]
async fn fetch_sector_unit(
    kind: SectorKind,
    sector_id: Option<&str>,
    source: &str,
    params: &SectorTaskParams,
    fallback_name: &str,
    rpc: &Arc<dyn SectorRpc>,
    gate: &Arc<SectorRateGate>,
    f10_limiter: &Arc<F10HistoryLimiter>,
    direct: &SectorDirectClients,
    operation_started: Instant,
) -> Result<FetchedSector, SectorCallError> {
    match kind {
        SectorKind::Catalog => match source {
            "em" => {
                let sector_type = params
                    .sector_type
                    .clone()
                    .unwrap_or_else(|| "industry".to_owned());
                let payload = call_sector_rpc(
                    rpc,
                    gate,
                    None,
                    operation_started,
                    "market.em_sectors",
                    json!({"sector_type": sector_type}),
                )
                .await?;
                let mut parsed = sector::parse_em_sectors(&payload, &sector_type, None);
                filter_parsed_by_range(&mut parsed, params);
                Ok(FetchedSector::new(payload, parsed))
            }
            "kph" => {
                let payload = call_sector_rpc(
                    rpc,
                    gate,
                    None,
                    operation_started,
                    "market.kph_sector_ranking",
                    json!({
                        "date": params.date,
                        "zs_type": params.zs_type.clone().or_else(|| params.sector_type.clone()).unwrap_or_else(|| "industry".to_owned()),
                        "limit": 200,
                    }),
                )
                .await?;
                let mut parsed = sector::parse_kph_sector_ranking(&payload, None);
                filter_parsed_by_range(&mut parsed, params);
                Ok(FetchedSector::new(payload, parsed))
            }
            "tdx" => {
                let mut parsed = ParsedSectorData::default();
                parsed
                    .warnings
                    .push("tdx_source_unavailable:helpers board_catalog is disabled".to_owned());
                parsed.skipped_reason = Some("tdx_source_unavailable".to_owned());
                Ok(FetchedSector::new(Value::Null, parsed))
            }
            other => Err(SectorCallError::permanent(format!(
                "unsupported catalog source: {other}"
            ))),
        },
        SectorKind::Members => {
            let Some(sector_id) = sector_id else {
                return Err(SectorCallError::permanent("members requires sector_id"));
            };
            let (namespace, code) = sector::parse_sector_id(sector_id).ok_or_else(|| {
                SectorCallError::permanent(format!("invalid sector_id: {sector_id}"))
            })?;
            match source {
                "em" => {
                    let payload = call_sector_rpc(
                        rpc,
                        gate,
                        None,
                        operation_started,
                        "market.em_sector_stocks",
                        json!({"sector_code": code}),
                    )
                    .await?;
                    let parsed = sector::parse_em_sector_stocks(&payload, sector_id);
                    Ok(FetchedSector::new(payload, parsed))
                }
                "kph" => {
                    let date = params
                        .date
                        .clone()
                        .or_else(|| shift_date(&shanghai_date(), -1))
                        .unwrap_or_else(shanghai_date);
                    let parsed_date = sector::parse_calendar_date(&date).ok_or_else(|| {
                        SectorCallError::permanent(format!("invalid kph members date: {date}"))
                    })?;
                    if parsed_date >= sector::shanghai_today_date() {
                        return Err(SectorCallError::permanent(
                            "kph_sector_stocks requires a date strictly before Shanghai today",
                        ));
                    }
                    let payload = call_sector_rpc(
                        rpc,
                        gate,
                        None,
                        operation_started,
                        "market.kph_sector_stocks",
                        json!({"plate_id": code, "date": date}),
                    )
                    .await?;
                    let parsed = sector::parse_kph_sector_stocks(&payload, sector_id);
                    Ok(FetchedSector::new(payload, parsed))
                }
                "tdx" => {
                    let mut parsed = ParsedSectorData::default();
                    parsed.warnings.push(format!(
                        "tdx_source_unavailable:helpers board_members is disabled ({namespace})"
                    ));
                    parsed.skipped_reason = Some("tdx_source_unavailable".to_owned());
                    Ok(FetchedSector::new(Value::Null, parsed))
                }
                other => Err(SectorCallError::permanent(format!(
                    "unsupported members source: {other}"
                ))),
            }
        }
        SectorKind::Snapshot => {
            let Some(sector_id) = sector_id else {
                return Err(SectorCallError::permanent("snapshot requires sector_id"));
            };
            let (namespace, code) = sector::parse_sector_id(sector_id).ok_or_else(|| {
                SectorCallError::permanent(format!("invalid sector_id: {sector_id}"))
            })?;
            match source {
                "f10" => {
                    let payload = call_sector_rpc(
                        rpc,
                        gate,
                        Some(f10_limiter),
                        operation_started,
                        "f10.market_report",
                        json!({
                            "code": code,
                            "section": "board_trading",
                            "arg": sector::F10_BOARD_TRADING_ARG,
                            "page": 1,
                            "page_size": 200,
                        }),
                    )
                    .await?;
                    let mut parsed = sector::parse_f10_board_trading(&payload, sector_id);
                    // F10 `board_trading` carries no catalog row; an explicit
                    // sector_id task still upserts a minimal catalog entry so
                    // the sector is discoverable without overwriting names.
                    if parsed.catalog_rows.is_empty() && !parsed.snapshot_rows.is_empty() {
                        parsed.catalog_rows.push(SectorCatalogRecord {
                            sector_id: sector_id.to_owned(),
                            source: namespace.to_owned(),
                            sector_code: code.to_owned(),
                            sector_name: if fallback_name.trim().is_empty() {
                                code.to_owned()
                            } else {
                                fallback_name.trim().to_owned()
                            },
                            category: "board".to_owned(),
                            level: None,
                            parent_id: None,
                            member_count: None,
                            raw_json: None,
                        });
                    }
                    filter_parsed_by_range(&mut parsed, params);
                    Ok(FetchedSector::new(payload, parsed))
                }
                "em" => {
                    if let Some(market) = direct.market.clone() {
                        let code_owned = code.to_owned();
                        let payload = direct_market_call(
                            Arc::clone(gate),
                            market,
                            operation_started,
                            move |client| {
                                client.em_sector_kline(
                                    &code_owned,
                                    1_000,
                                    &OperationOptions::default(),
                                )
                            },
                        )
                        .await?;
                        let mut parsed = sector::parse_em_sector_kline(&payload, sector_id);
                        filter_parsed_by_range(&mut parsed, params);
                        Ok(FetchedSector::new(payload, parsed))
                    } else {
                        let sector_type = params
                            .sector_type
                            .clone()
                            .unwrap_or_else(|| "industry".to_owned());
                        let payload = call_sector_rpc(
                            rpc,
                            gate,
                            None,
                            operation_started,
                            "market.em_sectors",
                            json!({"sector_type": sector_type}),
                        )
                        .await?;
                        let mut parsed =
                            sector::parse_em_sectors(&payload, &sector_type, Some(code));
                        filter_parsed_by_range(&mut parsed, params);
                        Ok(FetchedSector::new(payload, parsed))
                    }
                }
                "kph" => {
                    let payload = call_sector_rpc(
                        rpc,
                        gate,
                        None,
                        operation_started,
                        "market.kph_sector_ranking",
                        json!({
                            "date": params.date,
                            "zs_type": params.zs_type.clone().or_else(|| params.sector_type.clone()).unwrap_or_else(|| "industry".to_owned()),
                            "limit": 200,
                        }),
                    )
                    .await?;
                    let mut parsed = sector::parse_kph_sector_ranking(&payload, Some(code));
                    filter_parsed_by_range(&mut parsed, params);
                    Ok(FetchedSector::new(payload, parsed))
                }
                other => Err(SectorCallError::permanent(format!(
                    "unsupported snapshot source: {other}"
                ))),
            }
        }
        SectorKind::Flow => {
            let Some(sector_id) = sector_id else {
                return Err(SectorCallError::permanent("flow requires sector_id"));
            };
            let (_, code) = sector::parse_sector_id(sector_id).ok_or_else(|| {
                SectorCallError::permanent(format!("invalid sector_id: {sector_id}"))
            })?;
            match source {
                "f10" => {
                    let arg = params
                        .arg
                        .clone()
                        .unwrap_or_else(|| sector::F10_BOARD_FLOW_DEFAULT_ARG.to_owned());
                    let payload = call_sector_rpc(
                        rpc,
                        gate,
                        Some(f10_limiter),
                        operation_started,
                        "f10.market_report",
                        json!({
                            "code": code,
                            "section": "board_flow",
                            "arg": arg,
                            "page": 1,
                            "page_size": 200,
                        }),
                    )
                    .await?;
                    let mut parsed =
                        sector::parse_f10_board_flow(&payload, sector_id, fallback_name);
                    filter_parsed_by_range(&mut parsed, params);
                    Ok(FetchedSector::new(payload, parsed))
                }
                "em" => {
                    if let Some(market) = direct.market.clone() {
                        let code_owned = code.to_owned();
                        let payload = direct_market_call(
                            Arc::clone(gate),
                            market,
                            operation_started,
                            move |client| {
                                client.em_sector_flow(
                                    &code_owned,
                                    240,
                                    &OperationOptions::default(),
                                )
                            },
                        )
                        .await?;
                        let mut parsed = sector::parse_em_sector_flow(&payload, sector_id);
                        filter_parsed_by_range(&mut parsed, params);
                        Ok(FetchedSector::new(payload, parsed))
                    } else {
                        let sector_type = params
                            .sector_type
                            .clone()
                            .unwrap_or_else(|| "industry".to_owned());
                        let payload = call_sector_rpc(
                            rpc,
                            gate,
                            None,
                            operation_started,
                            "market.em_sectors",
                            json!({"sector_type": sector_type}),
                        )
                        .await?;
                        let mut parsed =
                            sector::parse_em_sectors(&payload, &sector_type, Some(code));
                        if !parsed
                            .warnings
                            .iter()
                            .any(|warning| warning == "em_flow_requires_direct_market_client")
                        {
                            parsed
                                .warnings
                                .push("em_flow_requires_direct_market_client".to_owned());
                        }
                        filter_parsed_by_range(&mut parsed, params);
                        Ok(FetchedSector::new(payload, parsed))
                    }
                }
                "kph" => {
                    let payload = call_sector_rpc(
                        rpc,
                        gate,
                        None,
                        operation_started,
                        "market.kph_sector_ranking",
                        json!({
                            "date": params.date,
                            "zs_type": params.zs_type.clone().or_else(|| params.sector_type.clone()).unwrap_or_else(|| "industry".to_owned()),
                            "limit": 200,
                        }),
                    )
                    .await?;
                    let mut parsed = sector::parse_kph_sector_ranking(&payload, Some(code));
                    filter_parsed_by_range(&mut parsed, params);
                    Ok(FetchedSector::new(payload, parsed))
                }
                other => Err(SectorCallError::permanent(format!(
                    "unsupported flow source: {other}"
                ))),
            }
        }
        SectorKind::MemberFlow => Err(SectorCallError::permanent(
            "member_flow is handled as a batch operation",
        )),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct SectorWriteStats {
    catalog: usize,
    members: usize,
    snapshots: usize,
    flows: usize,
    payload_rows: i64,
    bytes: i64,
}

fn catalog_row(
    row: &SectorCatalogRecord,
    fetched_at: &str,
    run_id: Option<i64>,
) -> SectorCatalogRow {
    SectorCatalogRow {
        sector_id: row.sector_id.clone(),
        source: row.source.clone(),
        sector_code: row.sector_code.clone(),
        sector_name: row.sector_name.clone(),
        category: row.category.clone(),
        level: row.level,
        parent_id: row.parent_id.clone(),
        member_count: row.member_count,
        raw_json: row.raw_json.clone(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    }
}

fn member_row(row: &SectorMemberRecord, fetched_at: &str, run_id: Option<i64>) -> SectorMemberRow {
    SectorMemberRow {
        sector_id: row.sector_id.clone(),
        stock_code: row.stock_code.clone(),
        stock_name: row.stock_name.clone(),
        exchange: row.exchange.clone(),
        weight: row.weight,
        in_date: row.in_date.clone(),
        source: row.source.clone(),
        raw_json: row.raw_json.clone(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    }
}

fn snapshot_row(
    row: &SectorSnapshotRecord,
    fetched_at: &str,
    run_id: Option<i64>,
) -> SectorSnapshotRow {
    SectorSnapshotRow {
        sector_id: row.sector_id.clone(),
        trade_date: row.trade_date.clone(),
        source: row.source.clone(),
        index_value: row.index_value,
        change_pct: row.change_pct,
        change_pct_unit: row.change_pct_unit.clone(),
        turnover_amount: row.turnover_amount,
        amount_unit: row.amount_unit.clone(),
        turnover_rate: row.turnover_rate,
        amplitude: row.amplitude,
        up_count: row.up_count,
        down_count: row.down_count,
        member_count: row.member_count,
        lead_stock_code: row.lead_stock_code.clone(),
        lead_stock_name: row.lead_stock_name.clone(),
        lead_stock_change_pct: row.lead_stock_change_pct,
        raw_json: row.raw_json.clone(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    }
}

fn flow_row(row: &SectorFlowRecord, fetched_at: &str, run_id: Option<i64>) -> SectorFlowRow {
    SectorFlowRow {
        sector_id: row.sector_id.clone(),
        trade_date: row.trade_date.clone(),
        source: row.source.clone(),
        stock_code: row.stock_code.clone(),
        main_net: row.main_net,
        main_net_ratio: row.main_net_ratio,
        super_large_net: row.super_large_net,
        large_net: row.large_net,
        medium_net: row.medium_net,
        small_net: row.small_net,
        main_buy_net: row.main_buy_net,
        amount_unit: row.amount_unit.clone(),
        ratio_unit: row.ratio_unit.clone(),
        extra_json: row.extra_json.clone(),
        raw_json: row.raw_json.clone(),
        fetched_at: fetched_at.to_owned(),
        run_id,
    }
}

#[allow(clippy::too_many_arguments)]
async fn persist_sector_fetched(
    store: &Arc<Store>,
    dataset: &str,
    port: u16,
    run_id: Option<i64>,
    code_key: &str,
    params_hash: &str,
    trade_date: &str,
    fetched: &FetchedSector,
    minimal_catalog: bool,
    checkpoint: Option<(&str, i64)>,
    change_key: &str,
) -> Result<SectorWriteStats, String> {
    let store = Arc::clone(store);
    let dataset = dataset.to_owned();
    let code_key = code_key.to_owned();
    let params_hash = params_hash.to_owned();
    let trade_date = trade_date.to_owned();
    let fetched_at = now_iso();
    let payloads = fetched.payloads.clone();
    let parsed = fetched.parsed.clone();
    let checkpoint_key = checkpoint.map(|(key, _)| key.to_owned());
    let checkpoint_rows = checkpoint.map(|(_, rows)| rows).unwrap_or(0);
    let change_key = change_key.to_owned();
    tokio::task::spawn_blocking(move || -> Result<SectorWriteStats, String> {
        let mut stats = SectorWriteStats::default();
        for payload in &payloads {
            stats.payload_rows += count_rows(payload);
            stats.bytes += i64::try_from(
                serde_json::to_vec(payload)
                    .map_err(|error| error.to_string())?
                    .len(),
            )
            .unwrap_or(i64::MAX);
        }
        let typed_rows = parsed.typed_rows() as i64;
        let dataset_for_batch = dataset.clone();
        let code_for_batch = code_key.clone();
        let hash_for_batch = params_hash.clone();
        let trade_for_batch = trade_date.clone();
        let fetched_at_for_batch = fetched_at.clone();
        let checkpoint_for_batch = checkpoint_key.clone();
        let change_for_batch = change_key.clone();
        let parsed_for_batch = parsed.clone();
        let payloads_for_batch = payloads.clone();
        store
            .write_batch(|batch| {
                for payload in &payloads_for_batch {
                    batch.upsert_payload(&NewPayload {
                        run_id,
                        port,
                        dataset: &dataset_for_batch,
                        code: &code_for_batch,
                        trade_date: &trade_for_batch,
                        params_hash: &hash_for_batch,
                        payload,
                    })?;
                }
                for row in &parsed_for_batch.catalog_rows {
                    let converted = catalog_row(row, &fetched_at_for_batch, run_id);
                    if minimal_catalog {
                        batch.upsert_sector_catalog_minimal(&converted)?;
                    } else {
                        batch.upsert_sector_catalog(&converted)?;
                    }
                    stats.catalog += 1;
                }
                let mut grouped: HashMap<(String, String), Vec<SectorMemberRow>> = HashMap::new();
                for row in &parsed_for_batch.member_rows {
                    grouped
                        .entry((row.sector_id.clone(), row.source.clone()))
                        .or_default()
                        .push(member_row(row, &fetched_at_for_batch, run_id));
                }
                for ((sector_id, source), rows) in grouped {
                    stats.members += batch.replace_sector_members(&sector_id, &source, &rows)?;
                }
                for row in &parsed_for_batch.snapshot_rows {
                    batch.upsert_sector_snapshot(&snapshot_row(
                        row,
                        &fetched_at_for_batch,
                        run_id,
                    ))?;
                    stats.snapshots += 1;
                }
                for row in &parsed_for_batch.flow_rows {
                    batch.upsert_sector_flow(&flow_row(row, &fetched_at_for_batch, run_id))?;
                    stats.flows += 1;
                }
                batch.append_change(
                    &dataset_for_batch,
                    &code_for_batch,
                    "upsert",
                    &change_for_batch,
                    &json!({
                        "sector": code_for_batch,
                        "catalog": stats.catalog,
                        "members": stats.members,
                        "snapshots": stats.snapshots,
                        "flows": stats.flows,
                        "warnings": parsed_for_batch.warnings,
                        "skipped": parsed_for_batch.skipped_reason,
                    }),
                )?;
                if let Some(key) = checkpoint_for_batch.as_deref() {
                    batch.save_checkpoint(
                        run_id.unwrap_or(0),
                        key,
                        &json!({
                            "params_hash": hash_for_batch,
                            "rows": typed_rows,
                            "typed_rows": typed_rows,
                            "bytes": stats.bytes,
                            "warnings": parsed_for_batch.warnings,
                            "skipped": parsed_for_batch.skipped_reason,
                        }),
                        "success",
                        checkpoint_rows,
                    )?;
                }
                Ok(())
            })
            .map_err(|error| error.to_string())?;
        Ok(stats)
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn sector_preflight_failure(
    store: &Arc<Store>,
    task: &CollectionTask,
    run_id: i64,
    started: Instant,
    message: String,
) -> Result<RunReport, CollectError> {
    finish(store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
    record_dataset_failure(store, task, run_id, &message).await;
    let _ = started;
    Err(CollectError::Sector(message))
}

fn validation_message(errors: &[SectorValidationError]) -> String {
    errors
        .iter()
        .map(|error| format!("{}: {}", error.code, error.message))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Public task entry point matching the plan's fixed signature.
pub async fn execute_sector_run(
    store: Arc<Store>,
    sector_rpc: Arc<dyn SectorRpc>,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    gate: Arc<SectorRateGate>,
) -> Result<RunReport, CollectError> {
    let context = SectorExecutionContext::new(sector_rpc, gate);
    execute_sector_run_inner(store, context, task, run_id, cancel, pause, None).await
}

async fn execute_sector_run_inner(
    store: Arc<Store>,
    context: SectorExecutionContext,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    resume_from: Option<i64>,
) -> Result<RunReport, CollectError> {
    let started = Instant::now();
    let Some(kind) = SectorKind::parse(&task.dataset).or_else(|| SectorKind::parse(&task.method))
    else {
        return sector_preflight_failure(
            &store,
            &task,
            run_id,
            started,
            format!("unknown sector task: {} / {}", task.dataset, task.method),
        )
        .await;
    };
    if let Err(errors) = sector::validate_sector_task_fields(
        &task.dataset,
        &task.method,
        &task.params,
        task.concurrency,
        task.mode.as_str(),
    ) {
        return sector_preflight_failure(
            &store,
            &task,
            run_id,
            started,
            validation_message(&errors),
        )
        .await;
    }
    let params = SectorTaskParams::from_value(&task.params);
    let policy = context.gate.policy().clone();
    if params.sector_ids.len() > policy.max_sectors_per_run {
        return sector_preflight_failure(
            &store,
            &task,
            run_id,
            started,
            format!(
                "sector_limit_exceeded: at most {} sector_ids per run",
                policy.max_sectors_per_run
            ),
        )
        .await;
    }
    if kind == SectorKind::MemberFlow && params.codes.len() > sector::SECTOR_MAX_MEMBER_FLOW_CODES {
        return sector_preflight_failure(
            &store,
            &task,
            run_id,
            started,
            format!(
                "sector_limit_exceeded: member_flow accepts at most {} codes",
                sector::SECTOR_MAX_MEMBER_FLOW_CODES
            ),
        )
        .await;
    }
    if task.mode == CollectionMode::Backfill {
        for sector_id in &params.sector_ids {
            if let Some((namespace, _)) = sector::parse_sector_id(sector_id) {
                if sector::default_sector_source(kind, namespace) == Some(sector::SECTOR_SOURCE_F10)
                {
                    return sector_preflight_failure(
                        &store,
                        &task,
                        run_id,
                        started,
                        "sector_backfill_unsupported: F10 board_flow/board_trading have no date parameter"
                            .to_owned(),
                    )
                    .await;
                }
            }
        }
    }
    let resume_skip = load_resume_skip(&store, resume_from).await?;
    let params_hash = hash_params(&task.params);
    let dataset = task.dataset.clone();
    let port = task.port;
    let mut succeeded = 0_usize;
    let mut failed = 0_usize;
    let mut failed_ops = 0_usize;
    let mut rows = 0_i64;
    let mut typed_rows = 0_i64;
    let mut bytes = 0_i64;
    let retries = 0_u32;
    let mut first_error: Option<String> = None;
    let mut warnings: Vec<String> = Vec::new();
    let mut skipped_reasons: Vec<String> = Vec::new();
    let mut cancelled = false;
    let mut paused = false;
    let mut capped = false;
    let record_cap = task.max_records.filter(|value| *value > 0);

    if kind == SectorKind::MemberFlow {
        let checkpoint_key = "sector:member_flow".to_owned();
        if resume_skip.contains(&checkpoint_key) {
            succeeded += 1;
        } else if cancel.load(Ordering::SeqCst) {
            cancelled = true;
        } else if pause.load(Ordering::SeqCst) {
            paused = true;
        } else {
            let operation_started = Instant::now();
            context.gate.begin_operation(operation_started);
            let result = execute_member_flow(
                &store,
                &context,
                &params,
                operation_started,
                &params_hash,
                &dataset,
                port,
                run_id,
            )
            .await;
            context.gate.end_operation();
            match result {
                Ok((stats, mut flow_warnings)) => {
                    warnings.append(&mut flow_warnings);
                    succeeded += 1;
                    rows += stats.payload_rows;
                    typed_rows +=
                        (stats.catalog + stats.members + stats.snapshots + stats.flows) as i64;
                    bytes += stats.bytes;
                    if record_cap.is_some_and(|cap| rows >= cap) {
                        capped = true;
                    }
                }
                Err(error) => {
                    failed += 1;
                    failed_ops += 1;
                    if first_error.is_none() {
                        first_error = Some(error.message);
                    }
                }
            }
        }
    } else {
        // Build the ordered work list. Catalog is a single source-level op.
        let mut targets: Vec<(String, Option<String>, String)> = Vec::new();
        if kind == SectorKind::Catalog {
            let source = params
                .source
                .clone()
                .unwrap_or_else(|| sector::SECTOR_SOURCE_EM.to_owned());
            targets.push(("catalog".to_owned(), Some(source.clone()), source));
        } else {
            let mut sector_ids = params.sector_ids.clone();
            if sector_ids.is_empty() && kind != SectorKind::Members {
                if params.source.as_deref() == Some(sector::SECTOR_SOURCE_F10) {
                    for code in &params.codes {
                        if let Some(id) = sector::make_sector_id("tdx", code) {
                            sector_ids.push(id);
                        }
                    }
                } else {
                    for code in &params.codes {
                        let memberships = {
                            let store = Arc::clone(&store);
                            let lookup = code.clone();
                            tokio::task::spawn_blocking(move || {
                                store.list_sectors_for_stock(&lookup)
                            })
                            .await
                            .map_err(|error| StoreError::Invalid(error.to_string()))??
                        };
                        if memberships.is_empty() {
                            warnings.push(format!("stock_not_in_sector:{code}"));
                        }
                        for membership in memberships {
                            if !sector_ids.contains(&membership.sector_id) {
                                sector_ids.push(membership.sector_id);
                            }
                        }
                    }
                }
            }
            for sector_id in sector_ids {
                let Some((namespace, code)) = sector::parse_sector_id(&sector_id) else {
                    failed += 1;
                    failed_ops += 1;
                    if first_error.is_none() {
                        first_error = Some(format!("invalid_sector_id: {sector_id}"));
                    }
                    continue;
                };
                let source = params
                    .source
                    .clone()
                    .or_else(|| sector::default_sector_source(kind, namespace).map(str::to_owned));
                let Some(source) = source else {
                    failed += 1;
                    failed_ops += 1;
                    if first_error.is_none() {
                        first_error =
                            Some(format!("sector_source_mismatch: no source for {sector_id}"));
                    }
                    continue;
                };
                if !sector::allowed_sector_sources(kind, namespace).contains(&source.as_str()) {
                    failed += 1;
                    failed_ops += 1;
                    if first_error.is_none() {
                        first_error = Some(format!(
                            "sector_source_mismatch: source {source} is not valid for {sector_id}"
                        ));
                    }
                    continue;
                }
                targets.push((sector_id.clone(), Some(source.clone()), code.to_owned()));
            }
            targets.sort_by(|left, right| {
                (left.1.as_deref(), left.2.as_str()).cmp(&(right.1.as_deref(), right.2.as_str()))
            });
        }
        if targets.is_empty() && failed == 0 {
            return sector_preflight_failure(
                &store,
                &task,
                run_id,
                started,
                "sector_ids_required: no sectors resolved for this task".to_owned(),
            )
            .await;
        }

        for (sector_id, source, code) in targets {
            if cancel.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            if pause.load(Ordering::SeqCst) {
                paused = true;
                break;
            }
            if record_cap.is_some_and(|cap| rows >= cap) {
                capped = true;
                break;
            }
            let checkpoint_key = if kind == SectorKind::Catalog {
                "sector:catalog".to_owned()
            } else {
                format!("sector:{sector_id}")
            };
            if resume_skip.contains(&checkpoint_key) {
                succeeded += 1;
                continue;
            }
            let source = source.unwrap_or_default();
            let fallback_name = if kind == SectorKind::Catalog {
                String::new()
            } else {
                let store = Arc::clone(&store);
                let lookup = sector_id.clone();
                match tokio::task::spawn_blocking(move || store.get_sector_catalog(&lookup)).await {
                    Ok(Ok(Some(row))) => row.sector_name,
                    _ => code.clone(),
                }
            };
            let operation_started = Instant::now();
            context.gate.begin_operation(operation_started);
            let fetched = fetch_sector_unit(
                kind,
                (kind != SectorKind::Catalog).then_some(sector_id.as_str()),
                &source,
                &params,
                &fallback_name,
                &context.rpc,
                &context.gate,
                &context.f10_limiter,
                &context.direct,
                operation_started,
            )
            .await;
            context.gate.end_operation();
            let fetched = match fetched {
                Ok(fetched) => fetched,
                Err(error) => {
                    failed += 1;
                    failed_ops += 1;
                    if first_error.is_none() {
                        first_error = Some(error.message);
                    }
                    if error.cooldown || error.budget {
                        break;
                    }
                    continue;
                }
            };
            warnings.extend(fetched.parsed.warnings.clone());
            if let Some(reason) = fetched.parsed.skipped_reason.clone() {
                skipped_reasons.push(reason);
            }
            let trade_date = fetched.trade_date();
            let minimal_catalog = source == sector::SECTOR_SOURCE_F10;
            let code_key = if kind == SectorKind::Catalog {
                format!("catalog:{source}")
            } else {
                sector_id.clone()
            };
            let stats = persist_sector_fetched(
                &store,
                &dataset,
                port,
                Some(run_id),
                &code_key,
                &params_hash,
                &trade_date,
                &fetched,
                minimal_catalog,
                Some((&checkpoint_key, 0)),
                &checkpoint_key,
            )
            .await;
            match stats {
                Ok(stats) => {
                    succeeded += 1;
                    rows += stats.payload_rows;
                    typed_rows +=
                        (stats.catalog + stats.members + stats.snapshots + stats.flows) as i64;
                    bytes += stats.bytes;
                }
                Err(message) => {
                    failed += 1;
                    failed_ops += 1;
                    if first_error.is_none() {
                        first_error = Some(message);
                    }
                }
            }
            if record_cap.is_some_and(|cap| rows >= cap) {
                capped = true;
                break;
            }
        }
    }

    let total_ops = if kind == SectorKind::MemberFlow {
        1
    } else {
        succeeded + failed_ops
    };
    let status = if cancelled {
        RunStatus::Cancelled
    } else if paused {
        RunStatus::Paused
    } else if failed == 0 {
        RunStatus::Success
    } else {
        RunStatus::Failed
    };
    let error = if cancelled {
        Some("cancelled before the remaining sectors ran".to_owned())
    } else if paused {
        Some(format!(
            "paused after {}/{} sector operations; resume to finish the rest",
            succeeded + failed_ops,
            total_ops
        ))
    } else if failed > 0 {
        first_error.map(|message| {
            let operations = if kind == SectorKind::MemberFlow {
                1
            } else {
                succeeded + failed_ops
            };
            if failed_ops >= operations {
                message
            } else {
                format!(
                    "{failed_ops}/{operations} sector operations failed; first error: {message}"
                )
            }
        })
    } else {
        None
    };

    let store_write = Arc::clone(&store);
    let dataset_write = dataset.clone();
    let scope_key = format!("port:{port}");
    let error_for_run = error.clone();
    let mode = task.mode;
    let success_rows = rows;
    tokio::task::spawn_blocking(move || -> Result<(), StoreError> {
        store_write.finish_run(
            run_id,
            status,
            success_rows,
            bytes,
            error_for_run.as_deref(),
            None,
        )?;
        match status {
            RunStatus::Success => {
                if mode == CollectionMode::Full {
                    store_write.mark_full(&dataset_write, &scope_key, run_id, success_rows)?;
                } else {
                    store_write.mark_dataset_success(
                        &dataset_write,
                        &scope_key,
                        run_id,
                        success_rows,
                    )?;
                }
            }
            RunStatus::Paused => {
                store_write.mark_dataset_paused(&dataset_write, &scope_key, run_id)?
            }
            _ => store_write.mark_dataset_failed(
                &dataset_write,
                &scope_key,
                run_id,
                error_for_run
                    .as_deref()
                    .unwrap_or("sector run did not finish"),
            )?,
        }
        if capped {
            let _ = store_write.append_audit(
                "system",
                "collect.max_records",
                &format!("dataset:{dataset_write}"),
                &json!({
                    "dataset": dataset_write,
                    "run_id": run_id,
                    "rows": success_rows,
                    "max_records": task.max_records,
                }),
                None,
            );
        }
        if !skipped_reasons.is_empty() {
            let _ = store_write.append_audit(
                "system",
                "collect.typed_skipped",
                &format!("dataset:{dataset_write}"),
                &json!({
                    "dataset": dataset_write,
                    "run_id": run_id,
                    "reasons": skipped_reasons,
                }),
                None,
            );
        }
        let _ = store_write.append_audit(
            "system",
            "sector.collect",
            &format!("dataset:{dataset_write}"),
            &json!({
                "dataset": dataset_write,
                "run_id": run_id,
                "kind": kind.as_str(),
                "status": status.as_str(),
                "succeeded": succeeded,
                "failed": failed_ops,
                "warnings": warnings,
                "error": error_for_run,
            }),
            None,
        );
        Ok(())
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;

    Ok(RunReport {
        run_id,
        task_id: task.id,
        status: status.as_str().to_owned(),
        shards: 1,
        succeeded,
        failed: failed_ops,
        cancelled,
        rows,
        typed_rows,
        bytes,
        retries,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        error,
    })
}

#[allow(clippy::too_many_arguments)]
async fn execute_member_flow(
    store: &Arc<Store>,
    context: &SectorExecutionContext,
    params: &SectorTaskParams,
    operation_started: Instant,
    params_hash: &str,
    dataset: &str,
    port: u16,
    run_id: i64,
) -> Result<(SectorWriteStats, Vec<String>), SectorCallError> {
    let requested: HashSet<String> = params.sector_ids.iter().cloned().collect();
    let mut warnings = Vec::new();
    let mut by_code: HashMap<String, Vec<String>> = HashMap::new();
    for code in &params.codes {
        let lookup = code.clone();
        let store = Arc::clone(store);
        let memberships =
            tokio::task::spawn_blocking(move || store.list_sectors_for_stock(&lookup))
                .await
                .map_err(|error| {
                    SectorCallError::retryable(format!("membership lookup failed: {error}"))
                })?
                .map_err(|error| {
                    SectorCallError::permanent(format!("membership lookup failed: {error}"))
                })?;
        let mut sector_ids = memberships
            .into_iter()
            .map(|row| row.sector_id)
            .filter(|sector_id| requested.is_empty() || requested.contains(sector_id))
            .collect::<Vec<_>>();
        sector_ids.sort();
        sector_ids.dedup();
        if sector_ids.is_empty() {
            if requested.is_empty() {
                warnings.push(format!("member_flow_unmapped:{code}"));
            } else {
                warnings.push(format!("member_not_in_sector:{code}"));
            }
            continue;
        }
        by_code.insert(code.clone(), sector_ids);
    }
    if by_code.is_empty() {
        warnings.push("member_flow_no_mapped_members".to_owned());
        let parsed = ParsedSectorData {
            warnings: warnings.clone(),
            ..ParsedSectorData::default()
        };
        let fetched = FetchedSector::new(Value::Object(Map::new()), parsed);
        let stats = persist_sector_fetched(
            store,
            dataset,
            port,
            Some(run_id),
            "member_flow",
            params_hash,
            "",
            &fetched,
            false,
            Some(("sector:member_flow", 0)),
            "sector:member_flow",
        )
        .await
        .map_err(SectorCallError::permanent)?;
        return Ok((stats, warnings));
    }
    let codes = params.codes.clone();
    let payload = call_sector_rpc(
        &context.rpc,
        &context.gate,
        None,
        operation_started,
        "money_flow.daily",
        json!({"codes": codes, "include_raw": false, "batch_size": 75}),
    )
    .await?;
    let mut parsed = sector::parse_money_flow_daily(&payload, &by_code);
    warnings.extend(parsed.warnings.clone());
    parsed.warnings = Vec::new();
    let fetched = FetchedSector::new(payload, parsed);
    let trade_date = fetched.trade_date();
    let stats = persist_sector_fetched(
        store,
        dataset,
        port,
        Some(run_id),
        "member_flow",
        params_hash,
        &trade_date,
        &fetched,
        false,
        Some(("sector:member_flow", 0)),
        "sector:member_flow",
    )
    .await
    .map_err(SectorCallError::permanent)?;
    Ok((stats, warnings))
}

// ---------------------------------------------------------------------------
// On-demand refresh / backfill (single sector)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct SectorRefreshRequest {
    pub kind: SectorKind,
    pub sector_id: Option<String>,
    pub code: Option<String>,
    pub source: Option<String>,
    pub date: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub sector_type: Option<String>,
    pub arg: Option<String>,
    pub zs_type: Option<String>,
    pub fallback_name: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, PartialEq, Eq)]
pub struct SectorRefreshCounts {
    pub catalog: usize,
    pub members: usize,
    pub snapshots: usize,
    pub flows: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SectorRefreshOutcome {
    pub ok: bool,
    pub kind: String,
    pub sector_id: Option<String>,
    pub source: String,
    pub upserted: SectorRefreshCounts,
    pub degraded: bool,
    pub warnings: Vec<String>,
    pub diagnostics: Value,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SectorRefreshError {
    pub code: &'static str,
    pub message: String,
    pub retry_after_ms: Option<u64>,
}

impl SectorRefreshError {
    fn from_call(error: SectorCallError) -> Self {
        let code = if error.budget {
            "sector_budget_exceeded"
        } else if error.cooldown {
            "sector_cooldown"
        } else {
            "sector_upstream_error"
        };
        Self {
            code,
            message: error.message,
            retry_after_ms: error.retry_after_ms,
        }
    }

    fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after_ms: None,
        }
    }
}

/// Execute one on-demand sector refresh or dated backfill and write the parsed
/// rows in a single transaction. F10 backfill is rejected before any request.
pub async fn execute_sector_refresh(
    store: Arc<Store>,
    context: &SectorExecutionContext,
    request: SectorRefreshRequest,
) -> Result<SectorRefreshOutcome, SectorRefreshError> {
    let mut params_map = Map::new();
    if let Some(source) = &request.source {
        params_map.insert("source".to_owned(), json!(source));
    }
    if let Some(sector_id) = &request.sector_id {
        params_map.insert("sector_ids".to_owned(), json!([sector_id]));
    }
    if let Some(code) = &request.code {
        params_map.insert("codes".to_owned(), json!([code]));
    }
    for (key, value) in [
        ("date", &request.date),
        ("from", &request.from),
        ("to", &request.to),
        ("sector_type", &request.sector_type),
        ("arg", &request.arg),
        ("zs_type", &request.zs_type),
    ] {
        if let Some(value) = value {
            params_map.insert(key.to_owned(), json!(value));
        }
    }
    let params_value = Value::Object(params_map);
    if let Err(errors) = sector::validate_sector_task_fields(
        request.kind.dataset(),
        request.kind.dataset(),
        &params_value,
        1,
        "full",
    ) {
        let first = errors
            .first()
            .cloned()
            .unwrap_or_else(|| SectorValidationError {
                code: "invalid_request",
                message: "invalid sector refresh request".to_owned(),
                hint: None,
            });
        return Err(SectorRefreshError::invalid(first.code, first.message));
    }
    let params = SectorTaskParams::from_value(&params_value);
    let sector_id = params.sector_ids.first().cloned();
    if request.kind != SectorKind::Catalog && sector_id.is_none() {
        return Err(SectorRefreshError::invalid(
            "invalid_sector_id",
            "refresh requires sector_id",
        ));
    }
    let source = match request.kind {
        SectorKind::Catalog => params
            .source
            .clone()
            .unwrap_or_else(|| sector::SECTOR_SOURCE_EM.to_owned()),
        _ => {
            let id = sector_id.as_deref().unwrap_or_default();
            let (namespace, _) = sector::parse_sector_id(id).ok_or_else(|| {
                SectorRefreshError::invalid("invalid_sector_id", format!("invalid sector_id: {id}"))
            })?;
            let source = params
                .source
                .clone()
                .or_else(|| {
                    sector::default_sector_source(request.kind, namespace).map(str::to_owned)
                })
                .ok_or_else(|| {
                    SectorRefreshError::invalid(
                        "sector_source_mismatch",
                        format!("no default source for {id}"),
                    )
                })?;
            if !sector::allowed_sector_sources(request.kind, namespace).contains(&source.as_str()) {
                return Err(SectorRefreshError::invalid(
                    "sector_source_mismatch",
                    format!("source {source} is not valid for {id}"),
                ));
            }
            source
        }
    };
    let fallback_name = request
        .fallback_name
        .clone()
        .or_else(|| sector_id.clone())
        .unwrap_or_default();
    let operation_started = Instant::now();
    context.gate.begin_operation(operation_started);
    let fetched = fetch_sector_unit(
        request.kind,
        sector_id.as_deref(),
        &source,
        &params,
        &fallback_name,
        &context.rpc,
        &context.gate,
        &context.f10_limiter,
        &context.direct,
        operation_started,
    )
    .await;
    context.gate.end_operation();
    let fetched = fetched.map_err(SectorRefreshError::from_call)?;
    let trade_date = fetched.trade_date();
    let minimal_catalog = source == sector::SECTOR_SOURCE_F10;
    let code_key = sector_id
        .clone()
        .unwrap_or_else(|| format!("catalog:{source}"));
    let params_hash = hash_params(&params_value);
    let stats = persist_sector_fetched(
        &store,
        "sector.refresh",
        0,
        None,
        &code_key,
        &params_hash,
        &trade_date,
        &fetched,
        minimal_catalog,
        None,
        "refresh",
    )
    .await
    .map_err(SectorRefreshError::invalid_adapter)?;
    let warnings = fetched.parsed.warnings.clone();
    let degraded = fetched.parsed.skipped_reason.is_some() && fetched.parsed.typed_rows() == 0;
    Ok(SectorRefreshOutcome {
        ok: !degraded,
        kind: request.kind.as_str().to_owned(),
        sector_id,
        source,
        upserted: SectorRefreshCounts {
            catalog: stats.catalog,
            members: stats.members,
            snapshots: stats.snapshots,
            flows: stats.flows,
        },
        degraded,
        warnings,
        diagnostics: context.gate.diagnostics().to_value(),
    })
}

impl SectorRefreshError {
    fn invalid_adapter(message: String) -> Self {
        Self::invalid("sector_store_error", message)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Mutex;

    use etdx_store::{CollectionMode, NewTask, RunStart, RunStatus};
    use serde_json::json;

    use super::*;
    use crate::clock::civil_from_days;

    fn store() -> Arc<Store> {
        match Store::open_in_memory() {
            Ok(store) => Arc::new(store),
            Err(error) => panic!("open store: {error}"),
        }
    }

    fn task(params: Value) -> NewTask {
        NewTask::new(
            "engine test",
            7709,
            "quote.snapshot",
            "quotes.get_snapshots",
            params,
            CollectionMode::Incremental,
        )
    }

    /// Round-trips through the store so `build_shards` sees the stored shape.
    fn stored(params: Value, shard_size: i64) -> CollectionTask {
        let store = store();
        let mut task = task(params);
        task.shard_size = shard_size;
        let id = match store.create_task(&task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        match store.get_task(id) {
            Ok(Some(task)) => task,
            _ => panic!("task must exist"),
        }
    }

    #[derive(Clone)]
    struct MockRpc {
        calls: Arc<AtomicU32>,
        fail_first: Arc<AtomicU32>,
    }

    impl MockRpc {
        fn new(fail_first: u32) -> Self {
            Self {
                calls: Arc::new(AtomicU32::new(0)),
                fail_first: Arc::new(AtomicU32::new(fail_first)),
            }
        }

        fn calls(&self) -> u32 {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Rpc for MockRpc {
        fn call(&self, _method: &str, params: Value) -> RpcFuture<'_> {
            let index = self.calls.fetch_add(1, Ordering::SeqCst);
            let fail_first = self.fail_first.load(Ordering::SeqCst);
            let count = params
                .get("codes")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(1);
            let start = params.get("start").and_then(Value::as_i64);
            Box::pin(async move {
                if index < fail_first {
                    return Err("synthetic transport failure".to_owned());
                }
                // Paged mock: a full page for start=0, then a short page.
                let rows = match start {
                    Some(0) => 2,
                    Some(_) => 1,
                    None => count,
                };
                Ok(Value::Array(
                    (0..rows)
                        .map(|index| json!({ "ok": true, "index": index }))
                        .collect(),
                ))
            })
        }
    }

    #[derive(Clone, Default)]
    struct CaptureRpc {
        params: Arc<Mutex<Vec<Value>>>,
        pause_after_first: Option<Arc<AtomicBool>>,
    }

    impl CaptureRpc {
        fn captured(&self) -> Vec<Value> {
            self.params
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone()
        }
    }

    impl Rpc for CaptureRpc {
        fn call(&self, _method: &str, params: Value) -> RpcFuture<'_> {
            let index = self
                .params
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .len();
            self.params
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(params.clone());
            if index == 0 {
                if let Some(pause) = self.pause_after_first.as_ref() {
                    pause.store(true, Ordering::SeqCst);
                }
            }
            let rows = params
                .get("codes")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(1);
            Box::pin(async move {
                Ok(Value::Array(
                    (0..rows)
                        .map(|index| json!({ "ok": true, "index": index }))
                        .collect(),
                ))
            })
        }
    }

    #[derive(Clone, Default)]
    struct NewsMockRpc {
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl Rpc for NewsMockRpc {
        fn call(&self, method: &str, _params: Value) -> RpcFuture<'_> {
            let index = {
                let mut calls = self.calls.lock().unwrap_or_else(|error| error.into_inner());
                let index = calls.len();
                calls.push(method.to_owned());
                index
            };
            let method = method.to_owned();
            Box::pin(async move {
                if method != "f10.channel_news" {
                    return Ok(json!({}));
                }
                let rows = if index == 0 {
                    json!([{
                        "rec_id": "a",
                        "Title": "标题A",
                        "Issue_date": "2026-11-28 10:00:00",
                        "Summary": "摘要"
                    }])
                } else {
                    json!([])
                };
                Ok(json!({"result_sets": [{}, {"rows": rows}]}))
            })
        }
    }

    #[test]
    fn shards_use_the_gateway_singular_key() {
        // `bars.get` declares `code`, and bind rejects `codes`, so the shard key
        // must be the singular one or every shard fails at the gateway.
        let task = stored(json!({"code": ["sz000001", "sz000002", "sh600000"]}), 2);
        let shards = build_shards(&task);
        assert_eq!(shards.len(), 2);
        assert_eq!(shards[0].0, "code:sz000001");
        assert_eq!(shards[1].0, "code:sh600000");
        assert_eq!(shards[0].1["code"].as_array().map(Vec::len), Some(2));
        assert!(shards[0].1.get("codes").is_none());
    }

    #[test]
    fn a_string_code_stays_one_unit() {
        // A string `code` makes the gateway return a bare object; splitting it
        // into an array would silently change the response shape.
        let task = stored(json!({"code": "sz000001"}), 100);
        let shards = build_shards(&task);
        assert_eq!(shards.len(), 1);
        assert_eq!(shards[0].0, "all");
        assert_eq!(shards[0].1["code"], json!("sz000001"));
    }

    #[test]
    fn shards_split_codes_and_keep_stable_keys() {
        let mut task = task(json!({"codes": ["sz000001", "sz000002", "sh600000"]}));
        task.shard_size = 2;
        let created = {
            let store = store();
            let id = match store.create_task(&task) {
                Ok(id) => id,
                Err(error) => panic!("create task: {error}"),
            };
            match store.get_task(id) {
                Ok(Some(task)) => task,
                _ => panic!("task must exist"),
            }
        };
        let shards = build_shards(&created);
        assert_eq!(shards.len(), 2);
        assert_eq!(shards[0].0, "codes:sz000001");
        assert_eq!(shards[1].0, "codes:sh600000");
        assert_eq!(shards[0].1["codes"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn rows_are_counted_for_arrays_and_envelopes() {
        assert_eq!(count_rows(&Value::Null), 0);
        assert_eq!(count_rows(&json!([])), 0);
        assert_eq!(count_rows(&json!([1, 2, 3])), 3);
        assert_eq!(count_rows(&json!({ "rows": [1, 2] })), 2);
        assert_eq!(count_rows(&json!({ "items": [] })), 0);
        assert_eq!(count_rows(&json!({ "last_price": 12.3 })), 1);
        assert_eq!(count_rows(&json!({})), 0);
    }

    #[test]
    fn shanghai_date_matches_known_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
        let today = shanghai_date();
        assert_eq!(today.len(), 10);
        assert!(today.starts_with("20"));
    }

    #[tokio::test]
    async fn run_persists_payloads_retries_and_dataset_state() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001", "sz000002", "sh600000"]}));
        new_task.shard_size = 2;
        new_task.retry = 1;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };

        let rpc = MockRpc::new(1);
        let report = match run_task(Arc::clone(&store), rpc, id, RunOptions::default()).await {
            Ok(report) => report,
            Err(error) => panic!("run failed: {error}"),
        };
        assert_eq!(report.status, "success");
        assert_eq!(report.shards, 2);
        assert_eq!(report.succeeded, 2);
        assert_eq!(report.failed, 0);
        assert_eq!(report.rows, 3);
        assert_eq!(report.retries, 1);
        assert_eq!(store.count_payloads().unwrap_or(-1), 2);
        let checkpoints = store.list_checkpoints(report.run_id).unwrap_or_default();
        assert_eq!(checkpoints.len(), 2);
        assert!(checkpoints.iter().all(|point| point.status == "success"));
        let state = store
            .get_dataset_state("quote.snapshot", "port:7709")
            .unwrap_or(None);
        assert_eq!(state.map(|state| state.rows), Some(3));
        let runs = store.recent_runs(5).unwrap_or_default();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, "success");
    }

    #[tokio::test]
    async fn failing_shards_mark_the_run_failed() {
        let store = store();
        let new_task = task(json!({"codes": ["sz000001"]}));
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let rpc = MockRpc::new(99);
        let report = match run_task(Arc::clone(&store), rpc, id, RunOptions::default()).await {
            Ok(report) => report,
            Err(error) => panic!("run failed unexpectedly: {error}"),
        };
        assert_eq!(report.status, "failed");
        assert_eq!(report.failed, 1);
        assert_eq!(report.rows, 0);
        assert!(report.error.is_some());
        let checkpoints = store.list_checkpoints(report.run_id).unwrap_or_default();
        assert_eq!(checkpoints.len(), 1);
        assert_eq!(checkpoints[0].status, "failed");
    }

    #[tokio::test]
    async fn a_failed_run_is_visible_and_a_recovery_clears_it() {
        let store = store();
        let new_task = task(json!({"codes": ["sz000001"]}));
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };

        // 1. Failure must be written, not silently skipped. The old code only
        //    wrote `dataset_state` on success, so a permanently broken task
        //    kept showing the green of its last good run.
        let report = match run_task(
            Arc::clone(&store),
            MockRpc::new(99),
            id,
            RunOptions::default(),
        )
        .await
        {
            Ok(report) => report,
            Err(error) => panic!("run failed unexpectedly: {error}"),
        };
        assert_eq!(report.status, "failed");
        let failed_state = store
            .get_dataset_state("quote.snapshot", "port:7709")
            .unwrap_or(None)
            .unwrap_or_else(|| panic!("a failed run must still write dataset_state"));
        assert_eq!(failed_state.status, "failed");
        assert_eq!(failed_state.consecutive_failures, 1);
        assert!(failed_state.last_attempt_at.is_some());
        let first_error = failed_state
            .last_error
            .clone()
            .unwrap_or_else(|| panic!("last_error must name the failure"));
        assert!(
            first_error.contains("synthetic transport failure"),
            "unexpected error text: {first_error}"
        );

        // 2. A later success must clear the failure counter and the error, or
        //    the panel never returns to green.
        let report = match run_task(
            Arc::clone(&store),
            MockRpc::new(0),
            id,
            RunOptions::default(),
        )
        .await
        {
            Ok(report) => report,
            Err(error) => panic!("recovery run failed: {error}"),
        };
        assert_eq!(report.status, "success");
        let recovered = store
            .get_dataset_state("quote.snapshot", "port:7709")
            .unwrap_or(None)
            .unwrap_or_else(|| panic!("dataset state must exist"));
        assert_eq!(recovered.status, "success");
        assert_eq!(recovered.consecutive_failures, 0);
        assert!(recovered.last_error.is_none());
        assert!(recovered.last_attempt_at.is_some());
    }

    #[tokio::test]
    async fn a_partial_failure_reports_how_many_shards_are_bad() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001", "sz000002"]}));
        new_task.shard_size = 1;
        // One attempt per shard, serial, so exactly one shard sees the
        // synthetic failure and the other succeeds.
        new_task.retry = 0;
        new_task.concurrency = 1;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let report = match run_task(
            Arc::clone(&store),
            MockRpc::new(1),
            id,
            RunOptions::default(),
        )
        .await
        {
            Ok(report) => report,
            Err(error) => panic!("run failed unexpectedly: {error}"),
        };
        assert_eq!(report.status, "failed");
        assert_eq!((report.succeeded, report.failed), (1, 1));
        let state = store
            .get_dataset_state("quote.snapshot", "port:7709")
            .unwrap_or(None)
            .unwrap_or_else(|| panic!("dataset state must exist"));
        assert_eq!(state.status, "failed");
        assert_eq!(state.consecutive_failures, 1);
        let message = state.last_error.unwrap_or_default();
        // "all shards bad" and "1 of 2 bad" need to look different, otherwise
        // the operator cannot tell a dead gateway from one bad symbol.
        assert!(
            message.contains("1/2"),
            "partial failure must be quantified: {message}"
        );
    }

    #[tokio::test]
    async fn cancellation_closes_the_run_without_starting_shards() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001", "sz000002"]}));
        new_task.shard_size = 1;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let loaded = match store.get_task(id) {
            Ok(Some(task)) => task,
            _ => panic!("task must exist"),
        };
        let run_id = match start_run(&store, &loaded, &RunOptions::default()).await {
            Ok(run_id) => run_id,
            Err(error) => panic!("start run: {error}"),
        };
        let flag = Arc::new(AtomicBool::new(true));
        let report = match execute_run_cancellable(
            Arc::clone(&store),
            MockRpc::new(0),
            loaded,
            run_id,
            flag,
        )
        .await
        {
            Ok(report) => report,
            Err(error) => panic!("run failed: {error}"),
        };
        assert_eq!(report.status, "cancelled");
        assert!(report.cancelled);
        assert_eq!(report.rows, 0);
        assert_eq!(report.succeeded, 0);
        assert_eq!(store.count_payloads().unwrap_or(-1), 0);
        let runs = store.recent_runs(5).unwrap_or_default();
        assert_eq!(
            runs.first().map(|run| run.status.as_str()),
            Some("cancelled")
        );
    }

    #[test]
    fn page_plan_requires_an_explicit_declaration() {
        let store = store();
        let persist = |new_task: &NewTask| -> CollectionTask {
            let id = match store.create_task(new_task) {
                Ok(id) => id,
                Err(error) => panic!("create task: {error}"),
            };
            match store.get_task(id) {
                Ok(Some(task)) => task,
                _ => panic!("task must exist"),
            }
        };

        let plain = {
            let mut new_task = task(json!({"codes": ["sz000001"]}));
            new_task.max_pages = Some(5);
            persist(&new_task)
        };
        assert!(page_plan(&plain).is_none());

        let single = {
            let mut new_task = task(json!({
                "codes": ["sz000001"],
                "page": {"param": "start", "size_param": "count", "size": 800}
            }));
            new_task.max_pages = Some(1);
            persist(&new_task)
        };
        assert!(page_plan(&single).is_none(), "single page means no paging");

        let declared = {
            let mut new_task = task(json!({
                "codes": ["sz000001"],
                "page": {"param": "start", "size_param": "count", "size": 800}
            }));
            new_task.max_pages = Some(4);
            persist(&new_task)
        };
        let plan = match page_plan(&declared) {
            Some(plan) => plan,
            None => panic!("paging must activate"),
        };
        assert_eq!(plan.param, "start");
        assert_eq!(plan.size_param.as_deref(), Some("count"));
        assert_eq!(plan.size, 800);
        assert_eq!(plan.max_pages, 4);

        let cleaned = gateway_params(&declared.params);
        assert!(cleaned.get("page").is_none());
        assert!(cleaned.get("codes").is_some());
    }

    #[tokio::test]
    async fn explicit_paging_stops_on_a_short_page() {
        let store = store();
        let mut new_task = task(json!({
            "codes": ["sz000001"],
            "page": {"param": "start", "size": 2}
        }));
        new_task.max_pages = Some(5);
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let rpc = MockRpc::new(0);
        let report =
            match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
                Ok(report) => report,
                Err(error) => panic!("run failed: {error}"),
            };
        assert_eq!(report.status, "success");
        assert_eq!(
            report.rows, 3,
            "2 from the full page, 1 from the short page"
        );
        assert_eq!(rpc.calls(), 2, "a short page must stop the loop");
        let checkpoints = store.list_checkpoints(report.run_id).unwrap_or_default();
        assert_eq!(checkpoints.len(), 2);
        assert!(checkpoints[0].shard_key.ends_with("#1"));
        assert!(checkpoints[1].shard_key.ends_with("#2"));
    }

    #[tokio::test]
    async fn disabled_tasks_are_not_run() {
        let store = store();
        let new_task = task(json!({}));
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        if let Err(error) = store.set_task_enabled(id, false) {
            panic!("disable task: {error}");
        }
        match run_task(
            Arc::clone(&store),
            MockRpc::new(0),
            id,
            RunOptions::default(),
        )
        .await
        {
            Ok(_) => panic!("disabled task must not run"),
            Err(error) => assert!(matches!(error, CollectError::TaskDisabled { .. })),
        }
    }

    #[tokio::test]
    async fn incremental_injects_watermark_window_with_overlap() {
        let store = store();
        let mut new_task = task(json!({
            "codes": ["sz000001", "sh600000"],
            "window": {"start_param": "start_date", "end_param": "end_date"}
        }));
        new_task.dataset = "kline.day".to_owned();
        new_task.method = "bars.get".to_owned();
        new_task.watermark_type = Some("trade_date".to_owned());
        new_task.overlap_days = 3;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let seed = match store.start_run(&RunStart {
            task_id: id,
            trigger: "seed",
            mode: CollectionMode::Full,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        }) {
            Ok(run) => run,
            Err(error) => panic!("seed run: {error}"),
        };
        if let Err(error) = store.advance_watermark("kline.day", "port:7709", "2026-11-20", seed) {
            panic!("seed watermark: {error}");
        }
        if let Err(error) = store.finish_run(seed, RunStatus::Success, 0, 0, None, None) {
            panic!("finish seed: {error}");
        }

        let rpc = CaptureRpc::default();
        let report =
            match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
                Ok(report) => report,
                Err(error) => panic!("run failed: {error}"),
            };
        assert_eq!(report.status, "success");
        let params = rpc.captured();
        assert_eq!(params.len(), 1, "two codes fit in one default shard");
        assert_eq!(params[0]["start_date"], json!("2026-11-17"));
        assert_eq!(
            params[0]["end_date"],
            json!(crate::clock::shanghai_date(crate::clock::now_epoch()))
        );
        assert!(
            params[0].get("window").is_none(),
            "the console-only window block must not reach the gateway"
        );
    }

    #[tokio::test]
    async fn incremental_bars_without_fixed_adjust_skips_the_anchor() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001"]}));
        new_task.dataset = "kline.day".to_owned();
        new_task.method = "bars.get".to_owned();
        new_task.watermark_type = Some("trade_date".to_owned());
        new_task.overlap_days = 3;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let seed = match store.start_run(&RunStart {
            task_id: id,
            trigger: "seed",
            mode: CollectionMode::Full,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        }) {
            Ok(run) => run,
            Err(error) => panic!("seed run: {error}"),
        };
        if let Err(error) = store.advance_watermark("kline.day", "port:7709", "2026-11-20", seed) {
            panic!("seed watermark: {error}");
        }
        if let Err(error) = store.finish_run(seed, RunStatus::Success, 0, 0, None, None) {
            panic!("finish seed: {error}");
        }

        let rpc = CaptureRpc::default();
        let report =
            match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
                Ok(report) => report,
                Err(error) => panic!("run failed: {error}"),
            };
        assert_eq!(report.status, "success");
        let params = rpc.captured();
        assert_eq!(params.len(), 1);
        // adjust=none cannot carry anchor_date; the request stays a plain
        // latest-N query instead of turning into a gateway error.
        assert!(params[0].get("anchor_date").is_none(), "{:?}", params[0]);
    }

    #[tokio::test]
    async fn backfill_without_an_explicit_range_fails_before_any_call() {
        let store = store();
        let mut new_task = task(json!({
            "codes": ["sz000001"],
            "window": {"start_param": "start_date"}
        }));
        new_task.mode = CollectionMode::Backfill;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let rpc = CaptureRpc::default();
        match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
            Ok(_) => panic!("backfill without a range must not run"),
            Err(error) => assert!(matches!(error, CollectError::InvalidWindow { .. })),
        }
        assert!(rpc.captured().is_empty(), "no gateway call may happen");
        let runs = store.recent_runs(1).unwrap_or_default();
        assert_eq!(runs.first().map(|run| run.status.as_str()), Some("failed"));
    }

    #[tokio::test]
    async fn backfill_without_any_window_is_rejected() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001"]}));
        new_task.mode = CollectionMode::Backfill;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        match run_task(
            Arc::clone(&store),
            CaptureRpc::default(),
            id,
            RunOptions::default(),
        )
        .await
        {
            Ok(_) => panic!("backfill without any range must not run"),
            Err(error) => assert!(matches!(error, CollectError::InvalidWindow { .. })),
        }
    }

    #[tokio::test]
    async fn max_records_stops_before_the_next_shard() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001", "sh600000"]}));
        new_task.shard_size = 1;
        new_task.max_records = Some(1);
        new_task.concurrency = 1;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let rpc = MockRpc::new(0);
        let report =
            match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
                Ok(report) => report,
                Err(error) => panic!("run failed: {error}"),
            };
        assert_eq!(report.rows, 1);
        assert_eq!(rpc.calls(), 1, "the record cap must stop further shards");
        assert_eq!(report.shards, 2);
    }

    #[tokio::test]
    async fn pause_stops_between_batches_and_keeps_the_watermark() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001", "sh600000"]}));
        new_task.shard_size = 1;
        new_task.concurrency = 1;
        new_task.watermark_type = Some("trade_date".to_owned());
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let task = match store.get_task(id) {
            Ok(Some(task)) => task,
            _ => panic!("task must exist"),
        };
        let run_id = match start_run(&store, &task, &RunOptions::default()).await {
            Ok(run_id) => run_id,
            Err(error) => panic!("start run: {error}"),
        };
        let pause = Arc::new(AtomicBool::new(false));
        let rpc = CaptureRpc {
            params: Arc::default(),
            pause_after_first: Some(Arc::clone(&pause)),
        };
        let report = match execute_run_controlled(
            Arc::clone(&store),
            rpc.clone(),
            task,
            run_id,
            Arc::new(AtomicBool::new(false)),
            pause,
            None,
        )
        .await
        {
            Ok(report) => report,
            Err(error) => panic!("run failed: {error}"),
        };
        assert_eq!(report.status, "paused");
        assert_eq!(report.succeeded, 1);
        assert_eq!(rpc.captured().len(), 1);
        let state = store
            .get_dataset_state("quote.snapshot", "port:7709")
            .unwrap_or(None)
            .unwrap_or_else(|| panic!("dataset state must exist"));
        assert_eq!(state.status, "paused");
        assert_eq!(state.consecutive_failures, 0);
    }

    #[tokio::test]
    async fn resume_skips_successful_checkpoints_from_the_previous_run() {
        let store = store();
        let mut new_task = task(json!({"codes": ["sz000001", "sh600000"]}));
        new_task.shard_size = 1;
        new_task.concurrency = 1;
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let task = match store.get_task(id) {
            Ok(Some(task)) => task,
            _ => panic!("task must exist"),
        };
        let previous = match start_run(&store, &task, &RunOptions::default()).await {
            Ok(run_id) => run_id,
            Err(error) => panic!("start previous: {error}"),
        };
        if let Err(error) =
            store.save_checkpoint(previous, "codes:sz000001", &json!({}), "success", 1)
        {
            panic!("save checkpoint: {error}");
        }
        if let Err(error) = store.finish_run(previous, RunStatus::Failed, 1, 0, Some("stop"), None)
        {
            panic!("finish previous: {error}");
        }

        let run_id = match start_run(&store, &task, &RunOptions::default()).await {
            Ok(run_id) => run_id,
            Err(error) => panic!("start resume: {error}"),
        };
        let rpc = CaptureRpc::default();
        let report = match execute_run_controlled(
            Arc::clone(&store),
            rpc.clone(),
            task,
            run_id,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Some(previous),
        )
        .await
        {
            Ok(report) => report,
            Err(error) => panic!("run failed: {error}"),
        };
        assert_eq!(report.status, "success");
        let params = rpc.captured();
        assert_eq!(params.len(), 1, "only the unfinished shard is requested");
        assert_eq!(params[0]["codes"], json!(["sh600000"]));
        let checkpoints = store.list_checkpoints(run_id).unwrap_or_default();
        assert_eq!(
            checkpoints.len(),
            1,
            "only the re-run shard writes a checkpoint"
        );
        assert_eq!(checkpoints[0].shard_key, "codes:sh600000");
    }

    #[tokio::test]
    async fn news_tasks_use_the_page_loop_and_store_articles() {
        let store = store();
        let mut new_task = NewTask::new(
            "channel news",
            7615,
            "news.market",
            "f10.channel_news",
            json!({"news_scope": {"kind": "channel", "channel": 201}}),
            CollectionMode::Incremental,
        );
        new_task.max_pages = Some(5);
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let rpc = NewsMockRpc::default();
        let report =
            match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
                Ok(report) => report,
                Err(error) => panic!("news run failed: {error}"),
            };
        assert_eq!(report.status, "success");
        assert_eq!(report.rows, 1);
        assert_eq!(report.typed_rows, 1);
        assert_eq!(store.count_news_articles().unwrap_or(-1), 1);
        let state = store
            .get_dataset_state("news.market", "news:channel:201")
            .unwrap_or(None)
            .unwrap_or_else(|| panic!("dataset state must exist"));
        assert_eq!(state.status, "success");
        assert!(state.watermark.is_some());
        let checkpoints = store.list_checkpoints(report.run_id).unwrap_or_default();
        assert!(checkpoints.iter().any(|point| point.status == "success"));
        assert_eq!(
            rpc.calls
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .len(),
            2,
            "one data page plus one empty page"
        );
    }

    #[tokio::test]
    async fn news_task_without_a_scope_fails_before_any_call() {
        let store = store();
        let new_task = NewTask::new(
            "broken news",
            7615,
            "news.market",
            "f10.unknown_news",
            json!({}),
            CollectionMode::Incremental,
        );
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        let rpc = NewsMockRpc::default();
        match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
            Ok(_) => panic!("news task without a scope must not run"),
            Err(error) => assert!(matches!(error, CollectError::InvalidNewsScope { .. })),
        }
        assert!(rpc
            .calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty());
        let runs = store.recent_runs(1).unwrap_or_default();
        assert_eq!(runs.first().map(|run| run.status.as_str()), Some("failed"));
    }

    #[derive(Clone, Default)]
    struct F10NewsMockRpc {
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl Rpc for F10NewsMockRpc {
        fn call(&self, method: &str, params: Value) -> RpcFuture<'_> {
            let method = method.to_owned();
            let calls = Arc::clone(&self.calls);
            if let Ok(mut list) = calls.lock() {
                list.push(method.clone());
            }
            Box::pin(async move {
                match method.as_str() {
                    "f10.company_news" => {
                        let code = params["code"].as_str().unwrap_or_default();
                        let section = params["section"].as_str().unwrap_or("gsyj");
                        Ok(json!({
                            "entry": "CWServ.tdxf10_gg_gszx",
                            "request_body": {"Params": [code, section, "", "0", "1", "20"]},
                            "result_sets": [{"rows": [{
                                "T004": "买入",
                                "T009": "研究员",
                                "T012": "20260505",
                                "T011": 1629068,
                                "T039": "研报标题",
                                "ybdz": "附件标识"
                            }]}]
                        }))
                    }
                    "f10.cache_list" => {
                        let code = params["code"].as_str().unwrap_or_default();
                        let kind = params["kind"].as_str().unwrap_or("gg");
                        Ok(json!({
                            "entry": "CWSearch.tzx_rcache",
                            "request_body": {
                                "action": "get",
                                "key": format!("{kind}:0_{code}"),
                                "bin": "1",
                                "qsid": "tdx"
                            },
                            "result_sets": [{"rows": [{
                                "issue_date": "2026-05-26 00:00:00",
                                "title": "公告标题",
                                "tableid": "tb_gg_abg",
                                "rec_id": "1225329064",
                                "typecode": "0117",
                                "typename": "公告类型",
                                "url": "http://data.tdx.com.cn/tdxfiles/a.pdf",
                                "source": "交易所"
                            }]}]
                        }))
                    }
                    "f10.detail" => {
                        let detail_type = params["detail_type"].as_str().unwrap_or_default();
                        let record_id = params["record_id"].as_str().unwrap_or_default();
                        Ok(json!({
                            "entry": "CWServ.tdxf10_gg_idreq",
                            "request_body": {"Params": [detail_type, record_id]},
                            "result_sets": [{"rows": [{"Title": "点评标题", "Txt": "点评正文"}]}]
                        }))
                    }
                    _ => Ok(json!({})),
                }
            })
        }
    }

    #[tokio::test]
    async fn f10_company_news_cache_and_detail_tasks_use_the_f10_path() {
        let store = store();
        let rpc = F10NewsMockRpc::default();
        let mut tasks = Vec::new();
        for (dataset, method, params) in [
            (
                "f10.news",
                "f10.company_news",
                json!({"code": "000034", "section": "gsyj"}),
            ),
            (
                "f10.cache_list",
                "f10.cache_list",
                json!({"code": "000034", "kind": "gg"}),
            ),
            (
                "f10.detail",
                "f10.detail",
                json!({"detail_type": "cwfx", "record_id": "9001"}),
            ),
        ] {
            let new_task = NewTask::new(
                "f10 source",
                7615,
                dataset,
                method,
                params,
                CollectionMode::Full,
            );
            let id = match store.create_task(&new_task) {
                Ok(id) => id,
                Err(error) => panic!("create task: {error}"),
            };
            match run_task(Arc::clone(&store), rpc.clone(), id, RunOptions::default()).await {
                Ok(report) => assert_eq!(report.status, "success", "{method}"),
                Err(error) => panic!("{method} run failed: {error}"),
            }
            tasks.push(id);
        }
        assert_eq!(tasks.len(), 3);
        assert_eq!(
            rpc.calls
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_slice(),
            ["f10.company_news", "f10.cache_list", "f10.detail"]
        );
        let code = crate::api_stocks::normalize_code("000034").unwrap();
        let reports = store
            .list_stock_research_reports(&code, 10, 0)
            .unwrap_or_default();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].title.as_deref(), Some("研报标题"));
        assert_eq!(reports[0].detail_id.as_deref(), Some("1629068"));
        assert_eq!(reports[0].report_date.as_deref(), Some("2026-05-05"));
        let notices = store
            .list_stock_news_cache(&code, Some("gg"), None, None, 10, 0)
            .unwrap_or_default();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].rec_id.as_deref(), Some("1225329064"));
        assert_eq!(notices[0].source, "f10.cache_list:gg");
        let body = store
            .get_stock_detail_body("cwfx", "9001")
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("detail body must be stored"));
        assert_eq!(body.title.as_deref(), Some("点评标题"));
        assert_eq!(body.content.as_deref(), Some("点评正文"));
        assert_eq!(body.source, "f10.detail:cwfx");
    }
    #[derive(Clone)]
    struct MockSectorRpc {
        calls: Arc<Mutex<Vec<(String, Value)>>>,
        response: Value,
    }

    impl MockSectorRpc {
        fn new(response: Value) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                response,
            }
        }
    }

    impl SectorRpc for MockSectorRpc {
        fn call<'a>(
            &'a self,
            method: &'a str,
            params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, etdx_tools::rpc::RpcError>> + Send + 'a>>
        {
            self.calls
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((method.to_owned(), params));
            let response = self.response.clone();
            Box::pin(async move { Ok(response) })
        }
    }

    fn sector_test_context(rpc: MockSectorRpc) -> SectorExecutionContext {
        use etdx::sector::gate::{F10HistoryPolicy, ManualGateClock};
        use etdx::sector::SectorRatePolicy;
        let gate = Arc::new(SectorRateGate::new(SectorRatePolicy::for_test()));
        let limiter = Arc::new(F10HistoryLimiter::with_clock(
            F10HistoryPolicy {
                min_interval_ms: 300,
                jitter_percent: 0,
                daily_call_limit: 50,
            },
            Arc::new(ManualGateClock::new(Instant::now())),
        ));
        SectorExecutionContext::new(Arc::new(rpc), gate).with_f10_limiter(limiter)
    }

    fn sector_task(
        store: &Arc<Store>,
        dataset: &str,
        params: Value,
        mode: CollectionMode,
    ) -> CollectionTask {
        let new_task = NewTask::new("sector test", 7709, dataset, dataset, params, mode);
        let id = match store.create_task(&new_task) {
            Ok(id) => id,
            Err(error) => panic!("create task: {error}"),
        };
        match store.get_task(id) {
            Ok(Some(task)) => task,
            _ => panic!("task must exist"),
        }
    }

    #[tokio::test]
    async fn sector_flow_task_writes_typed_rows_and_checkpoint() {
        use etdx_store::{SectorCatalogRow, SectorFlowScope};
        let store = store();
        store
            .upsert_sector_catalog(&SectorCatalogRow {
                sector_id: "tdx:880472".to_owned(),
                source: "tdx".to_owned(),
                sector_code: "880472".to_owned(),
                sector_name: "证券".to_owned(),
                category: "board".to_owned(),
                level: None,
                parent_id: None,
                member_count: None,
                raw_json: None,
                fetched_at: "2026-12-23T00:00:00Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        let task = sector_task(
            &store,
            "sector.flow",
            json!({"source": "f10", "sector_ids": ["tdx:880472"]}),
            CollectionMode::Full,
        );
        let run_id = start_run(&store, &task, &RunOptions::default())
            .await
            .unwrap();
        let response = json!({"result_sets": [{"rows": [
            {"N001": 20261223, "N002": "板块", "N003": "880472", "N004": "证券", "N005": -983676674_i64, "N006": -2253107477_i64},
            {"N001": 20261223, "N002": "1", "N003": "600030", "N004": "中信证券", "N005": 12345.5}
        ]}]});
        let rpc = MockSectorRpc::new(response);
        let calls = Arc::clone(&rpc.calls);
        let context = sector_test_context(rpc);
        let report = execute_run_controlled_with_context(
            Arc::clone(&store),
            MockRpc::new(0),
            task.clone(),
            run_id,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            None,
            Some(context),
        )
        .await
        .unwrap();
        assert_eq!(report.status, "success");
        assert_eq!(report.succeeded, 1);
        assert_eq!(report.failed, 0);
        assert_eq!(report.typed_rows, 3);
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "f10.market_report");
        assert_eq!(calls[0].1["section"], "board_flow");
        assert_eq!(calls[0].1["arg"], "001_1");
        let sector_flows = store
            .list_sector_flows("tdx:880472", SectorFlowScope::Sector, None, None, 10)
            .unwrap();
        assert_eq!(sector_flows.len(), 1);
        assert_eq!(sector_flows[0].trade_date, "2026-12-23");
        assert_eq!(sector_flows[0].main_net, Some(-983676674.0));
        assert_eq!(sector_flows[0].amount_unit, "unknown");
        let member_flows = store
            .list_sector_flows("tdx:880472", SectorFlowScope::Member, None, None, 10)
            .unwrap();
        assert_eq!(member_flows.len(), 1);
        assert_eq!(member_flows[0].stock_code, "600030");
        let catalog = store.get_sector_catalog("tdx:880472").unwrap().unwrap();
        assert_eq!(catalog.sector_name, "证券");
        let checkpoints = store.list_checkpoints(run_id).unwrap();
        assert_eq!(checkpoints.len(), 1);
        assert_eq!(checkpoints[0].shard_key, "sector:tdx:880472");
        assert_eq!(checkpoints[0].status, "success");
    }

    #[tokio::test]
    async fn sector_task_without_context_fails_before_any_request() {
        let store = store();
        let task = sector_task(
            &store,
            "sector.snapshot",
            json!({"source": "f10", "sector_ids": ["tdx:880472"]}),
            CollectionMode::Full,
        );
        let run_id = start_run(&store, &task, &RunOptions::default())
            .await
            .unwrap();
        let rpc = MockRpc::new(0);
        let error = execute_run_controlled(
            Arc::clone(&store),
            rpc.clone(),
            task,
            run_id,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("SectorRpc execution context"));
        assert_eq!(rpc.calls(), 0);
    }

    #[tokio::test]
    async fn sector_f10_backfill_is_rejected_without_requests() {
        let store = store();
        let task = sector_task(
            &store,
            "sector.snapshot",
            json!({"source": "f10", "sector_ids": ["tdx:880472"], "date": "2026-12-20"}),
            CollectionMode::Backfill,
        );
        let run_id = start_run(&store, &task, &RunOptions::default())
            .await
            .unwrap();
        let rpc = MockSectorRpc::new(json!({}));
        let calls = Arc::clone(&rpc.calls);
        let context = sector_test_context(rpc);
        let error = execute_run_controlled_with_context(
            Arc::clone(&store),
            MockRpc::new(0),
            task,
            run_id,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            None,
            Some(context),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("sector_backfill_unsupported"));
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn sector_member_flow_expands_memberships() {
        use etdx_store::{SectorCatalogRow, SectorFlowScope, SectorMemberRow};
        let store = store();
        store
            .upsert_sector_catalog(&SectorCatalogRow {
                sector_id: "tdx:880472".to_owned(),
                source: "tdx".to_owned(),
                sector_code: "880472".to_owned(),
                sector_name: "证券".to_owned(),
                category: "board".to_owned(),
                level: None,
                parent_id: None,
                member_count: None,
                raw_json: None,
                fetched_at: "2026-12-23T00:00:00Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .replace_sector_members(
                "tdx:880472",
                "f10",
                &[SectorMemberRow {
                    sector_id: "tdx:880472".to_owned(),
                    stock_code: "600030".to_owned(),
                    stock_name: Some("中信证券".to_owned()),
                    exchange: Some("sh".to_owned()),
                    weight: None,
                    in_date: None,
                    source: "f10".to_owned(),
                    raw_json: None,
                    fetched_at: "2026-12-23T00:00:00Z".to_owned(),
                    run_id: None,
                }],
            )
            .unwrap();
        let task = sector_task(
            &store,
            "sector.member_flow",
            json!({"source": "money_flow.daily", "codes": ["600030"]}),
            CollectionMode::Full,
        );
        let run_id = start_run(&store, &task, &RunOptions::default())
            .await
            .unwrap();
        let response = json!({
            "sh600030": [
                {"date": "2026-12-23", "date_raw": 20261223, "main_net": -10.5, "main_ratio": 1.2, "main_super_large_net": -1.0, "main_large_net": -2.0, "main_medium_net": -3.0, "main_small_net": -4.0, "main_buy_net": 5.0}
            ]
        });
        let rpc = MockSectorRpc::new(response);
        let calls = Arc::clone(&rpc.calls);
        let context = sector_test_context(rpc);
        let report = execute_run_controlled_with_context(
            Arc::clone(&store),
            MockRpc::new(0),
            task,
            run_id,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            None,
            Some(context),
        )
        .await
        .unwrap();
        assert_eq!(report.status, "success");
        assert_eq!(report.typed_rows, 1);
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls[0].0, "money_flow.daily");
        assert_eq!(calls[0].1["codes"], json!(["600030"]));
        let flows = store
            .list_sector_flows("tdx:880472", SectorFlowScope::Member, None, None, 10)
            .unwrap();
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0].stock_code, "600030");
        assert_eq!(flows[0].source, "money_flow.daily");
        assert_eq!(flows[0].ratio_unit, "percentage_points");
        assert_eq!(flows[0].main_net, Some(-10.5));
    }

    #[test]
    fn transient_sector_cooldown_is_capped_at_sixty_seconds() {
        assert_eq!(
            transient_sector_cooldown(Duration::from_secs(1_800)),
            Duration::from_secs(60)
        );
        assert_eq!(
            transient_sector_cooldown(Duration::from_secs(30)),
            Duration::from_secs(30)
        );
    }
}

/// Executes one CNINFO announcement collection task. Pages are fetched
/// sequentially through the client's shared limiter; every page is upserted
/// before the next request so a pause/cancel never loses completed work.
async fn execute_cninfo_run(
    store: Arc<Store>,
    task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    shared_client: Option<etdx::cninfo::CninfoClient>,
) -> Result<RunReport, CollectError> {
    use etdx::cninfo::{CninfoAnnouncementQuery, CninfoCompanyQuery};
    use etdx_store::{CninfoAnnouncementRow, CninfoCompanyRow};

    let started = Instant::now();
    let fail = |message: String| CollectError::Cninfo(message);
    let code = match task
        .params
        .get("code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(code) => code.to_ascii_lowercase(),
        None => {
            let message = "cninfo task requires params.code".to_owned();
            finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
            let dataset = task.dataset.clone();
            let scope_key = "cninfo:unknown".to_owned();
            let msg = message.clone();
            let _ = tokio::task::spawn_blocking(move || {
                store.mark_dataset_failed(&dataset, &scope_key, run_id, &msg)
            })
            .await;
            return Err(fail(message));
        }
    };
    let client = match shared_client {
        Some(client) => client,
        None => match crate::server::cninfo_client_from_store(&store) {
            Ok(client) => client,
            Err(error) => {
                let message = format!("CNINFO client configuration failed: {error}");
                finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
                let dataset = task.dataset.clone();
                let scope_key = format!("cninfo:code:{code}");
                let msg = message.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    store.mark_dataset_failed(&dataset, &scope_key, run_id, &msg)
                })
                .await;
                return Err(fail(message));
            }
        },
    };
    let company = {
        let store = Arc::clone(&store);
        let lookup = code.clone();
        tokio::task::spawn_blocking(move || store.get_cninfo_company(&lookup))
            .await
            .map_err(|error| StoreError::Invalid(error.to_string()))??
    };
    let company = match company {
        Some(company) => company,
        None => {
            let search_client = client.clone();
            let search_code = code.clone();
            let companies = match tokio::task::spawn_blocking(move || {
                search_client.search_companies(
                    &CninfoCompanyQuery::new()
                        .with_keyword(&search_code)
                        .with_limit(10),
                    &etdx::OperationOptions::default(),
                )
            })
            .await
            .map_err(|error| StoreError::Invalid(error.to_string()))?
            {
                Ok(companies) => companies,
                Err(error) => {
                    let message = error.to_string();
                    finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
                    let dataset = task.dataset.clone();
                    let scope_key = format!("cninfo:code:{code}");
                    let msg = message.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        store.mark_dataset_failed(&dataset, &scope_key, run_id, &msg)
                    })
                    .await;
                    return Err(fail(message));
                }
            };
            let Some(found) = companies.iter().find(|item| item.code == code) else {
                let message = format!("CNINFO company not found for code {code}");
                finish(&store, run_id, RunStatus::Failed, 0, 0, Some(&message)).await?;
                let dataset = task.dataset.clone();
                let scope_key = format!("cninfo:code:{code}");
                let msg = message.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    store.mark_dataset_failed(&dataset, &scope_key, run_id, &msg)
                })
                .await;
                return Err(fail(message));
            };
            let row = CninfoCompanyRow {
                code: found.code.clone(),
                name: found.name.clone(),
                pinyin: found.pinyin.clone(),
                category: found.category.clone(),
                org_id: found.org_id.clone(),
                exchange: found.exchange.clone(),
                delisted: found.delisted,
                updated_at: String::new(),
            };
            let store_write = Arc::clone(&store);
            let save = row.clone();
            tokio::task::spawn_blocking(move || store_write.upsert_cninfo_company(&save))
                .await
                .map_err(|error| StoreError::Invalid(error.to_string()))??;
            row
        }
    };
    let mut company = company;
    if let Some(org_id) = task
        .params
        .get("org_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        company.org_id = org_id.to_owned();
    }
    if let Some(column) = task
        .params
        .get("column")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if matches!(column, "szse" | "sse" | "bj") {
            company.exchange = column.to_owned();
        }
    }
    let from = task.params.get("from").and_then(Value::as_str);
    let to = task.params.get("to").and_then(Value::as_str);
    let category = task.params.get("category").and_then(Value::as_str);
    let keyword = task
        .params
        .get("keyword")
        .or_else(|| task.params.get("q"))
        .and_then(Value::as_str);
    let page_size = task
        .params
        .get("page_size")
        .and_then(Value::as_i64)
        .unwrap_or(30)
        .clamp(1, 30) as u32;
    let max_pages = task
        .params
        .get("max_pages")
        .and_then(Value::as_i64)
        .or(task.max_pages)
        .unwrap_or(5)
        .clamp(1, 20) as u32;
    let scope_key = format!("cninfo:code:{code}");
    let dataset = task.dataset.clone();
    if dataset == "cninfo.irm" {
        return execute_cninfo_irm_run(
            store,
            task.clone(),
            run_id,
            cancel,
            pause,
            client.clone(),
            company.clone(),
            started,
        )
        .await;
    }
    if dataset == "cninfo.profile" {
        return execute_cninfo_profile_run(
            store,
            task.clone(),
            run_id,
            cancel,
            pause,
            client.clone(),
            company.clone(),
            started,
        )
        .await;
    }
    if dataset == "cninfo.datacenter" {
        return execute_cninfo_datacenter_run(
            store,
            task.clone(),
            run_id,
            cancel,
            pause,
            client.clone(),
            company.clone(),
            started,
        )
        .await;
    }
    let mut pages = 0_u32;
    let mut fetched = 0_usize;
    let mut inserted = 0_usize;
    let mut updated = 0_usize;
    let mut unchanged = 0_usize;
    let mut status = RunStatus::Success;
    let mut last_error: Option<String> = None;
    for page in 1..=max_pages {
        if cancel.load(Ordering::Relaxed) {
            status = RunStatus::Cancelled;
            last_error = Some("cancelled before the CNINFO feed finished".to_owned());
            break;
        }
        if pause.load(Ordering::Relaxed) {
            status = RunStatus::Paused;
            last_error = Some("paused between CNINFO pages; resume to continue".to_owned());
            break;
        }
        let mut query = CninfoAnnouncementQuery::new(company.code.clone(), company.org_id.clone())
            .with_page(page)
            .with_page_size(page_size);
        if !company.exchange.is_empty() {
            query = query.with_column(company.exchange.clone());
        }
        if let Some(from) = from.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_date_from(from);
        }
        if let Some(to) = to.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_date_to(to);
        }
        if let Some(category) = category.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_category(category);
        }
        if let Some(keyword) = keyword.map(str::trim).filter(|value| !value.is_empty()) {
            query = query.with_keyword(keyword);
        }
        let query_client = client.clone();
        let result = tokio::task::spawn_blocking(move || {
            query_client.query_announcements(&query, &etdx::OperationOptions::default())
        })
        .await;
        let mut result = match result {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
            Err(error) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
        };
        result
            .items
            .retain(|item| crate::api_cninfo::date_within(&item.published_at, from, to));
        pages += 1;
        fetched += result.items.len();
        let rows: Vec<CninfoAnnouncementRow> = result
            .items
            .iter()
            .map(|item| CninfoAnnouncementRow {
                announcement_id: item.announcement_id.clone(),
                code: item.code.clone(),
                sec_name: item.sec_name.clone(),
                org_id: item.org_id.clone(),
                title: item.title.clone(),
                published_at: item.published_at.clone(),
                timestamp_ms: item.timestamp_ms,
                category: item.category.clone(),
                column_id: item.column_id.clone(),
                page_column: item.page_column.clone(),
                announcement_type: item.announcement_type.clone(),
                pdf_url: item.pdf_url.clone(),
                detail_url: item.detail_url.clone(),
                adjunct_size: item.adjunct_size,
                adjunct_type: item.adjunct_type.clone(),
                content_hash: None,
                first_seen_at: String::new(),
                last_seen_at: String::new(),
                run_id: Some(run_id),
            })
            .collect();
        let store_write = Arc::clone(&store);
        let stats = match tokio::task::spawn_blocking(move || {
            store_write.upsert_cninfo_announcements(&rows)
        })
        .await
        {
            Ok(Ok(stats)) => stats,
            Ok(Err(error)) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
            Err(error) => {
                status = RunStatus::Failed;
                last_error = Some(error.to_string());
                break;
            }
        };
        inserted += stats.inserted;
        updated += stats.updated;
        unchanged += stats.unchanged;
        if !result.has_more || result.items.is_empty() {
            break;
        }
    }
    let rows = i64::try_from(fetched).unwrap_or(i64::MAX);
    finish(&store, run_id, status, rows, 0, last_error.as_deref()).await?;
    let store_write = Arc::clone(&store);
    let dataset_write = dataset.clone();
    let key_write = scope_key.clone();
    let error_write = last_error.clone();
    let write_status = status;
    tokio::task::spawn_blocking(move || -> Result<(), StoreError> {
        match write_status {
            RunStatus::Success => {
                store_write.mark_dataset_success(&dataset_write, &key_write, run_id, rows)?
            }
            RunStatus::Paused => {
                store_write.mark_dataset_paused(&dataset_write, &key_write, run_id)?
            }
            _ => store_write.mark_dataset_failed(
                &dataset_write,
                &key_write,
                run_id,
                error_write
                    .as_deref()
                    .unwrap_or("CNINFO run did not finish"),
            )?,
        }
        Ok(())
    })
    .await
    .map_err(|error| StoreError::Invalid(error.to_string()))??;
    let audit_store = Arc::clone(&store);
    let target = format!("dataset:{dataset}");
    let detail = json!({
        "scope_key": scope_key,
        "pages": pages,
        "items": fetched,
        "inserted": inserted,
        "updated": updated,
        "unchanged": unchanged,
        "status": status.as_str(),
        "error": last_error,
    });
    let _ = tokio::task::spawn_blocking(move || {
        audit_store.append_audit("system", "cninfo.collect", &target, &detail, None)
    })
    .await;
    let failed = usize::from(status == RunStatus::Failed);
    Ok(RunReport {
        run_id,
        task_id: task.id,
        status: status.as_str().to_owned(),
        shards: 1,
        succeeded: usize::from(status != RunStatus::Failed),
        failed,
        cancelled: status == RunStatus::Cancelled,
        rows,
        typed_rows: i64::try_from(inserted.saturating_add(updated)).unwrap_or(i64::MAX),
        bytes: 0,
        retries: 0,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        error: last_error,
    })
}
