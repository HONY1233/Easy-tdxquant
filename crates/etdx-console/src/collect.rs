//! Task execution: shard a collection task across codes, call the data plane
//! with per-request timeouts and retries, persist every payload, and close the
//! run with checkpoints plus dataset state.
//!
//! Scope of this slice: one gateway call per shard. Paging stays with the
//! dataset-specific collectors (news already has one); generic methods that
//! page must be modelled explicitly rather than guessed from a response shape,
//! so nothing here silently drops later pages.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use etdx_store::{
    CollectionMode, CollectionTask, NewPayload, RunStart, RunStatus, Store, StoreError,
};
use serde_json::{json, Value};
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
pub async fn execute_run_controlled<R: Rpc + Clone + 'static>(
    store: Arc<Store>,
    rpc: R,
    mut task: CollectionTask,
    run_id: i64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    resume_from: Option<i64>,
) -> Result<RunReport, CollectError> {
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
}
