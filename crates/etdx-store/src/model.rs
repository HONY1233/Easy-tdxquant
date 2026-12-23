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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewsStock {
    pub code: String,
    pub name: String,
    pub change_percent: Option<f64>,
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
    pub stocks: Vec<NewsStock>,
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
            stocks: Vec::new(),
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
    pub stocks: Vec<NewsStock>,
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

#[derive(Debug, Clone)]
pub struct NewsMediaCacheEntry {
    pub url_hash: String,
    pub url: String,
    pub content_type: String,
    pub byte_size: i64,
    pub data: Vec<u8>,
    pub fetched_at: String,
}

/// One day of market-wide facts, the only fact input for the market/effect
/// rule layer. Derived states never live here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketDailyFact {
    pub trade_date: String,
    pub up_count: Option<i64>,
    pub down_count: Option<i64>,
    pub limit_up_count: Option<i64>,
    pub limit_down_count: Option<i64>,
    pub broken_count: Option<i64>,
    /// Percentage points in [0, 100].
    pub broken_rate: Option<f64>,
    /// Ratios in [0, 1].
    pub promotion_1to2: Option<f64>,
    pub promotion_2to3: Option<f64>,
    /// Percentage points, e.g. 2.36 means +2.36%.
    pub prev_limit_premium: Option<f64>,
    pub prev_lianban_premium: Option<f64>,
    pub max_ladder_height: Option<i64>,
    pub big_loss_count: Option<i64>,
    /// Descriptive synthetic heat in [0, 100], not the original "market heat".
    pub heat_synthetic: Option<f64>,
    /// Turnover in trillions of CNY (万亿).
    pub turnover_wan_yi: Option<f64>,
    /// Shanghai Composite daily change in percentage points.
    pub index_pct: Option<f64>,
    pub data_version: String,
    pub source_run_ids: Option<String>,
    pub available_at: String,
    pub captured_at: String,
}

impl MarketDailyFact {
    /// Optional numeric fields that are required for a complete market/effect
    /// decision. Used by the decision layer to report gaps, not to invent data.
    pub fn missing_core_fields(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.up_count.is_none() {
            missing.push("up_count");
        }
        if self.down_count.is_none() {
            missing.push("down_count");
        }
        if self.limit_up_count.is_none() {
            missing.push("limit_up_count");
        }
        if self.limit_down_count.is_none() {
            missing.push("limit_down_count");
        }
        if self.broken_count.is_none() {
            missing.push("broken_count");
        }
        if self.broken_rate.is_none() {
            missing.push("broken_rate");
        }
        if self.prev_limit_premium.is_none() {
            missing.push("prev_limit_premium");
        }
        if self.prev_lianban_premium.is_none() {
            missing.push("prev_lianban_premium");
        }
        if self.max_ladder_height.is_none() {
            missing.push("max_ladder_height");
        }
        if self.big_loss_count.is_none() {
            missing.push("big_loss_count");
        }
        if self.turnover_wan_yi.is_none() {
            missing.push("turnover_wan_yi");
        }
        if self.index_pct.is_none() {
            missing.push("index_pct");
        }
        missing
    }
}

/// One day of T2 theme-layer facts (formal v1 column set).
///
/// Facts only: stage, water-level bucket and theme role are rule outputs and
/// must not be stored here. Amounts remain NULL when no verified source exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeDailyFact {
    pub trade_date: String,
    pub theme_code: String,
    pub theme_name: String,
    pub member_count: Option<i64>,
    pub limit_up_count: Option<i64>,
    pub lianban_count: Option<i64>,
    pub highest_ladder_level: Option<i64>,
    /// Seal amount in CNY (元).
    pub total_seal_amount: Option<f64>,
    /// Theme turnover in trillions of CNY (万亿).
    pub turnover_wan_yi: Option<f64>,
    pub limit_up_reason: Option<String>,
    pub data_version: String,
    pub source_run_ids: Option<String>,
    pub available_at: String,
    pub captured_at: String,
}

impl ThemeDailyFact {
    /// Optional numeric/source fields still missing for this row.
    pub fn missing_fields(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        for (name, present) in [
            ("member_count", self.member_count.is_some()),
            ("limit_up_count", self.limit_up_count.is_some()),
            ("lianban_count", self.lianban_count.is_some()),
            ("highest_ladder_level", self.highest_ladder_level.is_some()),
            ("total_seal_amount", self.total_seal_amount.is_some()),
            ("turnover_wan_yi", self.turnover_wan_yi.is_some()),
            ("limit_up_reason", self.limit_up_reason.is_some()),
        ] {
            if !present {
                missing.push(name);
            }
        }
        missing
    }
}

/// One day of T3 stock-limit facts mapped from ShortlineIndicator fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockLimitDailyFact {
    pub trade_date: String,
    pub code: String,
    /// Optional topic linkage for per-theme ladder rules (schema v22).
    pub theme_code: Option<String>,
    /// sealed / touched / none / unknown.
    pub limit_status: String,
    pub limit_streak: Option<i64>,
    pub ladder_level: Option<i64>,
    /// ShortlineIndicator.limit_up_count_in_stat_days.
    pub limit_up_count: Option<i64>,
    /// Current best-bid seal amount in CNY (元).
    pub seal_amount: Option<f64>,
    /// ShortlineIndicator.seal_to_float raw percentage value.
    pub seal_to_float: Option<f64>,
    pub year_limit_up_days: Option<i64>,
    /// same_day / previous_trading_day / stats_row_missing / stats_date_unaligned.
    pub alignment: Option<String>,
    pub data_version: String,
    pub source_run_ids: Option<String>,
    pub available_at: String,
    pub captured_at: String,
}

impl StockLimitDailyFact {
    pub fn missing_fields(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        for (name, present) in [
            ("theme_code", self.theme_code.is_some()),
            ("limit_streak", self.limit_streak.is_some()),
            ("ladder_level", self.ladder_level.is_some()),
            ("limit_up_count", self.limit_up_count.is_some()),
            ("seal_amount", self.seal_amount.is_some()),
            ("seal_to_float", self.seal_to_float.is_some()),
            ("year_limit_up_days", self.year_limit_up_days.is_some()),
            ("alignment", self.alignment.is_some()),
        ] {
            if !present {
                missing.push(name);
            }
        }
        missing
    }
}

/// One day of T4 100-day-new-high leader facts per board (provisional).
///
/// The four cluster labels (attack/defensive/etc.) are dynamic rule outputs
/// and are never persisted in this table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewHighLeaderDailyFact {
    pub trade_date: String,
    pub board_code: String,
    pub board_name: String,
    pub new_high_member_count: Option<i64>,
    /// Board turnover in trillions of CNY (万亿).
    pub turnover_wan_yi: Option<f64>,
    pub leader_code: Option<String>,
    pub leader_name: Option<String>,
    pub data_version: String,
    pub source_run_ids: Option<String>,
    pub available_at: String,
    pub captured_at: String,
}

impl NewHighLeaderDailyFact {
    pub fn missing_fields(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        for (name, present) in [
            (
                "new_high_member_count",
                self.new_high_member_count.is_some(),
            ),
            ("turnover_wan_yi", self.turnover_wan_yi.is_some()),
            ("leader_code", self.leader_code.is_some()),
            ("leader_name", self.leader_name.is_some()),
        ] {
            if !present {
                missing.push(name);
            }
        }
        missing
    }
}

/// One P1 research/explanation run. It reads a deterministic decision; it
/// never writes facts or rule state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearchRun {
    pub id: i64,
    pub trade_date: String,
    pub decision_digest: String,
    pub facts_digest: String,
    pub rule_version: String,
    pub param_version: String,
    pub provider: String,
    pub status: String,
    pub idempotency_key: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearchStep {
    pub id: i64,
    pub run_id: i64,
    pub seq: i64,
    pub kind: String,
    pub status: String,
    pub summary: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearchReport {
    pub id: i64,
    pub run_id: i64,
    pub trade_date: String,
    pub decision_digest: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub disclaimer: String,
    pub created_at: String,
}

/// One explanation claim with explicit citations and validator verdict. Claim
/// types are deliberately limited to explanation/research categories; there is
/// no "recommendation", "target price", "stop loss" or "order" type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearchClaim {
    pub id: i64,
    pub run_id: i64,
    pub report_id: i64,
    pub seq: i64,
    pub claim_type: String,
    pub text: String,
    pub citations_json: String,
    pub verdict: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearchToolCall {
    pub id: i64,
    pub run_id: i64,
    pub seq: i64,
    pub tool: String,
    pub args_json: String,
    pub result_digest: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewResearchRun {
    pub trade_date: String,
    pub decision_digest: String,
    pub facts_digest: String,
    pub rule_version: String,
    pub param_version: String,
    pub provider: String,
    pub status: String,
    pub idempotency_key: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewResearchStep {
    pub seq: i64,
    pub kind: String,
    pub status: String,
    pub summary: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewResearchReport {
    pub trade_date: String,
    pub decision_digest: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub disclaimer: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewResearchClaim {
    pub seq: i64,
    pub claim_type: String,
    pub text: String,
    pub citations_json: String,
    pub verdict: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewResearchToolCall {
    pub seq: i64,
    pub tool: String,
    pub args_json: String,
    pub result_digest: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub created_at: String,
}

/// Atomic append bundle for one research run.
#[derive(Debug, Clone)]
pub struct NewResearchBundle {
    pub run: NewResearchRun,
    pub steps: Vec<NewResearchStep>,
    pub report: NewResearchReport,
    pub claims: Vec<NewResearchClaim>,
    pub tool_calls: Vec<NewResearchToolCall>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionReplay {
    pub id: i64,
    pub from_date: String,
    pub to_date: String,
    pub pre_registration: String,
    pub rule_version: String,
    pub param_version: String,
    pub result_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewDecisionReplay {
    pub from_date: String,
    pub to_date: String,
    pub pre_registration: String,
    pub rule_version: String,
    pub param_version: String,
    pub result_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionBrief {
    pub id: i64,
    pub kind: String,
    pub brief_date: String,
    pub decision_trade_date: String,
    pub rule_version: String,
    pub param_version: String,
    pub title: String,
    pub body: String,
    pub disclaimer: String,
    pub source: String,
    pub provider: String,
    pub citations: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewDecisionBrief {
    pub kind: String,
    pub brief_date: String,
    pub decision_trade_date: String,
    pub rule_version: String,
    pub param_version: String,
    pub title: String,
    pub body: String,
    pub disclaimer: String,
    pub source: String,
    pub provider: String,
    pub citations_json: String,
    pub created_at: String,
}

/// Metadata-only record of one optional external model call. Prompt text, API
/// keys and model responses are deliberately absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LlmCallLog {
    pub id: i64,
    pub task: String,
    pub provider: String,
    pub model: String,
    pub prompt_version: String,
    pub status: String,
    pub error_code: Option<String>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub duration_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewLlmCallLog {
    pub task: String,
    pub provider: String,
    pub model: String,
    pub prompt_version: String,
    pub status: String,
    pub error_code: Option<String>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub duration_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LlmUsage {
    pub calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaperPosition {
    pub id: i64,
    pub trade_date: String,
    pub code: String,
    pub name: String,
    pub theme: String,
    pub weight_pct: f64,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NewPaperPosition {
    pub trade_date: String,
    pub code: String,
    pub name: String,
    pub theme: String,
    pub weight_pct: f64,
    pub note: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct PaperPositionUpdate {
    pub id: i64,
    pub trade_date: String,
    pub code: String,
    pub name: String,
    pub theme: String,
    pub weight_pct: f64,
    pub note: String,
    pub updated_at: String,
}

/// Normalized stock profile projected from F10 / corporate finance data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockProfileRow {
    pub code: String,
    pub name: Option<String>,
    pub market: Option<String>,
    pub industry_code: Option<i64>,
    pub industry_name: Option<String>,
    pub province_code: Option<i64>,
    pub ipo_date: Option<String>,
    pub total_shares: Option<f64>,
    pub float_shares: Option<f64>,
    pub shareholders: Option<i64>,
    pub stock_type: Option<String>,
    pub themes_json: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized stock financial period descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockFinancialPeriodRow {
    pub code: String,
    pub report_date: String,
    pub period_type: String,
    pub announced_at: Option<String>,
    pub available_at: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One named financial metric for a stock period and source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockFinancialMetricRow {
    pub code: String,
    pub report_date: String,
    pub period_type: String,
    pub metric_key: String,
    pub value_num: Option<f64>,
    pub value_text: Option<String>,
    pub unit: Option<String>,
    pub source: String,
    pub source_field: Option<String>,
    pub normalizer_version: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One stock valuation snapshot proxied from F10 valuation history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockValuationSnapshotRow {
    pub code: String,
    pub as_of_date: String,
    pub pe_ttm: Option<f64>,
    pub pe_percentile: Option<f64>,
    pub pb_mrq: Option<f64>,
    pub pb_percentile: Option<f64>,
    pub pcf_ttm: Option<f64>,
    pub ps_ttm: Option<f64>,
    pub peg: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized cell from an F10 financial statement row. `field_label`
/// comes only from validated field dictionaries; `unit` stays NULL because
/// labels alone do not establish a numeric currency/scale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockFinancialStatementRow {
    pub code: String,
    pub report_date: String,
    pub report_type: String,
    pub industry_template: i64,
    pub field_key: String,
    pub field_label: Option<String>,
    pub field_note: Option<String>,
    pub value_num: Option<f64>,
    pub value_text: Option<String>,
    pub unit: Option<String>,
    pub source: String,
    pub normalizer_version: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One share-capital snapshot from F10 capital structure (`structure`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockShareCapitalRow {
    pub code: String,
    pub as_of_date: String,
    pub total_shares: Option<f64>,
    pub circulating_shares: Option<f64>,
    pub restricted_shares: Option<f64>,
    pub a_shares: Option<f64>,
    pub unrestricted_circulating: Option<f64>,
    pub circulating_total: Option<f64>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One shareholder-count history point from F10 shareholder research.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockShareholderCountRow {
    pub code: String,
    pub report_date: String,
    pub shareholder_count: Option<f64>,
    pub avg_shares: Option<f64>,
    pub shareholders_change_pct: Option<f64>,
    pub avg_shares_change_pct: Option<f64>,
    pub avg_market_value_wan: Option<f64>,
    pub shareholders_change: Option<f64>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One dividend plan row from F10 dividend/financing (`fh`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockDividendRow {
    pub code: String,
    pub report_date: String,
    pub board_date: String,
    pub plan_text: Option<String>,
    pub eps: Option<f64>,
    pub roe_weighted: Option<f64>,
    pub record_date: Option<String>,
    pub ex_dividend_date: Option<String>,
    pub progress: Option<String>,
    pub progress_code: Option<String>,
    pub payout_ratio: Option<f64>,
    pub distribution_target: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized main-business composition row (revenue/cost/margin by
/// industry, product or region) from F10 business analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockBusinessCompositionRow {
    pub code: String,
    pub report_date: String,
    pub category: String,
    pub sequence: String,
    pub item_name: String,
    pub revenue: Option<f64>,
    pub revenue_share_pct: Option<f64>,
    pub cost: Option<f64>,
    pub cost_share_pct: Option<f64>,
    pub gross_profit: Option<f64>,
    pub profit_share_pct: Option<f64>,
    pub gross_margin_pct: Option<f64>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized share-capital change row from F10 capital structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockCapitalChangeRow {
    pub code: String,
    pub change_date: String,
    pub total_shares_after: Option<f64>,
    pub total_shares_before: Option<f64>,
    pub change_shares: Option<f64>,
    pub change_pct: Option<f64>,
    pub reason_code: String,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized share-buyback row from F10 capital structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockBuybackRow {
    pub code: String,
    pub latest_announcement_date: String,
    pub first_announcement_date: String,
    pub progress: Option<String>,
    pub repurchased_shares: Option<f64>,
    pub repurchased_share_pct: Option<f64>,
    pub avg_price: Option<f64>,
    pub planned_amount_cap: Option<f64>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub purpose: Option<String>,
    pub latest_close_price: Option<f64>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized restricted-share listing summary from F10 capital structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockRestrictedListingRow {
    pub code: String,
    pub unlock_date: String,
    pub announcement_date: Option<String>,
    pub start_date: Option<String>,
    pub unlock_shares: Option<f64>,
    pub unlock_shares_wan: Option<f64>,
    pub unlock_market_value_wan: Option<f64>,
    pub query_date: Option<String>,
    pub status: Option<String>,
    pub share_source: String,
    pub price: Option<f64>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized restricted-share unlock detail row (per shareholder).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockRestrictedDetailRow {
    pub code: String,
    pub unlock_date: String,
    pub shareholder_name: String,
    pub unlock_quantity: Option<f64>,
    pub announcement_date: Option<String>,
    pub reason: Option<String>,
    pub query_date: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized controller/actual-controller row from F10 shareholder research.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockControllerRow {
    pub code: String,
    pub report_date: String,
    pub controlling_shareholder: Option<String>,
    pub actual_controller: Option<String>,
    pub ultimate_controller: Option<String>,
    pub controlling_share_pct: Option<f64>,
    pub controlling_total_pct: Option<f64>,
    pub controlling_shares: Option<f64>,
    pub control_chain: Option<String>,
    pub control_chain_detail: Option<String>,
    pub controller_summary: Option<String>,
    pub company_full_name: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized top-shareholder row from F10 shareholder research (`top`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockTopShareholderRow {
    pub code: String,
    pub report_date: String,
    pub shareholder_name: String,
    pub rank: String,
    pub shares: Option<f64>,
    pub holding_pct: Option<f64>,
    pub share_nature: Option<String>,
    pub shareholder_type: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized major-shareholder change row from F10 shareholder research.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockShareholderChangeRow {
    pub code: String,
    pub start_date: String,
    pub end_date: String,
    pub shareholder_name: String,
    pub avg_price: Option<f64>,
    pub change_shares: Option<f64>,
    pub shares_after: Option<f64>,
    pub change_method: String,
    pub identity: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}

/// One normalized shareholder change-plan row from F10 shareholder research.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockShareholderChangePlanRow {
    pub code: String,
    pub latest_announcement_date: String,
    pub shareholder_name: String,
    pub detail_record_id: String,
    pub direction: Option<String>,
    pub shareholder_identity: Option<String>,
    pub planned_max_shares: Option<f64>,
    pub planned_max_pct: Option<f64>,
    pub planned_max_amount: Option<f64>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub progress: Option<String>,
    pub source: String,
    pub fetched_at: String,
    pub run_id: Option<i64>,
}
