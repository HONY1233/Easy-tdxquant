//! Read-only accounting types for the offline maintenance tool.
//!
//! Kept in the store crate rather than the tool because every number here comes
//! from a query the store already owns; the tool only formats them. Splitting
//! them out also keeps `Store` from growing a "reporting" surface that business
//! code would be tempted to call from a request handler.
//!
//! All figures are *measured*, never estimated. The one thing worse than no
//! capacity report is a report that quietly guesses: an operator who plans a
//! migration around a fabricated free-space number finds out too late.

use serde::Serialize;

/// On-disk footprint of one schema object, from `dbstat`.
///
/// `dbstat` reports pages, not bytes, and a page is the real unit SQLite
/// allocates — so `bytes` here is `pages * page_size` and matches what `du`
/// will say, unlike a sum of `length(column)`.
#[derive(Debug, Clone, Serialize)]
pub struct TableFootprint {
    pub name: String,
    /// `table`, `index`, or `view`. Views cost nothing and are listed only so
    /// "why is this table missing from the report" never comes up.
    pub kind: String,
    pub pages: i64,
    pub bytes: i64,
}

/// Whole-file page accounting.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct PageStats {
    pub page_size: i64,
    pub page_count: i64,
    /// Pages already free inside the file. These are what `VACUUM` (and, with
    /// `auto_vacuum=INCREMENTAL`, `incremental_vacuum`) can hand back.
    pub freelist_count: i64,
    /// 0 = none, 1 = full, 2 = incremental.
    pub auto_vacuum: i64,
}

impl PageStats {
    #[must_use]
    pub fn file_bytes(&self) -> i64 {
        self.page_size.saturating_mul(self.page_count)
    }

    #[must_use]
    pub fn reclaimable_bytes(&self) -> i64 {
        self.page_size.saturating_mul(self.freelist_count)
    }
}

/// Payload compression coverage.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct PayloadStats {
    pub rows: i64,
    pub compressed_rows: i64,
    /// Rows that have not been evaluated yet. `payload_raw_bytes IS NULL` is
    /// the marker for "never looked at"; a row that was tried and did not
    /// shrink gets the column stamped but stays `payload_enc = 0`, so it drops
    /// out of this count instead of being retried on every pass forever.
    pub pending_rows: i64,
    /// Bytes actually stored for compressed rows.
    pub packed_bytes: i64,
    /// What those same rows would occupy uncompressed.
    pub logical_bytes: i64,
}

impl PayloadStats {
    /// Measured ratio, not a projection. `None` when nothing is compressed yet,
    /// which the caller must render as "—" rather than as a 1.0x that looks
    /// like a failed optimisation.
    #[must_use]
    pub fn ratio(&self) -> Option<f64> {
        if self.packed_bytes <= 0 || self.logical_bytes <= 0 {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        Some(self.logical_bytes as f64 / self.packed_bytes as f64)
    }
}

/// Outcome of one `compress` batch.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct CompressProgress {
    /// Rows examined in this batch.
    pub scanned: i64,
    /// Rows actually rewritten.
    pub converted: i64,
    /// Rows left as text because compression did not shrink them.
    pub skipped: i64,
    pub bytes_before: i64,
    pub bytes_after: i64,
}
