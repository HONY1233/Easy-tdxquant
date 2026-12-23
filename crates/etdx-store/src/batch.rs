//! Transaction scope for multi-table writes.
//!
//! One shard of a collection produces three artifacts that form a single
//! business unit: the raw payload, the typed projection of that payload, and
//! the checkpoint marking the shard as done. Written through separate
//! autocommit statements, a failure halfway leaves typed rows belonging to no
//! completed shard, and no marker exists to tell recovery whether the batch is
//! whole. [`Batch`] puts all three on one transaction so a failure rolls back
//! the entire shard.
//!
//! # Rules for callers
//!
//! A `Batch` borrows the store's writer connection. Calling `Store::upsert_*`
//! from inside a `write_batch` closure would take the same lock a second time
//! and deadlock — use the `Batch` methods only. The typed writers therefore
//! live here as `write_*` functions and `Store` delegates to them, so each
//! upsert statement has exactly one definition.

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::error::StoreError;
use crate::model::{
    CapitalChangeRow, FinancialSnapshotRow, KlineRow, MarketDailyFact, MinuteRow,
    NewHighLeaderDailyFact, QuoteSnapshotRow, StockBusinessCompositionRow, StockBuybackRow,
    StockCapitalChangeRow, StockDividendRow, StockFinancialMetricRow, StockFinancialPeriodRow,
    StockFinancialStatementRow, StockLimitDailyFact, StockProfileRow, StockRestrictedDetailRow,
    StockRestrictedListingRow, StockShareCapitalRow, StockShareholderCountRow,
    StockValuationSnapshotRow, ThemeDailyFact, TickRow,
};
use crate::store::Result;

const SQL_PAYLOAD: &str =
    "INSERT INTO collected_payloads(run_id, port, dataset, code, trade_date, \
     params_hash, payload_json, payload_enc, payload_raw_bytes, fetched_at) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
     ON CONFLICT(dataset, code, trade_date, params_hash) DO UPDATE SET \
     run_id = excluded.run_id, port = excluded.port, payload_json = excluded.payload_json, \
     payload_enc = excluded.payload_enc, payload_raw_bytes = excluded.payload_raw_bytes, \
     fetched_at = excluded.fetched_at";

/// Bitemporal write, three-way.
///
/// `kline_bars` is a view over `kline_bars_v2`, so an `INSERT ... ON CONFLICT`
/// can no longer express the update. Each row now asks one question first: is
/// the stored value the same as the incoming one?
///
/// * no current version → insert a new open version;
/// * same OHLCV → touch `run_id` only. This branch is what keeps a nightly full
///   re-collection from doubling the table: without it every run would look like
///   a revision;
/// * different → close the old version and insert a new one.
///
/// Comparison is field by field, not on `close`. A revision that only changes
/// volume is still a revision.
///
/// Cost: one indexed point lookup per bar. Daily bars are ≈5 200 rows/day, so
/// this is microseconds each; the tick and minute writers deliberately do not
/// do this.
const SQL_KLINE_CURRENT: &str = "SELECT open, high, low, close, volume, amount FROM kline_bars_v2 \
     WHERE code = ?1 AND source = ?2 AND period = ?3 AND adjust = ?4 AND trade_date = ?5 \
     AND known_to IS NULL";

const SQL_KLINE_TOUCH: &str = "UPDATE kline_bars_v2 SET run_id = ?6 \
     WHERE code = ?1 AND source = ?2 AND period = ?3 AND adjust = ?4 AND trade_date = ?5 \
     AND known_to IS NULL";

// Closing must push `known_to` past the version's own `known_from`, not merely
// to "now". Two writes inside the same millisecond (routine: a revision landing
// right after the first collection of a bar) would otherwise produce
// `known_to == known_from`, an empty interval `[T, T)` — and an as-of query for
// exactly `T` would find neither the old version nor the new one. That is
// silent history loss, not a cosmetic ordering issue.
//
// The insert below computes its `known_from` with the mirror of this rule, so
// the closed interval ends exactly where the next one begins.
const SQL_KLINE_CLOSE: &str = "UPDATE kline_bars_v2 SET known_to = MAX( \
       strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), \
       strftime('%Y-%m-%dT%H:%M:%fZ', known_from, '+0.001 seconds')) \
     WHERE code = ?1 AND source = ?2 AND period = ?3 AND adjust = ?4 AND trade_date = ?5 \
     AND known_to IS NULL";

/// `known_from` is monotonically increasing per bar, not merely "now".
///
/// Two revisions inside the same millisecond would otherwise collide on the
/// primary key — and that is not a theoretical case: closing the old version and
/// inserting its replacement happen in one transaction, so they share a
/// timestamp. Taking `max(now, previous + 1ms)` keeps the chain strictly
/// ordered. The cost is that a version created in the same millisecond as its
/// predecessor starts up to a few milliseconds in the "future", which an as-of
/// query issued in that same millisecond will not see.
const SQL_KLINE_INSERT: &str =
    "INSERT INTO kline_bars_v2(code, source, period, adjust, trade_date, known_from, known_to, \
     open, high, low, close, volume, amount, run_id) \
     SELECT ?1, ?2, ?3, ?4, ?5, \
       MAX(strftime('%Y-%m-%dT%H:%M:%fZ','now'), \
           strftime('%Y-%m-%dT%H:%M:%fZ', COALESCE( \
             (SELECT MAX(known_from) FROM kline_bars_v2 \
              WHERE code = ?1 AND source = ?2 AND period = ?3 AND adjust = ?4 AND trade_date = ?5), \
             '1970-01-01T00:00:00.000Z'), '+0.001 seconds')), \
       NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?12";

/// A stored version, for revision detection.
type KlineValues = (
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

const SQL_MINUTE: &str =
    "INSERT INTO minute_bars(code, trade_date, minute, price, volume, amount, avg_price, \
     run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
     ON CONFLICT(code, trade_date, minute) DO UPDATE SET price = excluded.price, \
     volume = excluded.volume, amount = excluded.amount, \
     avg_price = excluded.avg_price, run_id = excluded.run_id";

const SQL_TICK: &str =
    "INSERT INTO trade_ticks(code, trade_date, seq, time, price, volume, side, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
     ON CONFLICT(code, trade_date, seq) DO UPDATE SET time = excluded.time, \
     price = excluded.price, volume = excluded.volume, side = excluded.side, \
     run_id = excluded.run_id";

const SQL_QUOTE_SNAPSHOT: &str =
    "INSERT INTO quote_snapshots(code, ts, price, pre_close, open, high, low, volume, amount, \
     depth_json, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
     ON CONFLICT(code, ts) DO UPDATE SET price = excluded.price, pre_close = excluded.pre_close, \
     open = excluded.open, high = excluded.high, low = excluded.low, volume = excluded.volume, \
     amount = excluded.amount, depth_json = excluded.depth_json, run_id = excluded.run_id";

const SQL_F10: &str =
    "INSERT INTO f10_documents(code, entry, section, payload_json, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
     ON CONFLICT(code, entry, section) DO UPDATE SET payload_json = excluded.payload_json, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_FINANCIAL_SNAPSHOT: &str =
    "INSERT INTO financial_snapshots(code, updated_date, ipo_date, eps, bvps, total_assets, \
     net_assets, revenue, net_profit, operating_profit, total_shares, float_shares, \
     shareholders, province_code, industry_code, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
     ON CONFLICT(code, updated_date) DO UPDATE SET ipo_date = excluded.ipo_date, \
     eps = excluded.eps, bvps = excluded.bvps, total_assets = excluded.total_assets, \
     net_assets = excluded.net_assets, revenue = excluded.revenue, \
     net_profit = excluded.net_profit, operating_profit = excluded.operating_profit, \
     total_shares = excluded.total_shares, float_shares = excluded.float_shares, \
     shareholders = excluded.shareholders, province_code = excluded.province_code, \
     industry_code = excluded.industry_code, run_id = excluded.run_id";

const SQL_CAPITAL_CHANGE: &str =
    "INSERT INTO capital_changes(code, change_date, category, category_name, c1, c2, c3, \
     c4, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
     ON CONFLICT(code, change_date, category) DO UPDATE SET \
     category_name = excluded.category_name, c1 = excluded.c1, c2 = excluded.c2, \
     c3 = excluded.c3, c4 = excluded.c4, run_id = excluded.run_id";

const SQL_STOCK_PROFILE: &str =
    "INSERT INTO stock_profiles(code, name, market, industry_code, industry_name, province_code, \
     ipo_date, total_shares, float_shares, shareholders, stock_type, themes_json, source, \
     fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
     ON CONFLICT(code) DO UPDATE SET \
     name = COALESCE(excluded.name, stock_profiles.name), \
     market = COALESCE(excluded.market, stock_profiles.market), \
     industry_code = COALESCE(excluded.industry_code, stock_profiles.industry_code), \
     industry_name = COALESCE(excluded.industry_name, stock_profiles.industry_name), \
     province_code = COALESCE(excluded.province_code, stock_profiles.province_code), \
     ipo_date = COALESCE(excluded.ipo_date, stock_profiles.ipo_date), \
     total_shares = COALESCE(excluded.total_shares, stock_profiles.total_shares), \
     float_shares = COALESCE(excluded.float_shares, stock_profiles.float_shares), \
     shareholders = COALESCE(excluded.shareholders, stock_profiles.shareholders), \
     stock_type = COALESCE(excluded.stock_type, stock_profiles.stock_type), \
     themes_json = COALESCE(excluded.themes_json, stock_profiles.themes_json), \
     source = excluded.source, fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_FINANCIAL_PERIOD: &str =
    "INSERT INTO stock_financial_periods(code, report_date, period_type, announced_at, \
     available_at, source, fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
     ON CONFLICT(code, report_date, period_type, source) DO UPDATE SET \
     announced_at = COALESCE(excluded.announced_at, stock_financial_periods.announced_at), \
     available_at = COALESCE(excluded.available_at, stock_financial_periods.available_at), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_FINANCIAL_METRIC: &str =
    "INSERT INTO stock_financial_metrics(code, report_date, period_type, metric_key, \
     value_num, value_text, unit, source, source_field, normalizer_version, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
     ON CONFLICT(code, report_date, period_type, metric_key, source) DO UPDATE SET \
     value_num = excluded.value_num, value_text = excluded.value_text, \
     unit = excluded.unit, source_field = excluded.source_field, \
     normalizer_version = excluded.normalizer_version, fetched_at = excluded.fetched_at, \
     run_id = excluded.run_id";

const SQL_STOCK_FINANCIAL_STATEMENT: &str =
    "INSERT INTO stock_financial_statements(code, report_date, report_type, industry_template, \
     field_key, field_label, field_note, value_num, value_text, unit, source, \
     normalizer_version, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
     ON CONFLICT(code, report_date, report_type, industry_template, field_key, source) \
     DO UPDATE SET field_label = COALESCE(excluded.field_label, stock_financial_statements.field_label), \
     field_note = COALESCE(excluded.field_note, stock_financial_statements.field_note), \
     value_num = excluded.value_num, value_text = excluded.value_text, unit = excluded.unit, \
     normalizer_version = excluded.normalizer_version, fetched_at = excluded.fetched_at, \
     run_id = excluded.run_id";

const SQL_STOCK_SHARE_CAPITAL: &str =
    "INSERT INTO stock_share_capital(code, as_of_date, total_shares, circulating_shares, \
     restricted_shares, a_shares, unrestricted_circulating, circulating_total, source, \
     fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
     ON CONFLICT(code, as_of_date, source) DO UPDATE SET \
     total_shares = COALESCE(excluded.total_shares, stock_share_capital.total_shares), \
     circulating_shares = COALESCE(excluded.circulating_shares, stock_share_capital.circulating_shares), \
     restricted_shares = COALESCE(excluded.restricted_shares, stock_share_capital.restricted_shares), \
     a_shares = COALESCE(excluded.a_shares, stock_share_capital.a_shares), \
     unrestricted_circulating = COALESCE(excluded.unrestricted_circulating, stock_share_capital.unrestricted_circulating), \
     circulating_total = COALESCE(excluded.circulating_total, stock_share_capital.circulating_total), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_SHAREHOLDER_COUNT: &str =
    "INSERT INTO stock_shareholder_counts(code, report_date, shareholder_count, avg_shares, \
     shareholders_change_pct, avg_shares_change_pct, avg_market_value_wan, shareholders_change, \
     source, fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
     ON CONFLICT(code, report_date, source) DO UPDATE SET \
     shareholder_count = COALESCE(excluded.shareholder_count, stock_shareholder_counts.shareholder_count), \
     avg_shares = COALESCE(excluded.avg_shares, stock_shareholder_counts.avg_shares), \
     shareholders_change_pct = COALESCE(excluded.shareholders_change_pct, stock_shareholder_counts.shareholders_change_pct), \
     avg_shares_change_pct = COALESCE(excluded.avg_shares_change_pct, stock_shareholder_counts.avg_shares_change_pct), \
     avg_market_value_wan = COALESCE(excluded.avg_market_value_wan, stock_shareholder_counts.avg_market_value_wan), \
     shareholders_change = COALESCE(excluded.shareholders_change, stock_shareholder_counts.shareholders_change), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_DIVIDEND: &str =
    "INSERT INTO stock_dividends(code, report_date, board_date, plan_text, eps, roe_weighted, \
     record_date, ex_dividend_date, progress, progress_code, payout_ratio, distribution_target, \
     source, fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
     ON CONFLICT(code, report_date, board_date, source) DO UPDATE SET \
     plan_text = COALESCE(excluded.plan_text, stock_dividends.plan_text), \
     eps = COALESCE(excluded.eps, stock_dividends.eps), \
     roe_weighted = COALESCE(excluded.roe_weighted, stock_dividends.roe_weighted), \
     record_date = COALESCE(excluded.record_date, stock_dividends.record_date), \
     ex_dividend_date = COALESCE(excluded.ex_dividend_date, stock_dividends.ex_dividend_date), \
     progress = COALESCE(excluded.progress, stock_dividends.progress), \
     progress_code = COALESCE(excluded.progress_code, stock_dividends.progress_code), \
     payout_ratio = COALESCE(excluded.payout_ratio, stock_dividends.payout_ratio), \
     distribution_target = COALESCE(excluded.distribution_target, stock_dividends.distribution_target), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_BUSINESS_COMPOSITION: &str =
    "INSERT INTO stock_business_compositions(code, report_date, category, sequence, item_name, \
     revenue, revenue_share_pct, cost, cost_share_pct, gross_profit, profit_share_pct, \
     gross_margin_pct, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
     ON CONFLICT(code, report_date, category, sequence, item_name, source) DO UPDATE SET \
     revenue = COALESCE(excluded.revenue, stock_business_compositions.revenue), \
     revenue_share_pct = COALESCE(excluded.revenue_share_pct, stock_business_compositions.revenue_share_pct), \
     cost = COALESCE(excluded.cost, stock_business_compositions.cost), \
     cost_share_pct = COALESCE(excluded.cost_share_pct, stock_business_compositions.cost_share_pct), \
     gross_profit = COALESCE(excluded.gross_profit, stock_business_compositions.gross_profit), \
     profit_share_pct = COALESCE(excluded.profit_share_pct, stock_business_compositions.profit_share_pct), \
     gross_margin_pct = COALESCE(excluded.gross_margin_pct, stock_business_compositions.gross_margin_pct), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_CAPITAL_CHANGE: &str =
    "INSERT INTO stock_capital_changes(code, change_date, total_shares_after, \
     total_shares_before, change_shares, change_pct, reason_code, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
     ON CONFLICT(code, change_date, reason_code, source) DO UPDATE SET \
     total_shares_after = COALESCE(excluded.total_shares_after, stock_capital_changes.total_shares_after), \
     total_shares_before = COALESCE(excluded.total_shares_before, stock_capital_changes.total_shares_before), \
     change_shares = COALESCE(excluded.change_shares, stock_capital_changes.change_shares), \
     change_pct = COALESCE(excluded.change_pct, stock_capital_changes.change_pct), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_BUYBACK: &str =
    "INSERT INTO stock_buybacks(code, latest_announcement_date, first_announcement_date, \
     progress, repurchased_shares, repurchased_share_pct, avg_price, planned_amount_cap, \
     start_date, end_date, purpose, latest_close_price, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
     ON CONFLICT(code, latest_announcement_date, first_announcement_date, source) DO UPDATE SET \
     progress = COALESCE(excluded.progress, stock_buybacks.progress), \
     repurchased_shares = COALESCE(excluded.repurchased_shares, stock_buybacks.repurchased_shares), \
     repurchased_share_pct = COALESCE(excluded.repurchased_share_pct, stock_buybacks.repurchased_share_pct), \
     avg_price = COALESCE(excluded.avg_price, stock_buybacks.avg_price), \
     planned_amount_cap = COALESCE(excluded.planned_amount_cap, stock_buybacks.planned_amount_cap), \
     start_date = COALESCE(excluded.start_date, stock_buybacks.start_date), \
     end_date = COALESCE(excluded.end_date, stock_buybacks.end_date), \
     purpose = COALESCE(excluded.purpose, stock_buybacks.purpose), \
     latest_close_price = COALESCE(excluded.latest_close_price, stock_buybacks.latest_close_price), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_RESTRICTED_LISTING: &str =
    "INSERT INTO stock_restricted_listings(code, unlock_date, announcement_date, start_date, \
     unlock_shares, unlock_shares_wan, unlock_market_value_wan, query_date, status, \
     share_source, price, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
     ON CONFLICT(code, unlock_date, share_source, source) DO UPDATE SET \
     announcement_date = COALESCE(excluded.announcement_date, stock_restricted_listings.announcement_date), \
     start_date = COALESCE(excluded.start_date, stock_restricted_listings.start_date), \
     unlock_shares = COALESCE(excluded.unlock_shares, stock_restricted_listings.unlock_shares), \
     unlock_shares_wan = COALESCE(excluded.unlock_shares_wan, stock_restricted_listings.unlock_shares_wan), \
     unlock_market_value_wan = COALESCE(excluded.unlock_market_value_wan, stock_restricted_listings.unlock_market_value_wan), \
     query_date = COALESCE(excluded.query_date, stock_restricted_listings.query_date), \
     status = COALESCE(excluded.status, stock_restricted_listings.status), \
     price = COALESCE(excluded.price, stock_restricted_listings.price), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_RESTRICTED_DETAIL: &str =
    "INSERT INTO stock_restricted_details(code, unlock_date, shareholder_name, unlock_quantity, \
     announcement_date, reason, query_date, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
     ON CONFLICT(code, unlock_date, shareholder_name, source) DO UPDATE SET \
     unlock_quantity = COALESCE(excluded.unlock_quantity, stock_restricted_details.unlock_quantity), \
     announcement_date = COALESCE(excluded.announcement_date, stock_restricted_details.announcement_date), \
     reason = COALESCE(excluded.reason, stock_restricted_details.reason), \
     query_date = COALESCE(excluded.query_date, stock_restricted_details.query_date), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_VALUATION_SNAPSHOT: &str =
    "INSERT INTO stock_valuation_snapshots(code, as_of_date, pe_ttm, pe_percentile, pb_mrq, \
     pb_percentile, pcf_ttm, ps_ttm, peg, float_market_cap, total_market_cap, source, \
     fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
     ON CONFLICT(code, as_of_date, source) DO UPDATE SET \
     pe_ttm = excluded.pe_ttm, pe_percentile = excluded.pe_percentile, \
     pb_mrq = excluded.pb_mrq, pb_percentile = excluded.pb_percentile, \
     pcf_ttm = excluded.pcf_ttm, ps_ttm = excluded.ps_ttm, peg = excluded.peg, \
     float_market_cap = excluded.float_market_cap, total_market_cap = excluded.total_market_cap, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_CHECKPOINT: &str =
    "INSERT INTO collection_checkpoints(run_id, shard_key, cursor_json, status, rows, updated_at) \
     VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
     ON CONFLICT(run_id, shard_key) DO UPDATE SET \
     cursor_json = excluded.cursor_json, status = excluded.status, \
     rows = excluded.rows, updated_at = excluded.updated_at";

/// Write scope handed to a [`crate::Store::write_batch`] closure.
///
/// Every statement issued through one `Batch` shares a single transaction and
/// a single prepared-statement cache.
pub struct Batch<'a> {
    conn: &'a Connection,
}

/// One raw-payload write, borrowed from the caller.
///
/// `upsert_payload` took seven positional parameters, four of them `&str` in a
/// row (`dataset`, `code`, `trade_date`, `params_hash`). Naming them at the
/// call site is the whole point; the struct copies no data.
#[derive(Debug, Clone, Copy)]
pub struct NewPayload<'a> {
    pub run_id: Option<i64>,
    pub port: u16,
    pub dataset: &'a str,
    pub code: &'a str,
    pub trade_date: &'a str,
    pub params_hash: &'a str,
    pub payload: &'a Value,
}

impl<'a> Batch<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn upsert_payload(&self, row: &NewPayload<'_>) -> Result<()> {
        let text = serde_json::to_string(row.payload)?;
        // Compress on the write path rather than relying on the maintenance
        // tool: a payload written compressed never needs migrating, so the
        // `compress` action shrinks to "catch up on rows written before v11"
        // instead of being a job that must run forever.
        let (stored, enc, raw_bytes) = if text.len() >= crate::compress::DEFAULT_MIN_BYTES {
            match crate::compress::deflate(text.as_bytes())? {
                Some(packed) => (
                    SqlValue::Blob(packed),
                    crate::compress::ENC_ZLIB,
                    Some(text.len() as i64),
                ),
                // Incompressible at this size. Storing the flag and a decode
                // for nothing would be a net loss on every read.
                None => (SqlValue::Text(text), crate::compress::ENC_PLAIN, None),
            }
        } else {
            (SqlValue::Text(text), crate::compress::ENC_PLAIN, None)
        };
        self.conn.execute(
            SQL_PAYLOAD,
            params![
                row.run_id,
                i64::from(row.port),
                row.dataset,
                row.code,
                row.trade_date,
                row.params_hash,
                stored,
                enc,
                raw_bytes,
            ],
        )?;
        Ok(())
    }

    /// Upserts every row through one prepared statement. Returns rows written.
    pub fn upsert_klines(&self, rows: &[KlineRow], run_id: Option<i64>) -> Result<usize> {
        write_klines(self.conn, rows, run_id)
    }

    /// Upserts one T1 daily market fact inside the batch transaction.
    pub fn upsert_market_daily_fact(&self, fact: &MarketDailyFact) -> Result<()> {
        write_market_daily_fact(self.conn, fact)
    }

    /// Upserts one T2 theme-layer fact inside the batch transaction.
    pub fn upsert_theme_daily_fact(&self, fact: &ThemeDailyFact) -> Result<()> {
        write_theme_daily_fact(self.conn, fact)
    }

    /// Upserts one T3 stock-limit fact inside the batch transaction.
    pub fn upsert_stock_limit_daily_fact(&self, fact: &StockLimitDailyFact) -> Result<()> {
        write_stock_limit_daily_fact(self.conn, fact)
    }

    /// Upserts one T4 new-high leader fact inside the batch transaction.
    pub fn upsert_new_high_leader_daily_fact(&self, fact: &NewHighLeaderDailyFact) -> Result<()> {
        write_new_high_leader_daily_fact(self.conn, fact)
    }

    pub fn upsert_minutes(&self, rows: &[MinuteRow], run_id: Option<i64>) -> Result<usize> {
        write_minutes(self.conn, rows, run_id)
    }

    pub fn upsert_ticks(&self, rows: &[TickRow], run_id: Option<i64>) -> Result<usize> {
        write_ticks(self.conn, rows, run_id)
    }

    /// Quote snapshots carry a serialized depth book per row, so they are
    /// written one at a time on the shared statement cache.
    pub fn upsert_quote_snapshot(
        &self,
        row: &QuoteSnapshotRow,
        depth: Option<&Value>,
        run_id: Option<i64>,
    ) -> Result<()> {
        write_quote_snapshot(self.conn, row, depth, run_id)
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
        write_f10_document(self.conn, code, entry, section, payload, fetched_at, run_id)
    }

    pub fn upsert_financial_snapshot(
        &self,
        row: &FinancialSnapshotRow,
        run_id: Option<i64>,
    ) -> Result<()> {
        write_financial_snapshot(self.conn, &FinancialSnapshot::from(row), run_id)
    }

    pub fn upsert_capital_change(&self, row: &CapitalChangeRow, run_id: Option<i64>) -> Result<()> {
        write_capital_change(self.conn, row, run_id)
    }

    pub fn save_checkpoint(
        &self,
        run_id: i64,
        shard_key: &str,
        cursor: &Value,
        status: &str,
        rows: i64,
    ) -> Result<()> {
        let cursor_json = serde_json::to_string(cursor)?;
        self.conn.execute(
            SQL_CHECKPOINT,
            params![run_id, shard_key, cursor_json, status, rows],
        )?;
        Ok(())
    }

    /// Appends one row to `change_log` inside the same transaction as the data.
    ///
    /// Collection used to write `change_log` only from the news path, so REST
    /// and WS replay silently skipped every other dataset.
    pub fn append_change(
        &self,
        dataset: &str,
        scope_key: &str,
        op: &str,
        row_key: &str,
        payload: &Value,
    ) -> Result<i64> {
        let payload_json = serde_json::to_string(payload)?;
        self.conn.execute(
            "INSERT INTO change_log(dataset, scope_key, op, row_key, payload_json, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
            params![dataset, scope_key, op, row_key, payload_json],
        )?;
        Ok(self.conn.last_insert_rowid())
    }
}

/// Borrowed form of a financial snapshot write, shared by `Store` and `Batch`.
pub(crate) struct FinancialSnapshot<'a> {
    pub code: &'a str,
    pub updated_date: &'a str,
    pub ipo_date: Option<&'a str>,
    pub eps: Option<f64>,
    pub bvps: Option<f64>,
    pub total_assets: Option<f64>,
    pub net_assets: Option<f64>,
    pub revenue: Option<f64>,
    pub net_profit: Option<f64>,
    pub operating_profit: Option<f64>,
    pub total_shares: Option<f64>,
    pub float_shares: Option<f64>,
    pub shareholders: Option<i64>,
    pub province_code: Option<i64>,
    pub industry_code: Option<i64>,
}

impl<'a> From<&'a FinancialSnapshotRow> for FinancialSnapshot<'a> {
    fn from(row: &'a FinancialSnapshotRow) -> Self {
        Self {
            code: &row.code,
            updated_date: &row.updated_date,
            ipo_date: row.ipo_date.as_deref(),
            eps: row.eps,
            bvps: row.bvps,
            total_assets: row.total_assets,
            net_assets: row.net_assets,
            revenue: row.revenue,
            net_profit: row.net_profit,
            operating_profit: row.operating_profit,
            total_shares: row.total_shares,
            float_shares: row.float_shares,
            shareholders: row.shareholders,
            province_code: row.province_code,
            industry_code: row.industry_code,
        }
    }
}

pub(crate) fn write_market_daily_fact(conn: &Connection, fact: &MarketDailyFact) -> Result<()> {
    conn.execute(
        "INSERT INTO market_daily_fact(
            trade_date, up_count, down_count, limit_up_count, limit_down_count,
            broken_count, broken_rate, promotion_1to2, promotion_2to3,
            prev_limit_premium, prev_lianban_premium, max_ladder_height,
            big_loss_count, heat_synthetic, turnover_wan_yi, index_pct,
            data_version, source_run_ids, available_at, captured_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
        ON CONFLICT(trade_date) DO UPDATE SET
            up_count = excluded.up_count,
            down_count = excluded.down_count,
            limit_up_count = excluded.limit_up_count,
            limit_down_count = excluded.limit_down_count,
            broken_count = excluded.broken_count,
            broken_rate = excluded.broken_rate,
            promotion_1to2 = excluded.promotion_1to2,
            promotion_2to3 = excluded.promotion_2to3,
            prev_limit_premium = excluded.prev_limit_premium,
            prev_lianban_premium = excluded.prev_lianban_premium,
            max_ladder_height = excluded.max_ladder_height,
            big_loss_count = excluded.big_loss_count,
            heat_synthetic = excluded.heat_synthetic,
            turnover_wan_yi = excluded.turnover_wan_yi,
            index_pct = excluded.index_pct,
            data_version = excluded.data_version,
            source_run_ids = excluded.source_run_ids,
            available_at = excluded.available_at,
            captured_at = excluded.captured_at",
        params![
            fact.trade_date,
            fact.up_count,
            fact.down_count,
            fact.limit_up_count,
            fact.limit_down_count,
            fact.broken_count,
            fact.broken_rate,
            fact.promotion_1to2,
            fact.promotion_2to3,
            fact.prev_limit_premium,
            fact.prev_lianban_premium,
            fact.max_ladder_height,
            fact.big_loss_count,
            fact.heat_synthetic,
            fact.turnover_wan_yi,
            fact.index_pct,
            fact.data_version,
            fact.source_run_ids,
            fact.available_at,
            fact.captured_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_theme_daily_fact(conn: &Connection, fact: &ThemeDailyFact) -> Result<()> {
    conn.execute(
        "INSERT INTO theme_daily_fact(
            trade_date, theme_code, theme_name, member_count, limit_up_count,
            lianban_count, highest_ladder_level, total_seal_amount, turnover_wan_yi,
            limit_up_reason, data_version, source_run_ids, available_at, captured_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
        ON CONFLICT(trade_date, theme_code) DO UPDATE SET
            theme_name = excluded.theme_name,
            member_count = excluded.member_count,
            limit_up_count = excluded.limit_up_count,
            lianban_count = excluded.lianban_count,
            highest_ladder_level = excluded.highest_ladder_level,
            total_seal_amount = excluded.total_seal_amount,
            turnover_wan_yi = excluded.turnover_wan_yi,
            limit_up_reason = excluded.limit_up_reason,
            data_version = excluded.data_version,
            source_run_ids = excluded.source_run_ids,
            available_at = excluded.available_at,
            captured_at = excluded.captured_at",
        params![
            fact.trade_date,
            fact.theme_code,
            fact.theme_name,
            fact.member_count,
            fact.limit_up_count,
            fact.lianban_count,
            fact.highest_ladder_level,
            fact.total_seal_amount,
            fact.turnover_wan_yi,
            fact.limit_up_reason,
            fact.data_version,
            fact.source_run_ids,
            fact.available_at,
            fact.captured_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_limit_daily_fact(
    conn: &Connection,
    fact: &StockLimitDailyFact,
) -> Result<()> {
    conn.execute(
        "INSERT INTO stock_limit_daily(
            trade_date, code, theme_code, limit_status, limit_streak, ladder_level,
            limit_up_count, seal_amount, seal_to_float, year_limit_up_days, alignment,
            data_version, source_run_ids, available_at, captured_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ON CONFLICT(trade_date, code) DO UPDATE SET
            theme_code = excluded.theme_code,
            limit_status = excluded.limit_status,
            limit_streak = excluded.limit_streak,
            ladder_level = excluded.ladder_level,
            limit_up_count = excluded.limit_up_count,
            seal_amount = excluded.seal_amount,
            seal_to_float = excluded.seal_to_float,
            year_limit_up_days = excluded.year_limit_up_days,
            alignment = excluded.alignment,
            data_version = excluded.data_version,
            source_run_ids = excluded.source_run_ids,
            available_at = excluded.available_at,
            captured_at = excluded.captured_at",
        params![
            fact.trade_date,
            fact.code,
            fact.theme_code,
            fact.limit_status,
            fact.limit_streak,
            fact.ladder_level,
            fact.limit_up_count,
            fact.seal_amount,
            fact.seal_to_float,
            fact.year_limit_up_days,
            fact.alignment,
            fact.data_version,
            fact.source_run_ids,
            fact.available_at,
            fact.captured_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_new_high_leader_daily_fact(
    conn: &Connection,
    fact: &NewHighLeaderDailyFact,
) -> Result<()> {
    conn.execute(
        "INSERT INTO new_high_leader_daily(
            trade_date, board_code, board_name, new_high_member_count, turnover_wan_yi,
            leader_code, leader_name, data_version, source_run_ids, available_at, captured_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ON CONFLICT(trade_date, board_code) DO UPDATE SET
            board_name = excluded.board_name,
            new_high_member_count = excluded.new_high_member_count,
            turnover_wan_yi = excluded.turnover_wan_yi,
            leader_code = excluded.leader_code,
            leader_name = excluded.leader_name,
            data_version = excluded.data_version,
            source_run_ids = excluded.source_run_ids,
            available_at = excluded.available_at,
            captured_at = excluded.captured_at",
        params![
            fact.trade_date,
            fact.board_code,
            fact.board_name,
            fact.new_high_member_count,
            fact.turnover_wan_yi,
            fact.leader_code,
            fact.leader_name,
            fact.data_version,
            fact.source_run_ids,
            fact.available_at,
            fact.captured_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_klines(
    conn: &Connection,
    rows: &[KlineRow],
    run_id: Option<i64>,
) -> Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let mut current = conn.prepare_cached(SQL_KLINE_CURRENT)?;
    let mut touch = conn.prepare_cached(SQL_KLINE_TOUCH)?;
    let mut close = conn.prepare_cached(SQL_KLINE_CLOSE)?;
    let mut insert = conn.prepare_cached(SQL_KLINE_INSERT)?;
    for row in rows {
        let stored: Option<KlineValues> = current
            .query_row(
                params![row.code, row.source, row.period, row.adjust, row.trade_date],
                |stored| {
                    Ok((
                        stored.get(0)?,
                        stored.get(1)?,
                        stored.get(2)?,
                        stored.get(3)?,
                        stored.get(4)?,
                        stored.get(5)?,
                    ))
                },
            )
            .optional()?;
        let incoming: KlineValues = (
            row.open, row.high, row.low, row.close, row.volume, row.amount,
        );
        match stored {
            Some(stored) if stored == incoming => {
                touch.execute(params![
                    row.code,
                    row.source,
                    row.period,
                    row.adjust,
                    row.trade_date,
                    run_id
                ])?;
            }
            Some(_) => {
                close.execute(params![
                    row.code,
                    row.source,
                    row.period,
                    row.adjust,
                    row.trade_date
                ])?;
                insert.execute(params![
                    row.code,
                    row.source,
                    row.period,
                    row.adjust,
                    row.trade_date,
                    row.open,
                    row.high,
                    row.low,
                    row.close,
                    row.volume,
                    row.amount,
                    run_id,
                ])?;
            }
            None => {
                insert.execute(params![
                    row.code,
                    row.source,
                    row.period,
                    row.adjust,
                    row.trade_date,
                    row.open,
                    row.high,
                    row.low,
                    row.close,
                    row.volume,
                    row.amount,
                    run_id,
                ])?;
            }
        }
    }
    Ok(rows.len())
}

pub(crate) fn write_minutes(
    conn: &Connection,
    rows: &[MinuteRow],
    run_id: Option<i64>,
) -> Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let mut statement = conn.prepare_cached(SQL_MINUTE)?;
    for row in rows {
        statement.execute(params![
            row.code,
            row.trade_date,
            row.minute,
            row.price,
            row.volume,
            row.amount,
            row.avg_price,
            run_id,
        ])?;
    }
    Ok(rows.len())
}

pub(crate) fn write_ticks(
    conn: &Connection,
    rows: &[TickRow],
    run_id: Option<i64>,
) -> Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let mut statement = conn.prepare_cached(SQL_TICK)?;
    for row in rows {
        statement.execute(params![
            row.code,
            row.trade_date,
            row.seq,
            row.time,
            row.price,
            row.volume,
            row.side,
            run_id,
        ])?;
    }
    Ok(rows.len())
}

pub(crate) fn write_quote_snapshot(
    conn: &Connection,
    row: &QuoteSnapshotRow,
    depth: Option<&Value>,
    run_id: Option<i64>,
) -> Result<()> {
    let depth_json = depth.map(serde_json::to_string).transpose()?;
    conn.execute(
        SQL_QUOTE_SNAPSHOT,
        params![
            row.code,
            row.ts,
            row.price,
            row.pre_close,
            row.open,
            row.high,
            row.low,
            row.volume,
            row.amount,
            depth_json,
            run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_f10_document(
    conn: &Connection,
    code: &str,
    entry: &str,
    section: &str,
    payload: &Value,
    fetched_at: &str,
    run_id: Option<i64>,
) -> Result<()> {
    let body =
        serde_json::to_string(payload).map_err(|error| StoreError::Invalid(error.to_string()))?;
    conn.execute(
        SQL_F10,
        params![code, entry, section, body, fetched_at, run_id],
    )?;
    Ok(())
}

impl Batch<'_> {
    pub fn upsert_stock_profile(&self, row: &StockProfileRow) -> Result<()> {
        write_stock_profile(self.conn, row)
    }

    pub fn upsert_stock_financial_period(&self, row: &StockFinancialPeriodRow) -> Result<()> {
        write_stock_financial_period(self.conn, row)
    }

    pub fn upsert_stock_financial_metric(&self, row: &StockFinancialMetricRow) -> Result<()> {
        write_stock_financial_metric(self.conn, row)
    }

    pub fn upsert_stock_valuation_snapshot(&self, row: &StockValuationSnapshotRow) -> Result<()> {
        write_stock_valuation_snapshot(self.conn, row)
    }

    pub fn upsert_stock_financial_statement(&self, row: &StockFinancialStatementRow) -> Result<()> {
        write_stock_financial_statement(self.conn, row)
    }

    pub fn upsert_stock_share_capital(&self, row: &StockShareCapitalRow) -> Result<()> {
        write_stock_share_capital(self.conn, row)
    }

    pub fn upsert_stock_shareholder_count(&self, row: &StockShareholderCountRow) -> Result<()> {
        write_stock_shareholder_count(self.conn, row)
    }

    pub fn upsert_stock_dividend(&self, row: &StockDividendRow) -> Result<()> {
        write_stock_dividend(self.conn, row)
    }

    pub fn upsert_stock_business_composition(
        &self,
        row: &StockBusinessCompositionRow,
    ) -> Result<()> {
        write_stock_business_composition(self.conn, row)
    }

    pub fn upsert_stock_capital_change(&self, row: &StockCapitalChangeRow) -> Result<()> {
        write_stock_capital_change(self.conn, row)
    }

    pub fn upsert_stock_buyback(&self, row: &StockBuybackRow) -> Result<()> {
        write_stock_buyback(self.conn, row)
    }

    pub fn upsert_stock_restricted_listing(&self, row: &StockRestrictedListingRow) -> Result<()> {
        write_stock_restricted_listing(self.conn, row)
    }

    pub fn upsert_stock_restricted_detail(&self, row: &StockRestrictedDetailRow) -> Result<()> {
        write_stock_restricted_detail(self.conn, row)
    }
}

pub(crate) fn write_financial_snapshot(
    conn: &Connection,
    row: &FinancialSnapshot<'_>,
    run_id: Option<i64>,
) -> Result<()> {
    conn.execute(
        SQL_FINANCIAL_SNAPSHOT,
        params![
            row.code,
            row.updated_date,
            row.ipo_date,
            row.eps,
            row.bvps,
            row.total_assets,
            row.net_assets,
            row.revenue,
            row.net_profit,
            row.operating_profit,
            row.total_shares,
            row.float_shares,
            row.shareholders,
            row.province_code,
            row.industry_code,
            run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_capital_change(
    conn: &Connection,
    row: &CapitalChangeRow,
    run_id: Option<i64>,
) -> Result<()> {
    conn.execute(
        SQL_CAPITAL_CHANGE,
        params![
            row.code,
            row.change_date,
            row.category,
            row.category_name,
            row.c1,
            row.c2,
            row.c3,
            row.c4,
            run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_profile(conn: &Connection, row: &StockProfileRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_PROFILE,
        params![
            row.code,
            row.name,
            row.market,
            row.industry_code,
            row.industry_name,
            row.province_code,
            row.ipo_date,
            row.total_shares,
            row.float_shares,
            row.shareholders,
            row.stock_type,
            row.themes_json,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_financial_period(
    conn: &Connection,
    row: &StockFinancialPeriodRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_FINANCIAL_PERIOD,
        params![
            row.code,
            row.report_date,
            row.period_type,
            row.announced_at,
            row.available_at,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_financial_metric(
    conn: &Connection,
    row: &StockFinancialMetricRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_FINANCIAL_METRIC,
        params![
            row.code,
            row.report_date,
            row.period_type,
            row.metric_key,
            row.value_num,
            row.value_text,
            row.unit,
            row.source,
            row.source_field,
            row.normalizer_version,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_financial_statement(
    conn: &Connection,
    row: &StockFinancialStatementRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_FINANCIAL_STATEMENT,
        params![
            row.code,
            row.report_date,
            row.report_type,
            row.industry_template,
            row.field_key,
            row.field_label,
            row.field_note,
            row.value_num,
            row.value_text,
            row.unit,
            row.source,
            row.normalizer_version,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_share_capital(
    conn: &Connection,
    row: &StockShareCapitalRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_SHARE_CAPITAL,
        params![
            row.code,
            row.as_of_date,
            row.total_shares,
            row.circulating_shares,
            row.restricted_shares,
            row.a_shares,
            row.unrestricted_circulating,
            row.circulating_total,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_shareholder_count(
    conn: &Connection,
    row: &StockShareholderCountRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_SHAREHOLDER_COUNT,
        params![
            row.code,
            row.report_date,
            row.shareholder_count,
            row.avg_shares,
            row.shareholders_change_pct,
            row.avg_shares_change_pct,
            row.avg_market_value_wan,
            row.shareholders_change,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_dividend(conn: &Connection, row: &StockDividendRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_DIVIDEND,
        params![
            row.code,
            row.report_date,
            row.board_date,
            row.plan_text,
            row.eps,
            row.roe_weighted,
            row.record_date,
            row.ex_dividend_date,
            row.progress,
            row.progress_code,
            row.payout_ratio,
            row.distribution_target,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_business_composition(
    conn: &Connection,
    row: &StockBusinessCompositionRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_BUSINESS_COMPOSITION,
        params![
            row.code,
            row.report_date,
            row.category,
            row.sequence,
            row.item_name,
            row.revenue,
            row.revenue_share_pct,
            row.cost,
            row.cost_share_pct,
            row.gross_profit,
            row.profit_share_pct,
            row.gross_margin_pct,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_capital_change(
    conn: &Connection,
    row: &StockCapitalChangeRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_CAPITAL_CHANGE,
        params![
            row.code,
            row.change_date,
            row.total_shares_after,
            row.total_shares_before,
            row.change_shares,
            row.change_pct,
            row.reason_code,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_buyback(conn: &Connection, row: &StockBuybackRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_BUYBACK,
        params![
            row.code,
            row.latest_announcement_date,
            row.first_announcement_date,
            row.progress,
            row.repurchased_shares,
            row.repurchased_share_pct,
            row.avg_price,
            row.planned_amount_cap,
            row.start_date,
            row.end_date,
            row.purpose,
            row.latest_close_price,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_restricted_listing(
    conn: &Connection,
    row: &StockRestrictedListingRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_RESTRICTED_LISTING,
        params![
            row.code,
            row.unlock_date,
            row.announcement_date,
            row.start_date,
            row.unlock_shares,
            row.unlock_shares_wan,
            row.unlock_market_value_wan,
            row.query_date,
            row.status,
            row.share_source,
            row.price,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_restricted_detail(
    conn: &Connection,
    row: &StockRestrictedDetailRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_RESTRICTED_DETAIL,
        params![
            row.code,
            row.unlock_date,
            row.shareholder_name,
            row.unlock_quantity,
            row.announcement_date,
            row.reason,
            row.query_date,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_valuation_snapshot(
    conn: &Connection,
    row: &StockValuationSnapshotRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_VALUATION_SNAPSHOT,
        params![
            row.code,
            row.as_of_date,
            row.pe_ttm,
            row.pe_percentile,
            row.pb_mrq,
            row.pb_percentile,
            row.pcf_ttm,
            row.ps_ttm,
            row.peg,
            row.float_market_cap,
            row.total_market_cap,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::error::StoreError;
    use crate::model::{CollectionMode, NewTask, RunStart};
    use crate::Store;

    fn store() -> Store {
        match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("open store: {error}"),
        }
    }

    fn one_bar() -> KlineRow {
        KlineRow {
            code: "sz000001".to_owned(),
            source: "tdx".to_owned(),
            period: "day".to_owned(),
            adjust: "none".to_owned(),
            trade_date: "2026-11-28".to_owned(),
            open: Some(10.0),
            high: Some(11.0),
            low: Some(9.5),
            close: Some(10.5),
            volume: Some(100.0),
            amount: Some(1_000.0),
        }
    }

    /// A shard that fails after writing must leave nothing behind: a payload
    /// without typed rows, or typed rows without a checkpoint, is a batch that
    /// recovery cannot classify.
    #[test]
    fn closure_error_rolls_back_payload_and_typed_rows() -> Result<()> {
        let store = store();
        let outcome: Result<()> = store.write_batch(|batch| {
            batch.upsert_payload(&NewPayload {
                run_id: None,
                port: 7709,
                dataset: "kline.daily",
                code: "sz000001",
                trade_date: "2026-11-28",
                params_hash: "hash",
                payload: &json!({"bars": []}),
            })?;
            batch.upsert_klines(&[one_bar()], None)?;
            Err(StoreError::Invalid("simulated failure".to_owned()))
        });
        assert!(outcome.is_err());
        assert_eq!(store.count_payloads()?, 0);
        assert_eq!(store.count_klines()?, 0);
        Ok(())
    }

    /// The checkpoint insert violates a foreign key, so SQLite itself aborts.
    /// The payload and the bar written earlier in the same batch must go too.
    #[test]
    fn checkpoint_fk_failure_rolls_back_the_whole_shard() -> Result<()> {
        let store = store();
        let outcome: Result<()> = store.write_batch(|batch| {
            batch.upsert_payload(&NewPayload {
                run_id: None,
                port: 7709,
                dataset: "kline.daily",
                code: "sz000001",
                trade_date: "2026-11-28",
                params_hash: "hash",
                payload: &json!({"bars": []}),
            })?;
            batch.upsert_klines(&[one_bar()], None)?;
            // Run 4242 was never opened, so this statement fails in SQLite.
            batch.save_checkpoint(4242, "sz000001", &json!({"rows": 1}), "success", 1)
        });
        assert!(outcome.is_err());
        assert_eq!(store.count_payloads()?, 0);
        assert_eq!(store.count_klines()?, 0);
        Ok(())
    }

    #[test]
    fn committed_batch_writes_payload_rows_and_checkpoint() -> Result<()> {
        let store = store();
        let task_id = store.create_task(&NewTask::new(
            "kline",
            7709,
            "kline.daily",
            "bars.get",
            json!({"code": "000001"}),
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
        store.write_batch(|batch| {
            batch.upsert_payload(&NewPayload {
                run_id: Some(run_id),
                port: 7709,
                dataset: "kline.daily",
                code: "sz000001",
                trade_date: "2026-11-28",
                params_hash: "hash",
                payload: &json!({"bars": []}),
            })?;
            batch.upsert_klines(&[one_bar()], Some(run_id))?;
            batch.save_checkpoint(run_id, "sz000001", &json!({"rows": 1}), "success", 1)
        })?;
        assert_eq!(store.count_payloads()?, 1);
        assert_eq!(store.count_klines()?, 1);
        assert_eq!(store.list_checkpoints(run_id)?.len(), 1);
        Ok(())
    }
}

#[cfg(test)]
mod bench {
    //! Opt-in write benchmark. It exists so a claimed speed-up has a number
    //! behind it: `cargo test -p etdx-store --release -- --ignored --nocapture bench`

    use std::time::Instant;

    use crate::model::KlineRow;
    use crate::Store;

    const ROWS: usize = 20_000;

    fn rows(prefix: &str) -> Vec<KlineRow> {
        (0..ROWS)
            .map(|index| KlineRow {
                code: format!("{prefix}{:06}", index / 250),
                source: "tdx".to_owned(),
                period: "day".to_owned(),
                adjust: "none".to_owned(),
                trade_date: format!("2026-{:02}-{:02}", index % 12 + 1, index % 28 + 1),
                open: Some(10.0),
                high: Some(11.0),
                low: Some(9.0),
                close: Some(10.5),
                volume: Some(1_000.0),
                amount: Some(10_000.0),
            })
            .collect()
    }

    #[test]
    #[ignore = "opt-in benchmark, not part of the test gate"]
    fn bench_batch_vs_single_row() -> crate::Result<()> {
        let path = std::env::temp_dir().join(format!("etdx-bench-{}.db", std::process::id()));
        let store = Store::open(&path)?;

        // Same statement and same row count, only the transaction boundary moves.
        let one_by_one = rows("sz");
        let batched = rows("sh");

        let started = Instant::now();
        for row in &one_by_one {
            store.write_batch(|batch| batch.upsert_klines(std::slice::from_ref(row), None))?;
        }
        let per_row_txn = started.elapsed();

        let started = Instant::now();
        store.write_batch(|batch| batch.upsert_klines(&batched, None))?;
        let one_txn = started.elapsed();

        println!(
            "rows={ROWS} per-row-transaction={per_row_txn:?} ({:.0} rows/s) \
             one-transaction={one_txn:?} ({:.0} rows/s) speedup=x{:.1}",
            ROWS as f64 / per_row_txn.as_secs_f64(),
            ROWS as f64 / one_txn.as_secs_f64(),
            per_row_txn.as_secs_f64() / one_txn.as_secs_f64(),
        );

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        Ok(())
    }
}
