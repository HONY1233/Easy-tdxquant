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
    NewHighLeaderDailyFact, QuoteSnapshotRow, StockAllotmentDateRow, StockAllotmentDetailRow,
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
    StockTopShareholderRow, StockValuationSnapshotRow, StockViolationRow, ThemeDailyFact, TickRow,
};
use crate::model::{
    SectorAliasRow, SectorCatalogRow, SectorFlowRow, SectorMemberRow, SectorSnapshotRow,
    SectorWatchRow,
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

const SQL_STOCK_CONTROLLER: &str =
    "INSERT INTO stock_controllers(code, report_date, controlling_shareholder, \
     actual_controller, ultimate_controller, controlling_share_pct, controlling_total_pct, \
     controlling_shares, control_chain, control_chain_detail, controller_summary, \
     company_full_name, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
     ON CONFLICT(code, report_date, source) DO UPDATE SET \
     controlling_shareholder = COALESCE(excluded.controlling_shareholder, stock_controllers.controlling_shareholder), \
     actual_controller = COALESCE(excluded.actual_controller, stock_controllers.actual_controller), \
     ultimate_controller = COALESCE(excluded.ultimate_controller, stock_controllers.ultimate_controller), \
     controlling_share_pct = COALESCE(excluded.controlling_share_pct, stock_controllers.controlling_share_pct), \
     controlling_total_pct = COALESCE(excluded.controlling_total_pct, stock_controllers.controlling_total_pct), \
     controlling_shares = COALESCE(excluded.controlling_shares, stock_controllers.controlling_shares), \
     control_chain = COALESCE(excluded.control_chain, stock_controllers.control_chain), \
     control_chain_detail = COALESCE(excluded.control_chain_detail, stock_controllers.control_chain_detail), \
     controller_summary = COALESCE(excluded.controller_summary, stock_controllers.controller_summary), \
     company_full_name = COALESCE(excluded.company_full_name, stock_controllers.company_full_name), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_TOP_SHAREHOLDER: &str =
    "INSERT INTO stock_top_shareholders(code, report_date, shareholder_name, rank, shares, \
     holding_pct, share_nature, shareholder_type, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
     ON CONFLICT(code, report_date, shareholder_name, rank, source) DO UPDATE SET \
     shares = COALESCE(excluded.shares, stock_top_shareholders.shares), \
     holding_pct = COALESCE(excluded.holding_pct, stock_top_shareholders.holding_pct), \
     share_nature = COALESCE(excluded.share_nature, stock_top_shareholders.share_nature), \
     shareholder_type = COALESCE(excluded.shareholder_type, stock_top_shareholders.shareholder_type), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_SHAREHOLDER_CHANGE: &str =
    "INSERT INTO stock_shareholder_changes(code, start_date, end_date, shareholder_name, \
     avg_price, change_shares, shares_after, change_method, identity, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
     ON CONFLICT(code, start_date, end_date, shareholder_name, change_method, source) DO UPDATE SET \
     avg_price = COALESCE(excluded.avg_price, stock_shareholder_changes.avg_price), \
     change_shares = COALESCE(excluded.change_shares, stock_shareholder_changes.change_shares), \
     shares_after = COALESCE(excluded.shares_after, stock_shareholder_changes.shares_after), \
     identity = COALESCE(excluded.identity, stock_shareholder_changes.identity), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_SHAREHOLDER_CHANGE_PLAN: &str =
    "INSERT INTO stock_shareholder_change_plans(code, latest_announcement_date, \
     shareholder_name, detail_record_id, direction, shareholder_identity, planned_max_shares, \
     planned_max_pct, planned_max_amount, start_date, end_date, progress, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
     ON CONFLICT(code, latest_announcement_date, shareholder_name, detail_record_id, source) \
     DO UPDATE SET direction = COALESCE(excluded.direction, stock_shareholder_change_plans.direction), \
     shareholder_identity = COALESCE(excluded.shareholder_identity, stock_shareholder_change_plans.shareholder_identity), \
     planned_max_shares = COALESCE(excluded.planned_max_shares, stock_shareholder_change_plans.planned_max_shares), \
     planned_max_pct = COALESCE(excluded.planned_max_pct, stock_shareholder_change_plans.planned_max_pct), \
     planned_max_amount = COALESCE(excluded.planned_max_amount, stock_shareholder_change_plans.planned_max_amount), \
     start_date = COALESCE(excluded.start_date, stock_shareholder_change_plans.start_date), \
     end_date = COALESCE(excluded.end_date, stock_shareholder_change_plans.end_date), \
     progress = COALESCE(excluded.progress, stock_shareholder_change_plans.progress), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_INSTITUTION: &str =
    "INSERT INTO stock_institutions(code, report_date, institution_count, total_shares, \
     change_shares, market_value, holding_pct, market_value_pct, avg_shares, source, \
     fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
     ON CONFLICT(code, report_date, source) DO UPDATE SET \
     institution_count = COALESCE(excluded.institution_count, stock_institutions.institution_count), \
     total_shares = COALESCE(excluded.total_shares, stock_institutions.total_shares), \
     change_shares = COALESCE(excluded.change_shares, stock_institutions.change_shares), \
     market_value = COALESCE(excluded.market_value, stock_institutions.market_value), \
     holding_pct = COALESCE(excluded.holding_pct, stock_institutions.holding_pct), \
     market_value_pct = COALESCE(excluded.market_value_pct, stock_institutions.market_value_pct), \
     avg_shares = COALESCE(excluded.avg_shares, stock_institutions.avg_shares), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_INSTITUTION_TYPE: &str =
    "INSERT INTO stock_institution_types(code, report_date, institution_type, shares, \
     holding_pct, change_value, change_text, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
     ON CONFLICT(code, report_date, institution_type, source) DO UPDATE SET \
     shares = COALESCE(excluded.shares, stock_institution_types.shares), \
     holding_pct = COALESCE(excluded.holding_pct, stock_institution_types.holding_pct), \
     change_value = COALESCE(excluded.change_value, stock_institution_types.change_value), \
     change_text = COALESCE(excluded.change_text, stock_institution_types.change_text), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_PROFIT_FORECAST: &str =
    "INSERT INTO stock_profit_forecasts(code, base_year, alignment_flag, eps_year1, eps_year2, \
     eps_year3, net_profit_year1, net_profit_year2, net_profit_year3, revenue_year1, \
     revenue_year2, revenue_year3, institution_count, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
     ON CONFLICT(code, base_year, source) DO UPDATE SET \
     alignment_flag = COALESCE(excluded.alignment_flag, stock_profit_forecasts.alignment_flag), \
     eps_year1 = COALESCE(excluded.eps_year1, stock_profit_forecasts.eps_year1), \
     eps_year2 = COALESCE(excluded.eps_year2, stock_profit_forecasts.eps_year2), \
     eps_year3 = COALESCE(excluded.eps_year3, stock_profit_forecasts.eps_year3), \
     net_profit_year1 = COALESCE(excluded.net_profit_year1, stock_profit_forecasts.net_profit_year1), \
     net_profit_year2 = COALESCE(excluded.net_profit_year2, stock_profit_forecasts.net_profit_year2), \
     net_profit_year3 = COALESCE(excluded.net_profit_year3, stock_profit_forecasts.net_profit_year3), \
     revenue_year1 = COALESCE(excluded.revenue_year1, stock_profit_forecasts.revenue_year1), \
     revenue_year2 = COALESCE(excluded.revenue_year2, stock_profit_forecasts.revenue_year2), \
     revenue_year3 = COALESCE(excluded.revenue_year3, stock_profit_forecasts.revenue_year3), \
     institution_count = COALESCE(excluded.institution_count, stock_profit_forecasts.institution_count), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_PROFIT_FORECAST_ACTUAL: &str =
    "INSERT INTO stock_profit_forecast_actuals(code, year, eps_actual, net_profit_actual, source, \
     fetched_at, run_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
     ON CONFLICT(code, year, source) DO UPDATE SET \
     eps_actual = COALESCE(excluded.eps_actual, stock_profit_forecast_actuals.eps_actual), \
     net_profit_actual = COALESCE(excluded.net_profit_actual, stock_profit_forecast_actuals.net_profit_actual), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_FINANCE_DIAGNOSIS: &str =
    "INSERT INTO stock_finance_diagnoses(code, section, report_date, stock_name, benchmark, rank, \
     rank_change, grade_code, score, percentile, z_value, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
     ON CONFLICT(code, section, report_date, source) DO UPDATE SET \
     stock_name = COALESCE(excluded.stock_name, stock_finance_diagnoses.stock_name), \
     benchmark = COALESCE(excluded.benchmark, stock_finance_diagnoses.benchmark), \
     rank = COALESCE(excluded.rank, stock_finance_diagnoses.rank), \
     rank_change = COALESCE(excluded.rank_change, stock_finance_diagnoses.rank_change), \
     grade_code = COALESCE(excluded.grade_code, stock_finance_diagnoses.grade_code), \
     score = COALESCE(excluded.score, stock_finance_diagnoses.score), \
     percentile = COALESCE(excluded.percentile, stock_finance_diagnoses.percentile), \
     z_value = COALESCE(excluded.z_value, stock_finance_diagnoses.z_value), \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_VIOLATION: &str =
    "INSERT INTO stock_violations(code, row_key, detail_id, filing_date, progress, \
     penalty_decision, penalty_published_date, case_type, extension, query_key, source, \
     fetched_at, run_id, raw_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     detail_id = excluded.detail_id, filing_date = excluded.filing_date, \
     progress = excluded.progress, penalty_decision = excluded.penalty_decision, \
     penalty_published_date = excluded.penalty_published_date, \
     case_type = excluded.case_type, extension = excluded.extension, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_GUARANTEE: &str =
    "INSERT INTO stock_guarantees(code, row_key, report_date, guarantor, guaranteed_party, \
     amount, currency, guarantee_type, completed_text, related_party_text, actual_date, term, \
     query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     report_date = excluded.report_date, guarantor = excluded.guarantor, \
     guaranteed_party = excluded.guaranteed_party, amount = excluded.amount, \
     currency = excluded.currency, guarantee_type = excluded.guarantee_type, \
     completed_text = excluded.completed_text, related_party_text = excluded.related_party_text, \
     actual_date = excluded.actual_date, term = excluded.term, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_NORTHBOUND_HOLDING: &str =
    "INSERT INTO stock_northbound_holdings(code, metric_date, holding_pct, holding_shares, \
     change_shares, change_pct, close_price, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
     ON CONFLICT(code, metric_date, query_key, source) DO UPDATE SET \
     holding_pct = excluded.holding_pct, holding_shares = excluded.holding_shares, \
     change_shares = excluded.change_shares, change_pct = excluded.change_pct, \
     close_price = excluded.close_price, fetched_at = excluded.fetched_at, \
     run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_ALLOTMENT_DATE: &str =
    "INSERT INTO stock_allotment_dates(code, allotment_date, query_key, source, fetched_at, \
     run_id, raw_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
     ON CONFLICT(code, allotment_date, query_key, source) DO UPDATE SET \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_ALLOTMENT_DETAIL: &str =
    "INSERT INTO stock_allotment_details(code, allotment_date, row_key, institution_name, \
     shareholder_id, detail_param, detail_flag, allotted_shares, subscribed_shares, \
     allotted_amount, lockup_months, institution_type, unlock_date, query_key, source, \
     fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18) \
     ON CONFLICT(code, allotment_date, row_key, query_key, source) DO UPDATE SET \
     institution_name = excluded.institution_name, shareholder_id = excluded.shareholder_id, \
     detail_param = excluded.detail_param, detail_flag = excluded.detail_flag, \
     allotted_shares = excluded.allotted_shares, subscribed_shares = excluded.subscribed_shares, \
     allotted_amount = excluded.allotted_amount, lockup_months = excluded.lockup_months, \
     institution_type = excluded.institution_type, unlock_date = excluded.unlock_date, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_INDEX_CHANGE: &str =
    "INSERT INTO stock_index_changes(code, row_key, announce_date, direction, index_name, \
     announce_day_pct, adjust_date, adjust_day_pct, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     announce_date = excluded.announce_date, direction = excluded.direction, \
     index_name = excluded.index_name, announce_day_pct = excluded.announce_day_pct, \
     adjust_date = excluded.adjust_date, adjust_day_pct = excluded.adjust_day_pct, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_F10_RAW_ROW: &str =
    "INSERT INTO stock_f10_raw_rows(code, entry, section, query_key, result_set, row_ordinal, \
     row_key, columns_json, row_cells_json, row_json, source, fetched_at, run_id) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
     ON CONFLICT(code, entry, section, query_key, result_set, row_ordinal, source) DO UPDATE SET \
     row_key = excluded.row_key, columns_json = excluded.columns_json, \
     row_cells_json = excluded.row_cells_json, row_json = excluded.row_json, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id";

const SQL_STOCK_SHAREHOLDER_RANKING: &str =
    "INSERT INTO stock_shareholder_rankings(code, peer_code, peer_name, market, \
     shareholder_count, change_pct, row_order, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
     ON CONFLICT(code, peer_code, query_key, source) DO UPDATE SET \
     peer_name = excluded.peer_name, market = excluded.market, \
     shareholder_count = excluded.shareholder_count, change_pct = excluded.change_pct, \
     row_order = excluded.row_order, fetched_at = excluded.fetched_at, \
     run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_TOP_CIRCULATING_SNAPSHOT: &str =
    "INSERT INTO stock_top_circulating_snapshots(code, report_date, total_shares, \
     circulating_shares, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
     ON CONFLICT(code, report_date, query_key, source) DO UPDATE SET \
     total_shares = excluded.total_shares, circulating_shares = excluded.circulating_shares, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_BOND_HOLDER: &str =
    "INSERT INTO stock_bond_holders(code, row_key, bond_code, bond_name, holding_count, \
     holding_pct, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     bond_code = excluded.bond_code, bond_name = excluded.bond_name, \
     holding_count = excluded.holding_count, holding_pct = excluded.holding_pct, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_OVERALL_RATING: &str =
    "INSERT INTO stock_overall_ratings(code, as_of_date, total_score, industry_rank, \
     industry_total, market_rank, market_total, beat_market_pct, capital_score, \
     fundamental_score, news_score, theme_score, industry_name, stock_name, query_key, \
     source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19) \
     ON CONFLICT(code, as_of_date, query_key, source) DO UPDATE SET \
     total_score = excluded.total_score, industry_rank = excluded.industry_rank, \
     industry_total = excluded.industry_total, market_rank = excluded.market_rank, \
     market_total = excluded.market_total, beat_market_pct = excluded.beat_market_pct, \
     capital_score = excluded.capital_score, fundamental_score = excluded.fundamental_score, \
     news_score = excluded.news_score, theme_score = excluded.theme_score, \
     industry_name = excluded.industry_name, stock_name = excluded.stock_name, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_RESEARCH_REPORT: &str =
    "INSERT INTO stock_research_reports(code, row_key, detail_id, title, rating, analyst, \
     report_date, server_flag, attachment, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     detail_id = excluded.detail_id, title = excluded.title, rating = excluded.rating, \
     analyst = excluded.analyst, report_date = excluded.report_date, \
     server_flag = excluded.server_flag, attachment = excluded.attachment, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_SUPERVISION_MEASURE: &str =
    "INSERT INTO stock_supervision_measures(code, row_key, publish_date, target, measure, \
     content, link, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     publish_date = excluded.publish_date, target = excluded.target, \
     measure = excluded.measure, content = excluded.content, link = excluded.link, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_FINANCE_REVIEW: &str =
    "INSERT INTO stock_finance_reviews(code, row_key, detail_id, title, institution, \
     review_date, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
     ON CONFLICT(code, row_key, query_key, source) DO UPDATE SET \
     detail_id = excluded.detail_id, title = excluded.title, \
     institution = excluded.institution, review_date = excluded.review_date, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_NEWS_CACHE: &str =
    "INSERT INTO stock_news_cache(code, kind, row_key, rec_id, title, issue_date, redistime, \
     tableid, typecode, typename, url, source_name, relatecolumn, roadshow_type, start_date, \
     start_time, end_time, summary, query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
     ?19, ?20, ?21, ?22, ?23) \
     ON CONFLICT(code, kind, row_key, query_key, source) DO UPDATE SET \
     rec_id = excluded.rec_id, title = excluded.title, issue_date = excluded.issue_date, \
     redistime = excluded.redistime, tableid = excluded.tableid, typecode = excluded.typecode, \
     typename = excluded.typename, url = excluded.url, source_name = excluded.source_name, \
     relatecolumn = excluded.relatecolumn, roadshow_type = excluded.roadshow_type, \
     start_date = excluded.start_date, start_time = excluded.start_time, \
     end_time = excluded.end_time, summary = excluded.summary, \
     fetched_at = excluded.fetched_at, run_id = excluded.run_id, raw_json = excluded.raw_json";

const SQL_STOCK_DETAIL_BODY: &str =
    "INSERT INTO stock_detail_bodies(detail_type, record_id, title, content, content_hash, \
     query_key, source, fetched_at, run_id, raw_json) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
     ON CONFLICT(detail_type, record_id, query_key, source) DO UPDATE SET \
     title = excluded.title, content = excluded.content, \
     content_hash = excluded.content_hash, fetched_at = excluded.fetched_at, \
     run_id = excluded.run_id, raw_json = excluded.raw_json";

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

    pub fn upsert_stock_controller(&self, row: &StockControllerRow) -> Result<()> {
        write_stock_controller(self.conn, row)
    }

    pub fn upsert_stock_top_shareholder(&self, row: &StockTopShareholderRow) -> Result<()> {
        write_stock_top_shareholder(self.conn, row)
    }

    pub fn upsert_stock_shareholder_change(&self, row: &StockShareholderChangeRow) -> Result<()> {
        write_stock_shareholder_change(self.conn, row)
    }

    pub fn upsert_stock_shareholder_change_plan(
        &self,
        row: &StockShareholderChangePlanRow,
    ) -> Result<()> {
        write_stock_shareholder_change_plan(self.conn, row)
    }

    pub fn upsert_stock_institution(&self, row: &StockInstitutionRow) -> Result<()> {
        write_stock_institution(self.conn, row)
    }

    pub fn upsert_stock_institution_type(&self, row: &StockInstitutionTypeRow) -> Result<()> {
        write_stock_institution_type(self.conn, row)
    }

    pub fn upsert_stock_profit_forecast(&self, row: &StockProfitForecastRow) -> Result<()> {
        write_stock_profit_forecast(self.conn, row)
    }

    pub fn upsert_stock_profit_forecast_actual(
        &self,
        row: &StockProfitForecastActualRow,
    ) -> Result<()> {
        write_stock_profit_forecast_actual(self.conn, row)
    }

    pub fn upsert_stock_finance_diagnosis(&self, row: &StockFinanceDiagnosisRow) -> Result<()> {
        write_stock_finance_diagnosis(self.conn, row)
    }

    pub fn upsert_stock_violation(&self, row: &StockViolationRow) -> Result<()> {
        write_stock_violation(self.conn, row)
    }

    pub fn upsert_stock_guarantee(&self, row: &StockGuaranteeRow) -> Result<()> {
        write_stock_guarantee(self.conn, row)
    }

    pub fn upsert_stock_northbound_holding(&self, row: &StockNorthboundHoldingRow) -> Result<()> {
        write_stock_northbound_holding(self.conn, row)
    }

    pub fn upsert_stock_allotment_date(&self, row: &StockAllotmentDateRow) -> Result<()> {
        write_stock_allotment_date(self.conn, row)
    }

    pub fn upsert_stock_allotment_detail(&self, row: &StockAllotmentDetailRow) -> Result<()> {
        write_stock_allotment_detail(self.conn, row)
    }

    pub fn upsert_stock_index_change(&self, row: &StockIndexChangeRow) -> Result<()> {
        write_stock_index_change(self.conn, row)
    }

    pub fn upsert_stock_f10_raw_row(&self, row: &StockF10RawRow) -> Result<()> {
        write_stock_f10_raw_row(self.conn, row)
    }

    pub fn upsert_stock_shareholder_ranking(&self, row: &StockShareholderRankingRow) -> Result<()> {
        write_stock_shareholder_ranking(self.conn, row)
    }

    pub fn upsert_stock_top_circulating_snapshot(
        &self,
        row: &StockTopCirculatingSnapshotRow,
    ) -> Result<()> {
        write_stock_top_circulating_snapshot(self.conn, row)
    }

    pub fn upsert_stock_bond_holder(&self, row: &StockBondHolderRow) -> Result<()> {
        write_stock_bond_holder(self.conn, row)
    }

    pub fn upsert_stock_overall_rating(&self, row: &StockOverallRatingRow) -> Result<()> {
        write_stock_overall_rating(self.conn, row)
    }

    pub fn upsert_stock_research_report(&self, row: &StockResearchReportRow) -> Result<()> {
        write_stock_research_report(self.conn, row)
    }

    pub fn upsert_stock_supervision_measure(&self, row: &StockSupervisionMeasureRow) -> Result<()> {
        write_stock_supervision_measure(self.conn, row)
    }

    pub fn upsert_stock_finance_review(&self, row: &StockFinanceReviewRow) -> Result<()> {
        write_stock_finance_review(self.conn, row)
    }

    pub fn upsert_stock_news_cache(&self, row: &StockNewsCacheRow) -> Result<()> {
        write_stock_news_cache(self.conn, row)
    }

    pub fn upsert_stock_detail_body(&self, row: &StockDetailBodyRow) -> Result<()> {
        write_stock_detail_body(self.conn, row)
    }

    pub fn clear_stock_research_reports(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(self.conn, "stock_research_reports", code, query_key, source)
    }

    pub fn clear_stock_supervision_measures(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(
            self.conn,
            "stock_supervision_measures",
            code,
            query_key,
            source,
        )
    }

    pub fn clear_stock_finance_reviews(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(self.conn, "stock_finance_reviews", code, query_key, source)
    }

    pub fn clear_stock_news_cache(&self, code: &str, query_key: &str, source: &str) -> Result<()> {
        clear_stock_variant(self.conn, "stock_news_cache", code, query_key, source)
    }

    pub fn clear_stock_detail_bodies(
        &self,
        detail_type: &str,
        record_id: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        self.conn.execute(
            "DELETE FROM stock_detail_bodies WHERE detail_type = ?1 AND record_id = ?2 \
             AND query_key = ?3 AND source = ?4",
            params![detail_type, record_id, query_key, source],
        )?;
        Ok(())
    }

    pub fn clear_stock_violations(&self, code: &str, query_key: &str, source: &str) -> Result<()> {
        clear_stock_variant(self.conn, "stock_violations", code, query_key, source)
    }

    pub fn clear_stock_guarantees(&self, code: &str, query_key: &str, source: &str) -> Result<()> {
        clear_stock_variant(self.conn, "stock_guarantees", code, query_key, source)
    }

    pub fn clear_stock_northbound_holdings(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(
            self.conn,
            "stock_northbound_holdings",
            code,
            query_key,
            source,
        )
    }

    pub fn clear_stock_allotment_dates(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(self.conn, "stock_allotment_dates", code, query_key, source)
    }

    pub fn clear_stock_allotment_details(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(
            self.conn,
            "stock_allotment_details",
            code,
            query_key,
            source,
        )
    }

    pub fn clear_stock_index_changes(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(self.conn, "stock_index_changes", code, query_key, source)
    }

    pub fn clear_stock_shareholder_rankings(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(
            self.conn,
            "stock_shareholder_rankings",
            code,
            query_key,
            source,
        )
    }

    pub fn clear_stock_top_circulating_snapshots(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(
            self.conn,
            "stock_top_circulating_snapshots",
            code,
            query_key,
            source,
        )
    }

    pub fn clear_stock_bond_holders(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(self.conn, "stock_bond_holders", code, query_key, source)
    }

    pub fn clear_stock_overall_ratings(
        &self,
        code: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        clear_stock_variant(self.conn, "stock_overall_ratings", code, query_key, source)
    }

    pub fn clear_stock_f10_raw_rows(
        &self,
        code: &str,
        entry: &str,
        section: &str,
        query_key: &str,
        source: &str,
    ) -> Result<()> {
        self.conn.execute(
            "DELETE FROM stock_f10_raw_rows WHERE code = ?1 AND entry = ?2 AND section = ?3 \
             AND query_key = ?4 AND source = ?5",
            params![code, entry, section, query_key, source],
        )?;
        Ok(())
    }

    /// Removes every prior raw row for one request variant regardless of how
    /// its section/source was labelled by an older projection. `query_key`
    /// already hashes the gateway `request_body`, so this cannot touch another
    /// variant of the same endpoint.
    pub fn clear_stock_f10_raw_rows_for_query(
        &self,
        code: &str,
        entry: &str,
        query_key: &str,
    ) -> Result<()> {
        self.conn.execute(
            "DELETE FROM stock_f10_raw_rows WHERE code = ?1 AND entry = ?2 AND query_key = ?3",
            params![code, entry, query_key],
        )?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Sector Center
    // -----------------------------------------------------------------------

    pub fn upsert_sector_catalog(&self, row: &SectorCatalogRow) -> Result<()> {
        crate::sector::write_sector_catalog(self.conn, row)
    }

    pub fn upsert_sector_catalog_minimal(&self, row: &SectorCatalogRow) -> Result<()> {
        crate::sector::write_sector_catalog_minimal(self.conn, row)
    }

    pub fn replace_sector_members(
        &self,
        sector_id: &str,
        source: &str,
        rows: &[SectorMemberRow],
    ) -> Result<usize> {
        crate::sector::replace_sector_members(self.conn, sector_id, source, rows)
    }

    pub fn upsert_sector_snapshot(&self, row: &SectorSnapshotRow) -> Result<()> {
        crate::sector::write_sector_snapshot(self.conn, row)
    }

    pub fn upsert_sector_flow(&self, row: &SectorFlowRow) -> Result<()> {
        crate::sector::write_sector_flow(self.conn, row)
    }

    pub fn upsert_sector_watch(
        &self,
        sector_id: &str,
        note: Option<&str>,
    ) -> Result<(SectorWatchRow, bool)> {
        crate::sector::upsert_sector_watch(self.conn, sector_id, note)
    }

    pub fn remove_sector_watch(&self, sector_id: &str) -> Result<bool> {
        crate::sector::delete_sector_watch(self.conn, sector_id)
    }

    pub fn upsert_sector_alias(
        &self,
        sector_id: &str,
        alias: &str,
        note: Option<&str>,
    ) -> Result<(SectorAliasRow, bool)> {
        crate::sector::upsert_sector_alias(self.conn, sector_id, alias, note)
    }

    pub fn remove_sector_alias(&self, sector_id: &str, alias_key: &str) -> Result<bool> {
        crate::sector::delete_sector_alias(self.conn, sector_id, alias_key)
    }
}

/// Deletes the prior projection for one variant before a re-projection. Table
/// names are compile-time constants from this module, never user input.
fn clear_stock_variant(
    conn: &Connection,
    table: &str,
    code: &str,
    query_key: &str,
    source: &str,
) -> Result<()> {
    let sql = format!("DELETE FROM {table} WHERE code = ?1 AND query_key = ?2 AND source = ?3");
    conn.execute(&sql, params![code, query_key, source])?;
    Ok(())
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

pub(crate) fn write_stock_controller(conn: &Connection, row: &StockControllerRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_CONTROLLER,
        params![
            row.code,
            row.report_date,
            row.controlling_shareholder,
            row.actual_controller,
            row.ultimate_controller,
            row.controlling_share_pct,
            row.controlling_total_pct,
            row.controlling_shares,
            row.control_chain,
            row.control_chain_detail,
            row.controller_summary,
            row.company_full_name,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_top_shareholder(
    conn: &Connection,
    row: &StockTopShareholderRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_TOP_SHAREHOLDER,
        params![
            row.code,
            row.report_date,
            row.shareholder_name,
            row.rank,
            row.shares,
            row.holding_pct,
            row.share_nature,
            row.shareholder_type,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_shareholder_change(
    conn: &Connection,
    row: &StockShareholderChangeRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_SHAREHOLDER_CHANGE,
        params![
            row.code,
            row.start_date,
            row.end_date,
            row.shareholder_name,
            row.avg_price,
            row.change_shares,
            row.shares_after,
            row.change_method,
            row.identity,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_shareholder_change_plan(
    conn: &Connection,
    row: &StockShareholderChangePlanRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_SHAREHOLDER_CHANGE_PLAN,
        params![
            row.code,
            row.latest_announcement_date,
            row.shareholder_name,
            row.detail_record_id,
            row.direction,
            row.shareholder_identity,
            row.planned_max_shares,
            row.planned_max_pct,
            row.planned_max_amount,
            row.start_date,
            row.end_date,
            row.progress,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_institution(conn: &Connection, row: &StockInstitutionRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_INSTITUTION,
        params![
            row.code,
            row.report_date,
            row.institution_count,
            row.total_shares,
            row.change_shares,
            row.market_value,
            row.holding_pct,
            row.market_value_pct,
            row.avg_shares,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_institution_type(
    conn: &Connection,
    row: &StockInstitutionTypeRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_INSTITUTION_TYPE,
        params![
            row.code,
            row.report_date,
            row.institution_type,
            row.shares,
            row.holding_pct,
            row.change_value,
            row.change_text,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_profit_forecast(
    conn: &Connection,
    row: &StockProfitForecastRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_PROFIT_FORECAST,
        params![
            row.code,
            row.base_year,
            row.alignment_flag,
            row.eps_year1,
            row.eps_year2,
            row.eps_year3,
            row.net_profit_year1,
            row.net_profit_year2,
            row.net_profit_year3,
            row.revenue_year1,
            row.revenue_year2,
            row.revenue_year3,
            row.institution_count,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_profit_forecast_actual(
    conn: &Connection,
    row: &StockProfitForecastActualRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_PROFIT_FORECAST_ACTUAL,
        params![
            row.code,
            row.year,
            row.eps_actual,
            row.net_profit_actual,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_finance_diagnosis(
    conn: &Connection,
    row: &StockFinanceDiagnosisRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_FINANCE_DIAGNOSIS,
        params![
            row.code,
            row.section,
            row.report_date,
            row.stock_name,
            row.benchmark,
            row.rank,
            row.rank_change,
            row.grade_code,
            row.score,
            row.percentile,
            row.z_value,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_violation(conn: &Connection, row: &StockViolationRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_VIOLATION,
        params![
            row.code,
            row.row_key,
            row.detail_id,
            row.filing_date,
            row.progress,
            row.penalty_decision,
            row.penalty_published_date,
            row.case_type,
            row.extension,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_guarantee(conn: &Connection, row: &StockGuaranteeRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_GUARANTEE,
        params![
            row.code,
            row.row_key,
            row.report_date,
            row.guarantor,
            row.guaranteed_party,
            row.amount,
            row.currency,
            row.guarantee_type,
            row.completed_text,
            row.related_party_text,
            row.actual_date,
            row.term,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_northbound_holding(
    conn: &Connection,
    row: &StockNorthboundHoldingRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_NORTHBOUND_HOLDING,
        params![
            row.code,
            row.metric_date,
            row.holding_pct,
            row.holding_shares,
            row.change_shares,
            row.change_pct,
            row.close_price,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_allotment_date(
    conn: &Connection,
    row: &StockAllotmentDateRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_ALLOTMENT_DATE,
        params![
            row.code,
            row.allotment_date,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_allotment_detail(
    conn: &Connection,
    row: &StockAllotmentDetailRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_ALLOTMENT_DETAIL,
        params![
            row.code,
            row.allotment_date,
            row.row_key,
            row.institution_name,
            row.shareholder_id,
            row.detail_param,
            row.detail_flag,
            row.allotted_shares,
            row.subscribed_shares,
            row.allotted_amount,
            row.lockup_months,
            row.institution_type,
            row.unlock_date,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_index_change(conn: &Connection, row: &StockIndexChangeRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_INDEX_CHANGE,
        params![
            row.code,
            row.row_key,
            row.announce_date,
            row.direction,
            row.index_name,
            row.announce_day_pct,
            row.adjust_date,
            row.adjust_day_pct,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_f10_raw_row(conn: &Connection, row: &StockF10RawRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_F10_RAW_ROW,
        params![
            row.code,
            row.entry,
            row.section,
            row.query_key,
            row.result_set,
            row.row_ordinal,
            row.row_key,
            row.columns_json,
            row.row_cells_json,
            row.row_json,
            row.source,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_research_report(
    conn: &Connection,
    row: &StockResearchReportRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_RESEARCH_REPORT,
        params![
            row.code,
            row.row_key,
            row.detail_id,
            row.title,
            row.rating,
            row.analyst,
            row.report_date,
            row.server_flag,
            row.attachment,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_supervision_measure(
    conn: &Connection,
    row: &StockSupervisionMeasureRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_SUPERVISION_MEASURE,
        params![
            row.code,
            row.row_key,
            row.publish_date,
            row.target,
            row.measure,
            row.content,
            row.link,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_finance_review(
    conn: &Connection,
    row: &StockFinanceReviewRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_FINANCE_REVIEW,
        params![
            row.code,
            row.row_key,
            row.detail_id,
            row.title,
            row.institution,
            row.review_date,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_news_cache(conn: &Connection, row: &StockNewsCacheRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_NEWS_CACHE,
        params![
            row.code,
            row.kind,
            row.row_key,
            row.rec_id,
            row.title,
            row.issue_date,
            row.redistime,
            row.tableid,
            row.typecode,
            row.typename,
            row.url,
            row.source_name,
            row.relatecolumn,
            row.roadshow_type,
            row.start_date,
            row.start_time,
            row.end_time,
            row.summary,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_detail_body(conn: &Connection, row: &StockDetailBodyRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_DETAIL_BODY,
        params![
            row.detail_type,
            row.record_id,
            row.title,
            row.content,
            row.content_hash,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_shareholder_ranking(
    conn: &Connection,
    row: &StockShareholderRankingRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_SHAREHOLDER_RANKING,
        params![
            row.code,
            row.peer_code,
            row.peer_name,
            row.market,
            row.shareholder_count,
            row.change_pct,
            row.row_order,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_top_circulating_snapshot(
    conn: &Connection,
    row: &StockTopCirculatingSnapshotRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_TOP_CIRCULATING_SNAPSHOT,
        params![
            row.code,
            row.report_date,
            row.total_shares,
            row.circulating_shares,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_bond_holder(conn: &Connection, row: &StockBondHolderRow) -> Result<()> {
    conn.execute(
        SQL_STOCK_BOND_HOLDER,
        params![
            row.code,
            row.row_key,
            row.bond_code,
            row.bond_name,
            row.holding_count,
            row.holding_pct,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_stock_overall_rating(
    conn: &Connection,
    row: &StockOverallRatingRow,
) -> Result<()> {
    conn.execute(
        SQL_STOCK_OVERALL_RATING,
        params![
            row.code,
            row.as_of_date,
            row.total_score,
            row.industry_rank,
            row.industry_total,
            row.market_rank,
            row.market_total,
            row.beat_market_pct,
            row.capital_score,
            row.fundamental_score,
            row.news_score,
            row.theme_score,
            row.industry_name,
            row.stock_name,
            row.query_key,
            row.source,
            row.fetched_at,
            row.run_id,
            row.raw_json,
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
