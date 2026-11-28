//! Professional financial archives (`gpcwYYYYMMDD.zip`) sync.
//!
//! The calc server is a *different* host from the quote gateway used by
//! collection tasks, so this module opens its own client. Records are stored
//! positionally: the SDK exposes `Vec<WireFloat>` without field names, so this
//! module never invents column names.
//!
//! `store` schema v4 adds `financial_reports` (per stock, per report date, per
//! source archive) and `financial_archives` (what was downloaded, and whether
//! it worked).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eltdx::financial::{
    open_calc_client, CalcClientConfig, FinancialArchiveName, FinancialRecordsQuery,
};
use eltdx::{OperationOptions, TdxClient};
use eltdx_store::{Store, StoreError};
use thiserror::Error;

use crate::clock::{format_iso_utc, now_epoch};

/// Calc server used when the caller does not name one.
const DEFAULT_CALC_ENDPOINT: ([u8; 4], u16) = ([120, 76, 152, 87], 7709);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Newest-first fallback depth when the caller does not name an archive.
///
/// The calc server publishes placeholder archives for report periods that are
/// not out yet: they list fine but fail to parse. Falling back keeps a default
/// "sync latest" call useful, and every failure stays visible in
/// `financial_archives`.
const FALLBACK_DEPTH: usize = 4;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("client: {0}")]
    Client(#[from] eltdx::Error),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("no financial archive is available on the calc server")]
    NoArchive,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SyncReport {
    pub file: String,
    pub records: i64,
    pub reports: i64,
    pub field_count: Option<i64>,
    pub duration_ms: u64,
    /// Archives that were tried and rejected before this one succeeded.
    pub skipped: Vec<String>,
}

/// Downloads one archive (the newest parsable one when `file` is `None`) and
/// projects every record into `financial_reports`.
///
/// Blocking: callers run this inside `spawn_blocking`.
pub fn sync_archive(
    store: &Arc<Store>,
    endpoint: Option<SocketAddr>,
    file: Option<&str>,
) -> Result<SyncReport, SyncError> {
    let endpoint = endpoint.unwrap_or_else(|| SocketAddr::from(DEFAULT_CALC_ENDPOINT));
    let client = open_calc_client(&CalcClientConfig::new().with_endpoint(endpoint))?;

    let result = run(&client, store, file);
    let closed = client.close();

    match (result, closed) {
        (Ok(report), _) => Ok(report),
        (Err(error), _) => Err(error),
    }
}

fn run(
    client: &TdxClient,
    store: &Arc<Store>,
    file: Option<&str>,
) -> Result<SyncReport, SyncError> {
    let options = OperationOptions::default().with_timeout(REQUEST_TIMEOUT);
    // An explicit file is honoured as-is; only the implicit "latest" may fall back.
    let candidates: Vec<String> = match file {
        Some(name) => vec![leaf_of(name)],
        None => {
            let files = client.financial().list_archive_files(&options)?;
            let mut names: Vec<String> =
                files.iter().map(|info| leaf_of(info.filename())).collect();
            names.sort();
            names.dedup();
            names.reverse();
            names.truncate(FALLBACK_DEPTH);
            names
        }
    };

    let mut skipped: Vec<String> = Vec::new();
    let mut last_error: Option<SyncError> = None;
    for leaf in candidates {
        match ingest(client, store, &leaf, &options) {
            Ok(mut report) => {
                report.skipped = skipped;
                return Ok(report);
            }
            Err(error) => {
                last_error = Some(error);
                skipped.push(leaf);
            }
        }
    }
    Err(last_error.unwrap_or(SyncError::NoArchive))
}

/// Downloads, parses and stores one archive; failures are recorded before they
/// bubble up so the console never hides a broken archive.
fn ingest(
    client: &TdxClient,
    store: &Arc<Store>,
    leaf: &str,
    options: &OperationOptions,
) -> Result<SyncReport, SyncError> {
    let archive = FinancialArchiveName::new(leaf.to_owned())?;
    let started = Instant::now();
    let fetched_at = format_iso_utc(now_epoch());

    let records = match client
        .financial()
        .download_records(&FinancialRecordsQuery::new(archive), options)
    {
        Ok(records) => records,
        Err(error) => {
            let _ = store.record_financial_archive(
                leaf,
                0,
                0,
                None,
                "failed",
                Some(&error.to_string()),
                &fetched_at,
            );
            return Err(SyncError::Client(error));
        }
    };

    let rows = records.rows();
    let mut reports = 0_i64;
    let mut field_count: Option<i64> = None;
    for record in rows {
        let fields: Vec<f64> = record.fields().iter().map(|value| value.as_f64()).collect();
        if fields.is_empty() {
            continue;
        }
        let date = record
            .report_date()
            .map(|date| date.to_string())
            .unwrap_or_default();
        let count = i64::try_from(fields.len()).unwrap_or(i64::MAX);
        if field_count.is_none_or(|current| count > current) {
            field_count = Some(count);
        }
        store.upsert_financial_report(
            record.code(),
            i64::from(record.market_id()),
            &date,
            count,
            &fields,
            leaf,
            &fetched_at,
            None,
        )?;
        reports += 1;
    }

    let records_count = i64::try_from(rows.len()).unwrap_or(i64::MAX);
    store.record_financial_archive(
        leaf,
        records_count,
        reports,
        field_count,
        "success",
        None,
        &fetched_at,
    )?;

    Ok(SyncReport {
        file: leaf.to_owned(),
        records: records_count,
        reports,
        field_count,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        skipped: Vec::new(),
    })
}

/// The SDK takes a bounded remote leaf; archive listings may carry a directory.
fn leaf_of(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaf_strips_directories() {
        assert_eq!(leaf_of("tdxfin/gpcw20260331.zip"), "gpcw20260331.zip");
        assert_eq!(leaf_of("gpcw20260331.zip"), "gpcw20260331.zip");
        assert_eq!(leaf_of("tdxfin\\gpcw20260331.zip"), "gpcw20260331.zip");
    }

    #[test]
    fn default_endpoint_is_the_documented_calc_host() {
        let endpoint = SocketAddr::from(DEFAULT_CALC_ENDPOINT);
        assert_eq!(endpoint.to_string(), "120.76.152.87:7709");
    }
}
