//! Sector Center storage helpers.
//!
//! SQL lives here so `Store` and `Batch` stay thin delegations. Every write
//! helper takes a `&Connection`; the caller owns the transaction (a `Batch`
//! inside `Store::write_batch`, or an explicit transaction in tests).

use std::collections::{BTreeSet, HashMap};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, Row};

use crate::model::{
    sector_alias_key, SectorAliasRow, SectorCatalogFilter, SectorCatalogRow, SectorCounts,
    SectorDetailRow, SectorFlowPoint, SectorFlowRow, SectorFlowScope, SectorFlowSeries,
    SectorMemberRow, SectorMembershipRow, SectorOverviewQuery, SectorOverviewRow, SectorSeries,
    SectorSeriesPoint, SectorSnapshotRow, SectorWatchRow,
};
use crate::Result;

const CATALOG_COLUMNS: &str = "sector_id, source, sector_code, sector_name, category, level, \
     parent_id, member_count, raw_json, fetched_at, run_id";
const MEMBER_COLUMNS: &str = "sector_id, stock_code, stock_name, exchange, weight, in_date, \
     source, raw_json, fetched_at, run_id";
const SNAPSHOT_COLUMNS: &str = "sector_id, trade_date, source, index_value, change_pct, \
     change_pct_unit, turnover_amount, amount_unit, turnover_rate, amplitude, up_count, \
     down_count, member_count, lead_stock_code, lead_stock_name, lead_stock_change_pct, \
     raw_json, fetched_at, run_id";
const FLOW_COLUMNS: &str = "sector_id, trade_date, source, stock_code, main_net, \
     main_net_ratio, super_large_net, large_net, medium_net, small_net, main_buy_net, \
     amount_unit, ratio_unit, extra_json, raw_json, fetched_at, run_id";
const WATCH_COLUMNS: &str = "sector_id, note, created_at, updated_at";
const ALIAS_COLUMNS: &str = "alias_key, alias, sector_id, note, created_at, updated_at";

fn catalog_from_row(row: &Row<'_>) -> rusqlite::Result<SectorCatalogRow> {
    Ok(SectorCatalogRow {
        sector_id: row.get(0)?,
        source: row.get(1)?,
        sector_code: row.get(2)?,
        sector_name: row.get(3)?,
        category: row.get(4)?,
        level: row.get(5)?,
        parent_id: row.get(6)?,
        member_count: row.get(7)?,
        raw_json: row.get(8)?,
        fetched_at: row.get(9)?,
        run_id: row.get(10)?,
    })
}

fn member_from_row(row: &Row<'_>) -> rusqlite::Result<SectorMemberRow> {
    Ok(SectorMemberRow {
        sector_id: row.get(0)?,
        stock_code: row.get(1)?,
        stock_name: row.get(2)?,
        exchange: row.get(3)?,
        weight: row.get(4)?,
        in_date: row.get(5)?,
        source: row.get(6)?,
        raw_json: row.get(7)?,
        fetched_at: row.get(8)?,
        run_id: row.get(9)?,
    })
}

fn snapshot_from_row(row: &Row<'_>) -> rusqlite::Result<SectorSnapshotRow> {
    Ok(SectorSnapshotRow {
        sector_id: row.get(0)?,
        trade_date: row.get(1)?,
        source: row.get(2)?,
        index_value: row.get(3)?,
        change_pct: row.get(4)?,
        change_pct_unit: row.get(5)?,
        turnover_amount: row.get(6)?,
        amount_unit: row.get(7)?,
        turnover_rate: row.get(8)?,
        amplitude: row.get(9)?,
        up_count: row.get(10)?,
        down_count: row.get(11)?,
        member_count: row.get(12)?,
        lead_stock_code: row.get(13)?,
        lead_stock_name: row.get(14)?,
        lead_stock_change_pct: row.get(15)?,
        raw_json: row.get(16)?,
        fetched_at: row.get(17)?,
        run_id: row.get(18)?,
    })
}

fn flow_from_row(row: &Row<'_>) -> rusqlite::Result<SectorFlowRow> {
    Ok(SectorFlowRow {
        sector_id: row.get(0)?,
        trade_date: row.get(1)?,
        source: row.get(2)?,
        stock_code: row.get(3)?,
        main_net: row.get(4)?,
        main_net_ratio: row.get(5)?,
        super_large_net: row.get(6)?,
        large_net: row.get(7)?,
        medium_net: row.get(8)?,
        small_net: row.get(9)?,
        main_buy_net: row.get(10)?,
        amount_unit: row.get(11)?,
        ratio_unit: row.get(12)?,
        extra_json: row.get(13)?,
        raw_json: row.get(14)?,
        fetched_at: row.get(15)?,
        run_id: row.get(16)?,
    })
}

fn watch_from_row(row: &Row<'_>) -> rusqlite::Result<SectorWatchRow> {
    Ok(SectorWatchRow {
        sector_id: row.get(0)?,
        note: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

fn alias_from_row(row: &Row<'_>) -> rusqlite::Result<SectorAliasRow> {
    Ok(SectorAliasRow {
        alias_key: row.get(0)?,
        alias: row.get(1)?,
        sector_id: row.get(2)?,
        note: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn unit_or_unknown(value: &str) -> &str {
    if value.trim().is_empty() {
        "unknown"
    } else {
        value
    }
}

fn source_priority(source: &str) -> i64 {
    match source {
        "f10" => 1,
        "em" => 2,
        "kph" => 3,
        "money_flow.daily" => 4,
        _ => 9,
    }
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

// ---------------------------------------------------------------------------
// Writes
// ---------------------------------------------------------------------------

pub(crate) fn write_sector_catalog(conn: &Connection, row: &SectorCatalogRow) -> Result<()> {
    conn.execute(
        "INSERT INTO sector_catalog(sector_id, source, sector_code, sector_name, category, \
         level, parent_id, member_count, raw_json, fetched_at, run_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
         ON CONFLICT(sector_id) DO UPDATE SET \
         source = excluded.source, sector_code = excluded.sector_code, \
         sector_name = excluded.sector_name, category = excluded.category, \
         level = excluded.level, parent_id = excluded.parent_id, \
         member_count = excluded.member_count, raw_json = excluded.raw_json, \
         fetched_at = excluded.fetched_at, run_id = excluded.run_id",
        params![
            row.sector_id,
            row.source,
            row.sector_code,
            row.sector_name,
            row.category,
            row.level,
            row.parent_id,
            row.member_count,
            row.raw_json,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

/// Inserts a minimal catalog row only when no row exists for `sector_id`.
/// Existing names, categories and raw payloads are never overwritten.
pub(crate) fn write_sector_catalog_minimal(
    conn: &Connection,
    row: &SectorCatalogRow,
) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sector_catalog(sector_id, source, sector_code, sector_name, \
         category, level, parent_id, member_count, raw_json, fetched_at, run_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            row.sector_id,
            row.source,
            row.sector_code,
            row.sector_name,
            row.category,
            row.level,
            row.parent_id,
            row.member_count,
            row.raw_json,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

/// Replaces all members of one `(sector_id, source)` pair. An empty slice is a
/// no-op and deliberately keeps existing members: an upstream wobble that
/// returns no rows must not wipe the local membership.
pub(crate) fn replace_sector_members(
    conn: &Connection,
    sector_id: &str,
    source: &str,
    rows: &[SectorMemberRow],
) -> Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    conn.execute(
        "DELETE FROM sector_members WHERE sector_id = ?1 AND source = ?2",
        params![sector_id, source],
    )?;
    let mut written = 0usize;
    for row in rows {
        conn.execute(
            "INSERT INTO sector_members(sector_id, stock_code, stock_name, exchange, weight, \
             in_date, source, raw_json, fetched_at, run_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT(sector_id, stock_code) DO UPDATE SET \
             stock_name = excluded.stock_name, exchange = excluded.exchange, \
             weight = excluded.weight, in_date = excluded.in_date, source = excluded.source, \
             raw_json = excluded.raw_json, fetched_at = excluded.fetched_at, \
             run_id = excluded.run_id",
            params![
                row.sector_id,
                row.stock_code,
                row.stock_name,
                row.exchange,
                row.weight,
                row.in_date,
                row.source,
                row.raw_json,
                row.fetched_at,
                row.run_id,
            ],
        )?;
        written += 1;
    }
    Ok(written)
}

pub(crate) fn write_sector_snapshot(conn: &Connection, row: &SectorSnapshotRow) -> Result<()> {
    conn.execute(
        "INSERT INTO sector_snapshots(sector_id, trade_date, source, index_value, change_pct, \
         change_pct_unit, turnover_amount, amount_unit, turnover_rate, amplitude, up_count, \
         down_count, member_count, lead_stock_code, lead_stock_name, lead_stock_change_pct, \
         raw_json, fetched_at, run_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
         ?18, ?19) \
         ON CONFLICT(sector_id, trade_date, source) DO UPDATE SET \
         index_value = excluded.index_value, change_pct = excluded.change_pct, \
         change_pct_unit = excluded.change_pct_unit, \
         turnover_amount = excluded.turnover_amount, amount_unit = excluded.amount_unit, \
         turnover_rate = excluded.turnover_rate, amplitude = excluded.amplitude, \
         up_count = excluded.up_count, down_count = excluded.down_count, \
         member_count = excluded.member_count, lead_stock_code = excluded.lead_stock_code, \
         lead_stock_name = excluded.lead_stock_name, \
         lead_stock_change_pct = excluded.lead_stock_change_pct, \
         raw_json = excluded.raw_json, fetched_at = excluded.fetched_at, \
         run_id = excluded.run_id",
        params![
            row.sector_id,
            row.trade_date,
            row.source,
            row.index_value,
            row.change_pct,
            unit_or_unknown(&row.change_pct_unit),
            row.turnover_amount,
            unit_or_unknown(&row.amount_unit),
            row.turnover_rate,
            row.amplitude,
            row.up_count,
            row.down_count,
            row.member_count,
            row.lead_stock_code,
            row.lead_stock_name,
            row.lead_stock_change_pct,
            row.raw_json,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn write_sector_flow(conn: &Connection, row: &SectorFlowRow) -> Result<()> {
    conn.execute(
        "INSERT INTO sector_flows(sector_id, trade_date, source, stock_code, main_net, \
         main_net_ratio, super_large_net, large_net, medium_net, small_net, main_buy_net, \
         amount_unit, ratio_unit, extra_json, raw_json, fetched_at, run_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
         ON CONFLICT(sector_id, trade_date, source, stock_code) DO UPDATE SET \
         main_net = excluded.main_net, main_net_ratio = excluded.main_net_ratio, \
         super_large_net = excluded.super_large_net, large_net = excluded.large_net, \
         medium_net = excluded.medium_net, small_net = excluded.small_net, \
         main_buy_net = excluded.main_buy_net, amount_unit = excluded.amount_unit, \
         ratio_unit = excluded.ratio_unit, extra_json = excluded.extra_json, \
         raw_json = excluded.raw_json, fetched_at = excluded.fetched_at, \
         run_id = excluded.run_id",
        params![
            row.sector_id,
            row.trade_date,
            row.source,
            row.stock_code,
            row.main_net,
            row.main_net_ratio,
            row.super_large_net,
            row.large_net,
            row.medium_net,
            row.small_net,
            row.main_buy_net,
            unit_or_unknown(&row.amount_unit),
            unit_or_unknown(&row.ratio_unit),
            row.extra_json,
            row.raw_json,
            row.fetched_at,
            row.run_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn upsert_sector_watch(
    conn: &Connection,
    sector_id: &str,
    note: Option<&str>,
) -> Result<(SectorWatchRow, bool)> {
    let existing = get_sector_watch(conn, sector_id)?;
    let created = existing.is_none();
    if created {
        conn.execute(
            "INSERT INTO sector_watchlist(sector_id, note, created_at, updated_at) \
             VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), \
             strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
            params![sector_id, note],
        )?;
    } else {
        conn.execute(
            "UPDATE sector_watchlist SET note = ?2, \
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE sector_id = ?1",
            params![sector_id, note],
        )?;
    }
    let row = get_sector_watch(conn, sector_id)?
        .ok_or_else(|| crate::StoreError::Invalid("sector watch row disappeared".to_owned()))?;
    Ok((row, created))
}

pub(crate) fn delete_sector_watch(conn: &Connection, sector_id: &str) -> Result<bool> {
    let changed = conn.execute(
        "DELETE FROM sector_watchlist WHERE sector_id = ?1",
        params![sector_id],
    )?;
    Ok(changed > 0)
}

pub(crate) fn upsert_sector_alias(
    conn: &Connection,
    sector_id: &str,
    alias: &str,
    note: Option<&str>,
) -> Result<(SectorAliasRow, bool)> {
    let alias_text = alias.trim();
    let key = sector_alias_key(alias_text);
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sector_aliases WHERE alias_key = ?1 AND sector_id = ?2)",
        params![key, sector_id],
        |row| row.get(0),
    )?;
    let created = !exists;
    if created {
        conn.execute(
            "INSERT INTO sector_aliases(alias_key, alias, sector_id, note, created_at, \
             updated_at) VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), \
             strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
            params![key, alias_text, sector_id, note],
        )?;
    } else {
        conn.execute(
            "UPDATE sector_aliases SET alias = ?3, note = ?4, \
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
             WHERE alias_key = ?1 AND sector_id = ?2",
            params![key, sector_id, alias_text, note],
        )?;
    }
    let row = get_sector_alias(conn, sector_id, &key)?
        .ok_or_else(|| crate::StoreError::Invalid("sector alias row disappeared".to_owned()))?;
    Ok((row, created))
}

pub(crate) fn delete_sector_alias(
    conn: &Connection,
    sector_id: &str,
    alias_key: &str,
) -> Result<bool> {
    let changed = conn.execute(
        "DELETE FROM sector_aliases WHERE sector_id = ?1 AND alias_key = ?2",
        params![sector_id, alias_key],
    )?;
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// Catalog / members
// ---------------------------------------------------------------------------

pub(crate) fn get_sector_catalog(
    conn: &Connection,
    sector_id: &str,
) -> Result<Option<SectorCatalogRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {CATALOG_COLUMNS} FROM sector_catalog WHERE sector_id = ?1"
    ))?;
    let mut rows = statement.query(params![sector_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(catalog_from_row(row)?)),
        None => Ok(None),
    }
}

pub(crate) fn list_sector_catalog(
    conn: &Connection,
    filter: &SectorCatalogFilter,
) -> Result<(Vec<SectorCatalogRow>, i64)> {
    let mut clauses = vec!["1 = 1".to_owned()];
    let mut values: Vec<SqlValue> = Vec::new();
    if let Some(category) = trimmed(filter.category.as_deref()) {
        clauses.push("category = ?".to_owned());
        values.push(SqlValue::Text(category.to_owned()));
    }
    if let Some(source) = trimmed(filter.source.as_deref()) {
        clauses.push("source = ?".to_owned());
        values.push(SqlValue::Text(source.to_owned()));
    }
    if let Some(q) = trimmed(filter.q.as_deref()) {
        clauses.push(
            "(instr(lower(sector_code), lower(?)) > 0 \
              OR instr(lower(sector_name), lower(?)) > 0 \
              OR instr(lower(sector_id), lower(?)) > 0 \
              OR EXISTS (SELECT 1 FROM sector_aliases al \
                         WHERE al.sector_id = sector_catalog.sector_id \
                         AND instr(lower(al.alias_key), lower(?)) > 0))"
                .to_owned(),
        );
        for _ in 0..4 {
            values.push(SqlValue::Text(q.to_owned()));
        }
    }
    if filter.watched_only {
        clauses.push(
            "EXISTS (SELECT 1 FROM sector_watchlist w \
             WHERE w.sector_id = sector_catalog.sector_id)"
                .to_owned(),
        );
    }
    let where_sql = format!("WHERE {}", clauses.join(" AND "));
    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM sector_catalog {where_sql}"),
        params_from_iter(values.iter()),
        |row| row.get(0),
    )?;

    let mut page_values = values;
    page_values.push(SqlValue::Integer(filter.limit.clamp(1, 1000)));
    page_values.push(SqlValue::Integer(filter.offset.max(0)));
    let mut statement = conn.prepare(&format!(
        "SELECT {CATALOG_COLUMNS} FROM sector_catalog {where_sql} \
         ORDER BY sector_id ASC LIMIT ? OFFSET ?"
    ))?;
    let mut rows = statement.query(params_from_iter(page_values.iter()))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(catalog_from_row(row)?);
    }
    Ok((out, total))
}

pub(crate) fn list_sector_members(
    conn: &Connection,
    sector_id: &str,
    q: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<(Vec<SectorMemberRow>, i64)> {
    list_sector_members_paged(conn, sector_id, q, None, limit, offset)
}

/// Member page with SQL-side optional source filtering so callers do not
/// pre-truncate a 2000-row slice before filtering and counting.
pub(crate) fn list_sector_members_paged(
    conn: &Connection,
    sector_id: &str,
    q: Option<&str>,
    source: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<(Vec<SectorMemberRow>, i64)> {
    let mut clauses = vec!["sector_id = ?".to_owned()];
    let mut values = vec![SqlValue::Text(sector_id.to_owned())];
    if let Some(source) = trimmed(source) {
        clauses.push("source = ?".to_owned());
        values.push(SqlValue::Text(source.to_owned()));
    }
    if let Some(q) = trimmed(q) {
        clauses.push(
            "(instr(lower(stock_code), lower(?)) > 0 \
              OR instr(lower(COALESCE(stock_name, '')), lower(?)) > 0 \
              OR EXISTS (SELECT 1 FROM sector_catalog c \
                         WHERE c.sector_id = sector_members.sector_id \
                         AND instr(lower(c.sector_name), lower(?)) > 0))"
                .to_owned(),
        );
        for _ in 0..3 {
            values.push(SqlValue::Text(q.to_owned()));
        }
    }
    let where_sql = format!("WHERE {}", clauses.join(" AND "));
    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM sector_members {where_sql}"),
        params_from_iter(values.iter()),
        |row| row.get(0),
    )?;
    let mut page_values = values;
    page_values.push(SqlValue::Integer(limit.clamp(1, 2000)));
    page_values.push(SqlValue::Integer(offset.max(0)));
    let mut statement = conn.prepare(&format!(
        "SELECT {MEMBER_COLUMNS} FROM sector_members {where_sql} \
         ORDER BY stock_code ASC LIMIT ? OFFSET ?"
    ))?;
    let mut rows = statement.query(params_from_iter(page_values.iter()))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(member_from_row(row)?);
    }
    Ok((out, total))
}

pub(crate) fn list_sectors_for_stock(
    conn: &Connection,
    stock_code: &str,
) -> Result<Vec<SectorMembershipRow>> {
    let mut statement = conn.prepare(
        "SELECT c.sector_id, c.sector_code, c.sector_name, c.category, c.source, \
         MAX(m.fetched_at) AS as_of \
         FROM sector_members m JOIN sector_catalog c ON c.sector_id = m.sector_id \
         WHERE m.stock_code = ?1 \
         GROUP BY c.sector_id, c.sector_code, c.sector_name, c.category, c.source \
         ORDER BY c.sector_id ASC",
    )?;
    let mut rows = statement.query(params![stock_code])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(SectorMembershipRow {
            sector_id: row.get(0)?,
            sector_code: row.get(1)?,
            sector_name: row.get(2)?,
            category: row.get(3)?,
            source: row.get(4)?,
            as_of: row.get(5)?,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Snapshots / flows
// ---------------------------------------------------------------------------

pub(crate) fn list_sector_snapshots(
    conn: &Connection,
    sector_id: &str,
    from: Option<&str>,
    to: Option<&str>,
    limit: i64,
) -> Result<Vec<SectorSnapshotRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {SNAPSHOT_COLUMNS} FROM sector_snapshots \
         WHERE sector_id = ?1 AND (?2 IS NULL OR trade_date >= ?2) \
         AND (?3 IS NULL OR trade_date <= ?3) \
         ORDER BY trade_date DESC, source ASC, fetched_at DESC LIMIT ?4"
    ))?;
    let mut rows = statement.query(params![
        sector_id,
        trimmed(from),
        trimmed(to),
        limit.clamp(1, 2000)
    ])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(snapshot_from_row(row)?);
    }
    Ok(out)
}

/// Filtered, deduplicated snapshot page. `days = Some(n)` selects the latest n
/// distinct trade dates after filters are applied; `None` keeps the explicit
/// date range. Filtering, deduplication and pagination all run in SQL so large
/// sectors are never truncated before source/date filtering.
#[allow(clippy::too_many_arguments)]
pub(crate) fn list_sector_snapshots_windowed(
    conn: &Connection,
    sector_id: &str,
    source: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    days: Option<i64>,
    limit: i64,
    offset: i64,
) -> Result<Vec<SectorSnapshotRow>> {
    let days = days.map(|value| value.clamp(1, 366));
    let limit = limit.clamp(1, 10_000);
    let offset = offset.max(0);
    let sql = format!(
        "WITH ranked AS ( \
           SELECT {SNAPSHOT_COLUMNS}, \
                  ROW_NUMBER() OVER (PARTITION BY trade_date, source \
                    ORDER BY fetched_at DESC, rowid DESC) AS rn \
           FROM sector_snapshots \
           WHERE sector_id = ?1 AND trade_date IS NOT NULL \
             AND (?2 IS NULL OR source = ?2) \
             AND (?3 IS NULL OR trade_date >= ?3) \
             AND (?4 IS NULL OR trade_date <= ?4) \
         ), dedup AS ( \
           SELECT * FROM ranked WHERE rn = 1 \
         ) \
         SELECT {SNAPSHOT_COLUMNS} FROM dedup d \
         WHERE ?5 IS NULL OR d.trade_date IN ( \
           SELECT trade_date FROM dedup ORDER BY trade_date DESC LIMIT ?5 \
         ) \
         ORDER BY d.trade_date DESC, d.source ASC \
         LIMIT ?6 OFFSET ?7"
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params![
        sector_id,
        trimmed(source),
        trimmed(from),
        trimmed(to),
        days,
        limit,
        offset
    ])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(snapshot_from_row(row)?);
    }
    Ok(out)
}

pub(crate) fn list_sector_series(
    conn: &Connection,
    sector_id: &str,
    as_of: &str,
    days: i64,
    source: Option<&str>,
) -> Result<SectorSeries> {
    let days = days.clamp(1, 366);
    let available_sources = distinct_sources(conn, "sector_snapshots", "", sector_id, as_of)?;
    if available_sources.is_empty() {
        return Ok(SectorSeries {
            series_source: None,
            available_sources,
            chart_metric: None,
            series: Vec::new(),
        });
    }
    // The 7-day window is the most recent `days` distinct trade dates for the
    // sector across all usable sources, never each source's own private window.
    let mut window_statement = conn.prepare(
        "SELECT DISTINCT trade_date FROM sector_snapshots \
         WHERE sector_id = ?1 AND source <> 'tdx' AND trade_date IS NOT NULL \
           AND trade_date <= ?2 \
         ORDER BY trade_date DESC LIMIT ?3",
    )?;
    let mut window_rows = window_statement.query(params![sector_id, as_of, days])?;
    let mut window_dates: Vec<String> = Vec::new();
    while let Some(row) = window_rows.next()? {
        window_dates.push(row.get(0)?);
    }
    let wanted = trimmed(source);
    let mut candidates: Vec<(String, i64, Option<String>)> = Vec::new();
    for candidate in &available_sources {
        // `tdx` has no snapshot adapter; a stray source label must not win a
        // chart series over f10/em/kph or distort the shared date window.
        if candidate == "tdx" {
            continue;
        }
        if let Some(wanted) = wanted {
            if candidate != wanted {
                continue;
            }
        }
        let mut statement = conn.prepare(
            "WITH window_dates AS ( \
               SELECT DISTINCT trade_date FROM sector_snapshots \
               WHERE sector_id = ?1 AND source <> 'tdx' AND trade_date IS NOT NULL \
                 AND trade_date <= ?3 \
               ORDER BY trade_date DESC LIMIT ?4 \
             ), dedup AS ( \
               SELECT trade_date, index_value, change_pct, fetched_at, \
                      ROW_NUMBER() OVER (PARTITION BY trade_date \
                        ORDER BY fetched_at DESC, rowid DESC) AS rn \
               FROM sector_snapshots \
               WHERE sector_id = ?1 AND source = ?2 AND trade_date IS NOT NULL \
                 AND trade_date <= ?3 \
             ) \
             SELECT COUNT(CASE WHEN d.index_value IS NOT NULL OR d.change_pct IS NOT NULL \
                         THEN 1 END), MAX(d.fetched_at) \
             FROM dedup d JOIN window_dates w ON w.trade_date = d.trade_date \
             WHERE d.rn = 1",
        )?;
        let (point_count, max_fetched_at): (i64, Option<String>) = statement
            .query_row(params![sector_id, candidate, as_of, days], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        candidates.push((candidate.clone(), point_count, max_fetched_at));
    }
    candidates.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| source_priority(&a.0).cmp(&source_priority(&b.0)))
            .then_with(|| {
                b.2.as_deref()
                    .unwrap_or("")
                    .cmp(a.2.as_deref().unwrap_or(""))
            })
            .then_with(|| a.0.cmp(&b.0))
    });
    let Some((chosen, _, _)) = candidates.first() else {
        return Ok(SectorSeries {
            series_source: None,
            available_sources,
            chart_metric: None,
            series: Vec::new(),
        });
    };
    let mut statement = conn.prepare(
        "WITH window_dates AS ( \
           SELECT DISTINCT trade_date FROM sector_snapshots \
           WHERE sector_id = ?1 AND source <> 'tdx' AND trade_date IS NOT NULL \
             AND trade_date <= ?3 \
           ORDER BY trade_date DESC LIMIT ?4 \
         ), dedup AS ( \
           SELECT trade_date, source, index_value, change_pct, change_pct_unit, \
                  turnover_amount, amount_unit, up_count, down_count, member_count, \
                  ROW_NUMBER() OVER (PARTITION BY trade_date \
                    ORDER BY fetched_at DESC, rowid DESC) AS rn \
           FROM sector_snapshots \
           WHERE sector_id = ?1 AND source = ?2 AND trade_date IS NOT NULL \
             AND trade_date <= ?3 \
         ) \
         SELECT d.trade_date, d.source, d.index_value, d.change_pct, d.change_pct_unit, \
                d.turnover_amount, d.amount_unit, d.up_count, d.down_count, d.member_count \
         FROM dedup d JOIN window_dates w ON w.trade_date = d.trade_date \
         WHERE d.rn = 1 ORDER BY d.trade_date DESC",
    )?;
    let mut rows = statement.query(params![sector_id, chosen, as_of, days])?;
    let mut by_date: HashMap<String, SectorSeriesPoint> = HashMap::new();
    while let Some(row) = rows.next()? {
        let point = SectorSeriesPoint {
            trade_date: row.get(0)?,
            source: row.get(1)?,
            index_value: row.get(2)?,
            change_pct: row.get(3)?,
            change_pct_unit: row.get(4)?,
            turnover_amount: row.get(5)?,
            amount_unit: row.get(6)?,
            up_count: row.get(7)?,
            down_count: row.get(8)?,
            member_count: row.get(9)?,
        };
        by_date.insert(point.trade_date.clone(), point);
    }
    // Keep an explicit slot for every shared-window date. Dates the chosen
    // source did not publish stay NULL so consumers can break the line without
    // borrowing another source's values or shifting older dates into the slot.
    let series: Vec<SectorSeriesPoint> = window_dates
        .into_iter()
        .map(|trade_date| {
            by_date
                .remove(&trade_date)
                .unwrap_or_else(|| SectorSeriesPoint {
                    trade_date,
                    source: chosen.clone(),
                    index_value: None,
                    change_pct: None,
                    change_pct_unit: "unknown".to_owned(),
                    turnover_amount: None,
                    amount_unit: "unknown".to_owned(),
                    up_count: None,
                    down_count: None,
                    member_count: None,
                })
        })
        .collect();
    let chart_metric = if series
        .iter()
        .filter(|point| point.change_pct_unit == "percent_points" && point.change_pct.is_some())
        .count()
        >= 2
    {
        Some("change_pct".to_owned())
    } else if series
        .iter()
        .filter(|point| point.index_value.is_some())
        .count()
        >= 2
    {
        Some("index_value".to_owned())
    } else {
        None
    };
    Ok(SectorSeries {
        series_source: Some(chosen.clone()),
        available_sources,
        chart_metric,
        series,
    })
}

fn distinct_sources(
    conn: &Connection,
    table: &str,
    extra_where: &str,
    sector_id: &str,
    as_of: &str,
) -> Result<Vec<String>> {
    let table = match table {
        "sector_snapshots" => "sector_snapshots",
        "sector_flows" => "sector_flows",
        _ => "sector_snapshots",
    };
    let scope = if extra_where.is_empty() {
        String::new()
    } else {
        format!(" AND {extra_where}")
    };
    let mut statement = conn.prepare(&format!(
        "SELECT DISTINCT source FROM {table} WHERE sector_id = ?1{scope} \
         AND trade_date IS NOT NULL AND trade_date <= ?2 ORDER BY source ASC"
    ))?;
    let mut rows = statement.query(params![sector_id, as_of])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(row.get(0)?);
    }
    Ok(out)
}

fn flow_scope_condition(scope: SectorFlowScope) -> &'static str {
    match scope {
        SectorFlowScope::Sector => "stock_code = ''",
        SectorFlowScope::Member => "stock_code <> ''",
    }
}

pub(crate) fn list_sector_flow_series(
    conn: &Connection,
    sector_id: &str,
    scope: SectorFlowScope,
    as_of: &str,
    days: i64,
    source: Option<&str>,
) -> Result<SectorFlowSeries> {
    let days = days.clamp(1, 366);
    let scope_cond = flow_scope_condition(scope);
    let available_sources = distinct_sources(conn, "sector_flows", scope_cond, sector_id, as_of)?;
    if available_sources.is_empty() {
        return Ok(SectorFlowSeries {
            flow_source: None,
            available_sources,
            series: Vec::new(),
        });
    }
    let wanted = trimmed(source);
    let mut candidates: Vec<(String, i64, Option<String>)> = Vec::new();
    for candidate in &available_sources {
        if let Some(wanted) = wanted {
            if candidate != wanted {
                continue;
            }
        }
        let sql = format!(
            "WITH window_dates AS ( \
               SELECT DISTINCT trade_date FROM sector_flows \
               WHERE sector_id = ?1 AND {scope_cond} AND trade_date IS NOT NULL \
                 AND trade_date <= ?3 \
               ORDER BY trade_date DESC LIMIT ?4 \
             ), dedup AS ( \
               SELECT trade_date, main_net, main_net_ratio, fetched_at, \
                      ROW_NUMBER() OVER (PARTITION BY trade_date, stock_code \
                        ORDER BY fetched_at DESC, rowid DESC) AS rn \
               FROM sector_flows \
               WHERE sector_id = ?1 AND {scope_cond} AND source = ?2 \
                 AND trade_date IS NOT NULL AND trade_date <= ?3 \
             ) \
             SELECT COUNT(CASE WHEN d.main_net IS NOT NULL OR d.main_net_ratio IS NOT NULL \
                         THEN 1 END), MAX(d.fetched_at) \
             FROM dedup d JOIN window_dates w ON w.trade_date = d.trade_date \
             WHERE d.rn = 1"
        );
        let mut statement = conn.prepare(&sql)?;
        let (point_count, max_fetched_at): (i64, Option<String>) = statement
            .query_row(params![sector_id, candidate, as_of, days], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        candidates.push((candidate.clone(), point_count, max_fetched_at));
    }
    candidates.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| source_priority(&a.0).cmp(&source_priority(&b.0)))
            .then_with(|| {
                b.2.as_deref()
                    .unwrap_or("")
                    .cmp(a.2.as_deref().unwrap_or(""))
            })
            .then_with(|| a.0.cmp(&b.0))
    });
    let Some((chosen, _, _)) = candidates.first() else {
        return Ok(SectorFlowSeries {
            flow_source: None,
            available_sources,
            series: Vec::new(),
        });
    };
    let sql = format!(
        "WITH window_dates AS ( \
           SELECT DISTINCT trade_date FROM sector_flows \
           WHERE sector_id = ?1 AND {scope_cond} AND trade_date IS NOT NULL \
             AND trade_date <= ?3 \
           ORDER BY trade_date DESC LIMIT ?4 \
         ), dedup AS ( \
           SELECT trade_date, source, stock_code, main_net, main_net_ratio, amount_unit, \
                  ratio_unit, extra_json, \
                  ROW_NUMBER() OVER (PARTITION BY trade_date, stock_code \
                    ORDER BY fetched_at DESC, rowid DESC) AS rn \
           FROM sector_flows \
           WHERE sector_id = ?1 AND {scope_cond} AND source = ?2 \
             AND trade_date IS NOT NULL AND trade_date <= ?3 \
         ) \
         SELECT d.trade_date, d.source, d.stock_code, d.main_net, d.main_net_ratio, \
                d.amount_unit, d.ratio_unit, d.extra_json \
         FROM dedup d JOIN window_dates w ON w.trade_date = d.trade_date \
         WHERE d.rn = 1 \
         ORDER BY d.trade_date DESC, d.stock_code ASC"
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params![sector_id, chosen, as_of, days])?;
    let mut series = Vec::new();
    while let Some(row) = rows.next()? {
        series.push(SectorFlowPoint {
            trade_date: row.get(0)?,
            source: row.get(1)?,
            stock_code: row.get(2)?,
            main_net: row.get(3)?,
            main_net_ratio: row.get(4)?,
            amount_unit: row.get(5)?,
            ratio_unit: row.get(6)?,
            extra_json: row.get(7)?,
        });
    }
    Ok(SectorFlowSeries {
        flow_source: Some(chosen.clone()),
        available_sources,
        series,
    })
}

pub(crate) fn list_sector_flows(
    conn: &Connection,
    sector_id: &str,
    scope: SectorFlowScope,
    from: Option<&str>,
    to: Option<&str>,
    limit: i64,
) -> Result<Vec<SectorFlowRow>> {
    let scope_cond = flow_scope_condition(scope);
    let sql = format!(
        "SELECT {FLOW_COLUMNS} FROM sector_flows WHERE sector_id = ?1 AND {scope_cond} \
         AND (?2 IS NULL OR trade_date >= ?2) AND (?3 IS NULL OR trade_date <= ?3) \
         ORDER BY trade_date DESC, source ASC, stock_code ASC LIMIT ?4"
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params![
        sector_id,
        trimmed(from),
        trimmed(to),
        limit.clamp(1, 2000)
    ])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(flow_from_row(row)?);
    }
    Ok(out)
}

/// Filtered flow page with SQL-side source/date filtering and pagination.
#[allow(clippy::too_many_arguments)]
pub(crate) fn list_sector_flows_filtered(
    conn: &Connection,
    sector_id: &str,
    scope: SectorFlowScope,
    source: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<SectorFlowRow>> {
    let scope_cond = flow_scope_condition(scope);
    let sql = format!(
        "SELECT {FLOW_COLUMNS} FROM sector_flows WHERE sector_id = ?1 AND {scope_cond} \
         AND (?2 IS NULL OR source = ?2) \
         AND (?3 IS NULL OR trade_date >= ?3) AND (?4 IS NULL OR trade_date <= ?4) \
         ORDER BY trade_date DESC, source ASC, stock_code ASC LIMIT ?5 OFFSET ?6"
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params![
        sector_id,
        trimmed(source),
        trimmed(from),
        trimmed(to),
        limit.clamp(1, 10_000),
        offset.max(0)
    ])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(flow_from_row(row)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------

const OVERVIEW_CTE: &str = "\
WITH
snap_dates AS ( \
    SELECT sector_id, trade_date, \
           ROW_NUMBER() OVER (PARTITION BY sector_id \
             ORDER BY trade_date DESC) AS date_rank \
    FROM ( \
        SELECT DISTINCT sector_id, trade_date \
        FROM sector_snapshots \
        WHERE source <> 'tdx' AND trade_date IS NOT NULL AND trade_date <= ?1 \
    ) \
), \
snap_scores AS ( \
    SELECT s.sector_id AS sector_id, s.source AS source, \
           COUNT(CASE WHEN s.index_value IS NOT NULL OR s.change_pct IS NOT NULL \
                 THEN 1 END) AS point_count, \
           MAX(s.fetched_at) AS max_fetched_at \
    FROM sector_snapshots s \
    JOIN snap_dates d ON d.sector_id = s.sector_id \
      AND d.trade_date = s.trade_date AND d.date_rank <= ?2 \
    WHERE s.source <> 'tdx' AND s.trade_date IS NOT NULL AND s.trade_date <= ?1 \
    GROUP BY s.sector_id, s.source \
), \
snap_source_ranked AS ( \
    SELECT sector_id, source, \
           ROW_NUMBER() OVER ( \
             PARTITION BY sector_id \
             ORDER BY point_count DESC, \
               CASE source WHEN 'f10' THEN 1 WHEN 'em' THEN 2 WHEN 'kph' THEN 3 ELSE 9 END ASC, \
               max_fetched_at DESC, source ASC \
           ) AS src_rank \
    FROM snap_scores \
    WHERE source <> 'tdx' AND (?3 IS NULL OR source = ?3) \
), \
chosen_snap AS ( \
    SELECT sector_id, source AS series_source \
    FROM snap_source_ranked WHERE src_rank = 1 \
), \
latest_snap AS ( \
    SELECT sector_id, trade_date, source, index_value, change_pct, change_pct_unit, \
           turnover_amount, amount_unit, up_count, down_count, member_count \
    FROM ( \
        SELECT s.sector_id, s.trade_date, s.source, s.index_value, s.change_pct, \
               s.change_pct_unit, s.turnover_amount, s.amount_unit, s.up_count, \
               s.down_count, s.member_count, \
               ROW_NUMBER() OVER (PARTITION BY s.sector_id \
                 ORDER BY s.trade_date DESC, s.fetched_at DESC, s.rowid DESC) AS rn \
        FROM sector_snapshots s \
        JOIN chosen_snap c ON c.sector_id = s.sector_id AND c.series_source = s.source \
        WHERE s.trade_date IS NOT NULL AND s.trade_date <= ?1 \
    ) WHERE rn = 1 \
), \
flow_dates AS ( \
    SELECT sector_id, trade_date, \
           ROW_NUMBER() OVER (PARTITION BY sector_id \
             ORDER BY trade_date DESC) AS date_rank \
    FROM ( \
        SELECT DISTINCT sector_id, trade_date \
        FROM sector_flows \
        WHERE stock_code = '' AND trade_date IS NOT NULL AND trade_date <= ?1 \
    ) \
), \
flow_scores AS ( \
    SELECT f.sector_id AS sector_id, f.source AS source, \
           COUNT(CASE WHEN f.main_net IS NOT NULL OR f.main_net_ratio IS NOT NULL \
                 THEN 1 END) AS point_count, \
           MAX(f.fetched_at) AS max_fetched_at \
    FROM sector_flows f \
    JOIN flow_dates d ON d.sector_id = f.sector_id \
      AND d.trade_date = f.trade_date AND d.date_rank <= ?2 \
    WHERE f.stock_code = '' AND f.trade_date IS NOT NULL AND f.trade_date <= ?1 \
    GROUP BY f.sector_id, f.source \
), \
flow_source_ranked AS ( \
    SELECT sector_id, source, \
           ROW_NUMBER() OVER ( \
             PARTITION BY sector_id \
             ORDER BY point_count DESC, \
               CASE source WHEN 'f10' THEN 1 WHEN 'em' THEN 2 WHEN 'kph' THEN 3 \
                 WHEN 'money_flow.daily' THEN 4 ELSE 9 END ASC, \
               max_fetched_at DESC, source ASC \
           ) AS src_rank \
    FROM flow_scores \
    WHERE (?3 IS NULL OR source = ?3) \
), \
chosen_flow AS ( \
    SELECT sector_id, source AS flow_source \
    FROM flow_source_ranked WHERE src_rank = 1 \
), \
latest_flow AS ( \
    SELECT sector_id, trade_date, source, stock_code, main_net, main_net_ratio, \
           amount_unit, ratio_unit, extra_json \
    FROM ( \
        SELECT f.sector_id, f.trade_date, f.source, f.stock_code, f.main_net, \
               f.main_net_ratio, f.amount_unit, f.ratio_unit, f.extra_json, \
               ROW_NUMBER() OVER (PARTITION BY f.sector_id \
                 ORDER BY f.trade_date DESC, f.fetched_at DESC, f.rowid DESC) AS rn \
        FROM sector_flows f \
        JOIN chosen_flow cf ON cf.sector_id = f.sector_id AND cf.flow_source = f.source \
        WHERE f.stock_code = '' AND f.trade_date IS NOT NULL AND f.trade_date <= ?1 \
    ) WHERE rn = 1 \
), \
base AS ( \
    SELECT c.sector_id, c.source AS namespace, c.sector_code, c.sector_name, \
           c.category, c.level, c.member_count, \
           CASE WHEN w.sector_id IS NOT NULL THEN 1 ELSE 0 END AS watched, \
           cs.series_source AS series_source, \
           ls.trade_date AS latest_trade_date, \
           ls.change_pct AS latest_change_pct, \
           cf.flow_source AS flow_source, \
           lf.main_net AS latest_main_net \
    FROM sector_catalog c \
    LEFT JOIN sector_watchlist w ON w.sector_id = c.sector_id \
    LEFT JOIN chosen_snap cs ON cs.sector_id = c.sector_id \
    LEFT JOIN latest_snap ls ON ls.sector_id = c.sector_id \
    LEFT JOIN chosen_flow cf ON cf.sector_id = c.sector_id \
    LEFT JOIN latest_flow lf ON lf.sector_id = c.sector_id \
    WHERE (?4 IS NULL OR c.category = ?4) \
      AND (?5 IS NULL OR c.source = ?5) \
      AND (?6 IS NULL OR (CASE WHEN w.sector_id IS NOT NULL THEN 1 ELSE 0 END) = ?6) \
      AND (?7 IS NULL \
        OR instr(lower(c.sector_code), lower(?7)) > 0 \
        OR instr(lower(c.sector_name), lower(?7)) > 0 \
        OR instr(lower(c.sector_id), lower(?7)) > 0 \
        OR EXISTS (SELECT 1 FROM sector_aliases al \
                   WHERE al.sector_id = c.sector_id \
                   AND instr(lower(al.alias_key), lower(?7)) > 0)) \
) \
";

pub(crate) fn list_sector_overview(
    conn: &Connection,
    query: &SectorOverviewQuery,
) -> Result<(Vec<SectorOverviewRow>, i64)> {
    let days = query.days.clamp(1, 60);
    let as_of = query.as_of.trim();
    let source = trimmed(query.source.as_deref()).map(str::to_owned);
    let category = trimmed(query.category.as_deref()).map(str::to_owned);
    let namespace = trimmed(query.namespace.as_deref()).map(str::to_owned);
    let q = trimmed(query.q.as_deref()).map(str::to_owned);
    let watched = query.watched.map(i64::from);
    let mut values: Vec<SqlValue> = vec![
        SqlValue::Text(as_of.to_owned()),
        SqlValue::Integer(days),
        source.clone().map(SqlValue::Text).unwrap_or(SqlValue::Null),
        category.map(SqlValue::Text).unwrap_or(SqlValue::Null),
        namespace.map(SqlValue::Text).unwrap_or(SqlValue::Null),
        watched.map(SqlValue::Integer).unwrap_or(SqlValue::Null),
        q.map(SqlValue::Text).unwrap_or(SqlValue::Null),
    ];
    let total: i64 = conn.query_row(
        &format!("{OVERVIEW_CTE} SELECT COUNT(*) FROM base"),
        params_from_iter(values.iter()),
        |row| row.get(0),
    )?;
    let order = match query.sort.trim() {
        "name" => "sector_name ASC, sector_id ASC",
        "date" => "(latest_trade_date IS NULL) ASC, latest_trade_date DESC, sector_id ASC",
        "change_pct" => "(latest_change_pct IS NULL) ASC, latest_change_pct DESC, sector_id ASC",
        "main_net" => "(latest_main_net IS NULL) ASC, latest_main_net DESC, sector_id ASC",
        _ => "watched DESC, sector_id ASC",
    };
    values.push(SqlValue::Integer(query.limit.clamp(1, 200)));
    values.push(SqlValue::Integer(query.offset.max(0)));
    let mut statement = conn.prepare(&format!(
        "{OVERVIEW_CTE} SELECT sector_id, namespace, sector_code, sector_name, category, \
         level, member_count, watched FROM base ORDER BY {order} LIMIT ?8 OFFSET ?9"
    ))?;
    let mut rows = statement.query(params_from_iter(values.iter()))?;
    let mut page: Vec<(SectorCatalogRow, bool)> = Vec::new();
    while let Some(row) = rows.next()? {
        let watched_int: i64 = row.get(7)?;
        page.push((
            SectorCatalogRow {
                sector_id: row.get(0)?,
                source: row.get(1)?,
                sector_code: row.get(2)?,
                sector_name: row.get(3)?,
                category: row.get(4)?,
                level: row.get(5)?,
                parent_id: None,
                member_count: row.get(6)?,
                raw_json: None,
                fetched_at: String::new(),
                run_id: None,
            },
            watched_int != 0,
        ));
    }

    let mut out = Vec::new();
    for (catalog, watched) in page {
        let alias_rows = list_sector_aliases(conn, &catalog.sector_id)?;
        let mut aliases: Vec<String> = Vec::new();
        for alias in alias_rows {
            if !aliases.contains(&alias.alias) {
                aliases.push(alias.alias);
            }
        }
        let series = list_sector_series(conn, &catalog.sector_id, as_of, days, source.as_deref())?;
        let flow = list_sector_flow_series(
            conn,
            &catalog.sector_id,
            SectorFlowScope::Sector,
            as_of,
            days,
            source.as_deref(),
        )?;
        let SectorSeries {
            series_source,
            available_sources,
            chart_metric,
            series: points,
        } = series;
        let SectorFlowSeries {
            flow_source,
            available_sources: flow_sources,
            series: flow_points,
        } = flow;
        let latest = points.first().cloned();
        let flow_latest = flow_points.first().cloned();
        let mut sources: BTreeSet<String> = available_sources.into_iter().collect();
        sources.extend(flow_sources);
        let mut warnings = Vec::new();
        let nonempty_points = points
            .iter()
            .filter(|point| point.index_value.is_some() || point.change_pct.is_some())
            .count();
        if nonempty_points > 0 && (nonempty_points as i64) < days {
            warnings.push("partial_series".to_owned());
        }
        out.push(SectorOverviewRow {
            sector_id: catalog.sector_id,
            namespace: catalog.source,
            sector_code: catalog.sector_code,
            sector_name: catalog.sector_name,
            category: catalog.category,
            level: catalog.level,
            member_count: catalog.member_count,
            watched,
            aliases,
            series_source,
            chart_metric,
            latest,
            seven_day: points,
            flow_source,
            flow_latest,
            sources: sources.into_iter().collect(),
            warnings,
        });
    }
    Ok((out, total))
}

// ---------------------------------------------------------------------------
// Watchlist / aliases / counts / recent ids / retention
// ---------------------------------------------------------------------------

pub(crate) fn get_sector_watch(
    conn: &Connection,
    sector_id: &str,
) -> Result<Option<SectorWatchRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {WATCH_COLUMNS} FROM sector_watchlist WHERE sector_id = ?1"
    ))?;
    let mut rows = statement.query(params![sector_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(watch_from_row(row)?)),
        None => Ok(None),
    }
}

pub(crate) fn list_sector_watch(conn: &Connection) -> Result<Vec<SectorWatchRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {WATCH_COLUMNS} FROM sector_watchlist ORDER BY updated_at DESC, sector_id ASC"
    ))?;
    let mut rows = statement.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(watch_from_row(row)?);
    }
    Ok(out)
}

pub(crate) fn get_sector_alias(
    conn: &Connection,
    sector_id: &str,
    alias_key: &str,
) -> Result<Option<SectorAliasRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {ALIAS_COLUMNS} FROM sector_aliases WHERE sector_id = ?1 AND alias_key = ?2"
    ))?;
    let mut rows = statement.query(params![sector_id, alias_key])?;
    match rows.next()? {
        Some(row) => Ok(Some(alias_from_row(row)?)),
        None => Ok(None),
    }
}

pub(crate) fn list_sector_aliases(
    conn: &Connection,
    sector_id: &str,
) -> Result<Vec<SectorAliasRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {ALIAS_COLUMNS} FROM sector_aliases WHERE sector_id = ?1 \
         ORDER BY alias_key ASC, sector_id ASC"
    ))?;
    let mut rows = statement.query(params![sector_id])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(alias_from_row(row)?);
    }
    Ok(out)
}

pub(crate) fn list_all_sector_aliases(conn: &Connection) -> Result<Vec<SectorAliasRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {ALIAS_COLUMNS} FROM sector_aliases ORDER BY sector_id ASC, alias_key ASC"
    ))?;
    let mut rows = statement.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(alias_from_row(row)?);
    }
    Ok(out)
}

pub(crate) fn find_sectors_by_alias_key(
    conn: &Connection,
    alias_key: &str,
) -> Result<Vec<SectorAliasRow>> {
    let key = sector_alias_key(alias_key);
    let mut statement = conn.prepare(&format!(
        "SELECT {ALIAS_COLUMNS} FROM sector_aliases WHERE alias_key = ?1 ORDER BY sector_id ASC"
    ))?;
    let mut rows = statement.query(params![key])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(alias_from_row(row)?);
    }
    Ok(out)
}

pub(crate) fn get_sector_detail(
    conn: &Connection,
    sector_id: &str,
) -> Result<Option<SectorDetailRow>> {
    let Some(catalog) = get_sector_catalog(conn, sector_id)? else {
        return Ok(None);
    };
    let watch = get_sector_watch(conn, sector_id)?;
    let aliases = list_sector_aliases(conn, sector_id)?;
    Ok(Some(SectorDetailRow {
        catalog,
        watch,
        aliases,
    }))
}

pub(crate) fn sector_counts(conn: &Connection) -> Result<SectorCounts> {
    conn.query_row(
        "SELECT \
           (SELECT COUNT(*) FROM sector_catalog), \
           (SELECT COUNT(*) FROM sector_members), \
           (SELECT COUNT(*) FROM sector_snapshots), \
           (SELECT COUNT(*) FROM sector_flows), \
           (SELECT COUNT(*) FROM sector_watchlist), \
           (SELECT COUNT(*) FROM sector_aliases), \
           (SELECT MAX(fetched_at) FROM sector_snapshots), \
           (SELECT MAX(fetched_at) FROM sector_flows)",
        [],
        |row| {
            Ok(SectorCounts {
                catalog: row.get(0)?,
                members: row.get(1)?,
                snapshots: row.get(2)?,
                flows: row.get(3)?,
                watchlist: row.get(4)?,
                aliases: row.get(5)?,
                last_snapshot_at: row.get(6)?,
                last_flow_at: row.get(7)?,
            })
        },
    )
    .map_err(Into::into)
}

pub(crate) fn list_recent_sector_ids(
    conn: &Connection,
    limit: usize,
    exclude_watched: bool,
) -> Result<Vec<String>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let exclude_clause = if exclude_watched {
        "AND NOT EXISTS (SELECT 1 FROM sector_watchlist w WHERE w.sector_id = s.sector_id)"
    } else {
        ""
    };
    let sql = format!(
        "SELECT s.sector_id FROM sector_snapshots s \
         JOIN sector_catalog c ON c.sector_id = s.sector_id \
         WHERE s.trade_date IS NOT NULL {exclude_clause} \
         GROUP BY s.sector_id \
         ORDER BY MAX(s.trade_date) DESC, MAX(s.fetched_at) DESC, s.sector_id ASC \
         LIMIT ?1"
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params![limit.min(1000) as i64])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(row.get(0)?);
    }
    Ok(out)
}

pub(crate) fn prune_sector_snapshots_before(conn: &Connection, date: &str) -> Result<usize> {
    let removed = conn.execute(
        "DELETE FROM sector_snapshots WHERE trade_date < ?1",
        params![date],
    )?;
    Ok(removed)
}

pub(crate) fn prune_sector_flows_before(conn: &Connection, date: &str) -> Result<usize> {
    let removed = conn.execute(
        "DELETE FROM sector_flows WHERE trade_date < ?1",
        params![date],
    )?;
    Ok(removed)
}
