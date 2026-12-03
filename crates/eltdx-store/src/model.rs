use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::StoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionMode {
    Full,
    Incremental,
    Backfill,
    Refresh,
}

impl CollectionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Incremental => "incremental",
            Self::Backfill => "backfill",
            Self::Refresh => "refresh",
        }
    }
}

impl FromStr for CollectionMode {
    type Err = StoreError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "full" => Ok(Self::Full),
            "incremental" => Ok(Self::Incremental),
            "backfill" => Ok(Self::Backfill),
            "refresh" => Ok(Self::Refresh),
            other => Err(StoreError::Invalid(format!(
                "unknown collection mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Success,
    Failed,
    Cancelled,
    Paused,
}

impl RunStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Paused => "paused",
        }
    }
}

impl FromStr for RunStatus {
    type Err = StoreError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "running" => Ok(Self::Running),
            "success" => Ok(Self::Success),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "paused" => Ok(Self::Paused),
            other => Err(StoreError::Invalid(format!("unknown run status: {other}"))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewTask {
    pub name: String,
    pub port: u16,
    pub dataset: String,
    pub method: String,
    pub params: Value,
    pub mode: CollectionMode,
    pub watermark_type: Option<String>,
    pub overlap_days: i64,
    pub shard_size: i64,
    pub max_pages: Option<i64>,
    pub max_records: Option<i64>,
    pub schedule_kind: String,
    pub schedule_expr: Option<String>,
    pub timeout_ms: i64,
    pub retry: i64,
    pub concurrency: i64,
    pub retention_days: Option<i64>,
}

impl NewTask {
    pub fn new(
        name: impl Into<String>,
        port: u16,
        dataset: impl Into<String>,
        method: impl Into<String>,
        params: Value,
        mode: CollectionMode,
    ) -> Self {
        Self {
            name: name.into(),
            port,
            dataset: dataset.into(),
            method: method.into(),
            params,
            mode,
            watermark_type: None,
            overlap_days: 0,
            // 50 symbols take ~2.9 s on one connection while 100 take ~5.9 s,
            // against the gateway's 8 s request deadline. Halving the shard
            // costs nothing in total time (the per-symbol cost dominates) and
            // keeps every shard well clear of the deadline.
            shard_size: 50,
            max_pages: None,
            max_records: None,
            schedule_kind: "manual".to_owned(),
            schedule_expr: None,
            // Above the gateway's 8 s request deadline so a console timeout
            // never masks the real gateway error.
            timeout_ms: 10_000,
            retry: 2,
            concurrency: 1,
            retention_days: None,
        }
    }
}

/// The caller-supplied half of a `collection_runs` row.
///
/// `begin_run` took eight positional parameters, three of them `Option<&str>`
/// with identical types: a swapped `range_start`/`range_end` compiled and
/// silently recorded the run against the wrong window. Grouping them makes the
/// call site name what it is passing.
#[derive(Debug, Clone, Copy)]
pub struct RunStart<'a> {
    pub task_id: i64,
    pub trigger: &'a str,
    pub mode: CollectionMode,
    pub range_start: Option<&'a str>,
    pub range_end: Option<&'a str>,
    pub watermark_before: Option<&'a str>,
    pub resumed_from: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CollectionTask {
    pub id: i64,
    pub name: String,
    pub port: u16,
    pub dataset: String,
    pub method: String,
    pub params: Value,
    pub mode: CollectionMode,
    pub watermark_type: Option<String>,
    pub overlap_days: i64,
    pub shard_size: i64,
    pub max_pages: Option<i64>,
    pub max_records: Option<i64>,
    pub schedule_kind: String,
    pub schedule_expr: Option<String>,
    pub enabled: bool,
    pub timeout_ms: i64,
    pub retry: i64,
    pub concurrency: i64,
    pub retention_days: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

/// One dataset's stored rows for a single security.
///
/// Powers the "我的数据" page: what exists, how much, and how far it spans.
/// `to` is the newest date/timestamp the dataset has for this code.
#[derive(Debug, Clone, Serialize)]
pub struct SymbolDataset {
    pub key: String,
    pub label: String,
    pub rows: i64,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// One bar of market-wide completeness: how many symbols this table covers.
#[derive(Debug, Clone, Serialize)]
pub struct CoverageBar {
    pub key: String,
    pub label: String,
    pub present: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DatasetState {
    pub dataset: String,
    pub scope_key: String,
    pub watermark: Option<String>,
    pub last_full_at: Option<String>,
    pub last_incremental_at: Option<String>,
    pub last_run_id: Option<i64>,
    /// One of `idle`, `running`, `success`, `failed`. Enforced by a trigger.
    pub status: String,
    pub rows: i64,
    /// Set on every attempt, successful or not. This is the column that
    /// separates "never tried" from "tried and failed".
    pub last_attempt_at: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: i64,
    pub updated_at: String,
}

/// The freshness contract for one dataset family.
///
/// Chosen by longest matching prefix of `dataset`, falling back to `default`,
/// so adding a dataset never leaves it without an expectation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetExpectation {
    pub dataset_prefix: String,
    pub max_lag_hours: i64,
    pub stale_lag_hours: i64,
}

/// One row of the data-driven classification rule table.
#[derive(Debug, Clone)]
pub struct ClassifyRule {
    pub id: i64,
    pub category: String,
    /// `ann`, `news`, or `any`.
    pub applies_to: String,
    pub pattern: String,
    pub weight: f64,
    pub priority: i64,
    pub rule_version: String,
}

/// An article waiting to be classified.
#[derive(Debug, Clone)]
pub struct ClassifyTarget {
    pub id: i64,
    pub dataset: String,
    pub title: String,
    pub summary: Option<String>,
}

/// The classifier's verdict for one article.
#[derive(Debug, Clone)]
pub struct Classification {
    pub article_id: i64,
    pub category: String,
    pub importance: i64,
    pub sentiment: Option<i64>,
    pub confidence: f64,
    /// Secondary labels, highest score first, excluding the primary category.
    pub tags: Vec<(String, f64)>,
}

/// One entry of the classification dictionary.
#[derive(Debug, Clone, Serialize)]
pub struct NewsCategory {
    pub code: String,
    pub parent: Option<String>,
    pub name: String,
    pub level: i64,
    pub applies_to: String,
}

/// One version of a daily bar, with the window during which it was current.
///
/// `known_to` is `NULL` for the version that is still current. A chain of these
/// is the audit trail behind "why does the chart look different from last week".
#[derive(Debug, Clone, Serialize)]
pub struct KlineVersion {
    pub code: String,
    pub period: String,
    pub adjust: String,
    pub trade_date: String,
    pub known_from: String,
    pub known_to: Option<String>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub volume: Option<f64>,
    pub amount: Option<f64>,
    pub run_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub run_id: i64,
    pub shard_key: String,
    pub cursor: Value,
    pub status: String,
    pub rows: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunSummary {
    pub id: i64,
    pub task_id: i64,
    pub trigger: String,
    pub mode: String,
    pub status: String,
    pub rows: i64,
    pub bytes: i64,
    pub pages: i64,
    /// Shard count captured when the run opened. `None` on rows written before
    /// schema v6; readers fall back to deriving it from the task definition.
    pub total_shards: Option<i64>,
    pub watermark_before: Option<String>,
    pub watermark_after: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PayloadRow {
    pub id: i64,
    pub dataset: String,
    pub code: String,
    pub trade_date: String,
    pub fetched_at: String,
    pub bytes: i64,
    pub run_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct KlineRow {
    pub code: String,
    pub source: String,
    pub period: String,
    pub adjust: String,
    pub trade_date: String,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub volume: Option<f64>,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuoteSnapshotRow {
    pub code: String,
    pub ts: String,
    pub price: Option<f64>,
    pub pre_close: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub volume: Option<f64>,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MinuteRow {
    pub code: String,
    pub trade_date: String,
    pub minute: String,
    pub price: Option<f64>,
    pub volume: Option<f64>,
    pub amount: Option<f64>,
    pub avg_price: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TickRow {
    pub code: String,
    pub trade_date: String,
    pub seq: i64,
    pub time: Option<String>,
    pub price: Option<f64>,
    pub volume: Option<f64>,
    pub side: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct F10Row {
    pub code: String,
    pub entry: String,
    pub section: String,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FinancialSnapshotRow {
    pub code: String,
    pub updated_date: String,
    pub ipo_date: Option<String>,
    /// 元/股
    pub eps: Option<f64>,
    /// 元/股
    pub bvps: Option<f64>,
    /// 元
    pub total_assets: Option<f64>,
    /// 元
    pub net_assets: Option<f64>,
    /// 元
    pub revenue: Option<f64>,
    /// 元
    pub net_profit: Option<f64>,
    /// 元
    pub operating_profit: Option<f64>,
    /// 股
    pub total_shares: Option<f64>,
    /// 股
    pub float_shares: Option<f64>,
    pub shareholders: Option<i64>,
    pub province_code: Option<i64>,
    pub industry_code: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CapitalChangeRow {
    pub code: String,
    pub change_date: String,
    pub category: i64,
    pub category_name: Option<String>,
    /// 四个业务值，含义随 `category` 变化（见文档「股本变迁」类别表）。
    pub c1: Option<f64>,
    pub c2: Option<f64>,
    pub c3: Option<f64>,
    pub c4: Option<f64>,
}

/// 专业财报（gpcw 归档）的一条记录。
///
/// `fields` 是归档里的位置化字段数组：SDK 只暴露 `Vec<WireFloat>`，没有字段名，
/// 因此这里原样保存，不构造列名。
#[derive(Debug, Clone, Serialize)]
pub struct FinancialReportRow {
    pub code: String,
    pub market_id: i64,
    pub report_date: String,
    pub field_count: i64,
    pub source_file: String,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FinancialArchiveRow {
    pub filename: String,
    pub records: i64,
    pub reports: i64,
    pub field_count: Option<i64>,
    pub status: String,
    pub error: Option<String>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpToolState {
    pub tool_name: String,
    pub enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpCallRow {
    pub id: i64,
    pub tool: String,
    pub params_digest: String,
    pub started_at: String,
    pub duration_ms: i64,
    pub ok: bool,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    pub id: i64,
    pub ts: String,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub detail: Value,
    pub ip: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeEntry {
    pub seq: i64,
    pub dataset: String,
    pub scope_key: String,
    pub op: String,
    pub row_key: String,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewsChannel {
    pub source: String,
    pub channel_id: i64,
    pub name: String,
    pub group_name: Option<String>,
    pub enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NewsArticleInput {
    pub dataset: String,
    pub source: String,
    pub scope_type: String,
    pub scope_key: String,
    pub code: Option<String>,
    pub channel_id: Option<i64>,
    pub kind: String,
    pub rec_id: String,
    pub article_key: String,
    pub title: String,
    pub published_at: Option<String>,
    pub summary: Option<String>,
    pub info_src: Option<String>,
    pub url: Option<String>,
    pub attach_file: Option<String>,
    pub is_research: bool,
    pub content_hash: Option<String>,
    pub run_id: Option<i64>,
}

impl NewsArticleInput {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dataset: impl Into<String>,
        source: impl Into<String>,
        scope_type: impl Into<String>,
        scope_key: impl Into<String>,
        kind: impl Into<String>,
        rec_id: impl Into<String>,
        article_key: impl Into<String>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            dataset: dataset.into(),
            source: source.into(),
            scope_type: scope_type.into(),
            scope_key: scope_key.into(),
            code: None,
            channel_id: None,
            kind: kind.into(),
            rec_id: rec_id.into(),
            article_key: article_key.into(),
            title: title.into(),
            published_at: None,
            summary: None,
            info_src: None,
            url: None,
            attach_file: None,
            is_research: false,
            content_hash: None,
            run_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NewsArticle {
    pub id: i64,
    pub dataset: String,
    pub source: String,
    pub scope_type: String,
    pub scope_key: String,
    pub code: Option<String>,
    pub channel_id: Option<i64>,
    pub kind: String,
    pub rec_id: String,
    pub article_key: String,
    pub title: String,
    pub published_at: Option<String>,
    pub summary: Option<String>,
    pub info_src: Option<String>,
    pub url: Option<String>,
    pub attach_file: Option<String>,
    pub is_research: bool,
    pub content_hash: Option<String>,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub run_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NewsBody {
    pub article_id: i64,
    pub detail_type: String,
    pub content: String,
    pub content_hash: Option<String>,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}
