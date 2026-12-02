//! Whitelisted read access to the collected data.
//!
//! The REST and MCP surfaces both need "give me rows from dataset X". They must
//! not grow a SQL pass-through: the table names, filter keys and column lists
//! are fixed here, and every value is bound through rusqlite.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::{Store, StoreError};

const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 1000;

#[derive(Debug, Clone, Serialize)]
pub struct DataPage {
    pub dataset: String,
    pub columns: Vec<&'static str>,
    pub rows: Vec<Value>,
    pub next_cursor: Option<String>,
}

fn text<'a>(filters: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, StoreError> {
    match filters.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.trim())),
        Some(_) => Err(StoreError::Invalid(format!(
            "filter {key} must be a non-empty string"
        ))),
    }
}

fn offset(cursor: Option<&str>) -> Result<i64, StoreError> {
    match cursor {
        None => Ok(0),
        Some(value) => value
            .trim()
            .parse::<i64>()
            .map(|value| value.max(0))
            .map_err(|_| StoreError::Invalid("cursor must be a non-negative integer".to_owned())),
    }
}

fn rows<T: Serialize>(rows: Vec<T>) -> Result<Vec<Value>, StoreError> {
    rows.into_iter()
        .map(|row| serde_json::to_value(row).map_err(StoreError::from))
        .collect()
}

/// Reads one page from a whitelisted dataset.
pub fn query(
    store: &Store,
    dataset: &str,
    filters: &Map<String, Value>,
    limit: Option<i64>,
    cursor: Option<&str>,
) -> Result<DataPage, StoreError> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let offset = offset(cursor)?;
    let next = |rows: &[Value]| (rows.len() as i64 == limit).then(|| (offset + limit).to_string());

    let (name, columns, rows) = match dataset {
        "klines" | "kline_bars" => {
            let rows = rows(store.list_klines(
                text(filters, "code")?,
                text(filters, "period")?,
                limit,
                offset,
            )?)?;
            (
                "klines",
                vec![
                    "code",
                    "source",
                    "period",
                    "adjust",
                    "trade_date",
                    "open",
                    "high",
                    "low",
                    "close",
                    "volume",
                    "amount",
                ],
                rows,
            )
        }
        "quotes" | "quote_snapshots" => {
            let rows = rows(store.list_quote_snapshots(text(filters, "code")?, limit, offset)?)?;
            (
                "quotes",
                vec![
                    "code",
                    "ts",
                    "price",
                    "pre_close",
                    "open",
                    "high",
                    "low",
                    "volume",
                    "amount",
                ],
                rows,
            )
        }
        "minutes" | "minute_bars" => {
            let rows = rows(store.list_minutes(
                text(filters, "code")?,
                text(filters, "trade_date")?,
                limit,
                offset,
            )?)?;
            (
                "minutes",
                vec![
                    "code",
                    "trade_date",
                    "minute",
                    "price",
                    "volume",
                    "amount",
                    "avg_price",
                ],
                rows,
            )
        }
        "ticks" | "trade_ticks" => {
            let rows = rows(store.list_ticks(
                text(filters, "code")?,
                text(filters, "trade_date")?,
                limit,
                offset,
            )?)?;
            (
                "ticks",
                vec![
                    "code",
                    "trade_date",
                    "seq",
                    "time",
                    "price",
                    "volume",
                    "side",
                ],
                rows,
            )
        }
        "f10" | "f10_documents" => {
            let rows = rows(store.list_f10(
                text(filters, "code")?,
                text(filters, "entry")?,
                limit,
                offset,
            )?)?;
            ("f10", vec!["code", "entry", "section", "fetched_at"], rows)
        }
        "financials" | "financial_snapshots" => {
            let rows =
                rows(store.list_financial_snapshots(text(filters, "code")?, limit, offset)?)?;
            (
                "financials",
                vec![
                    "code",
                    "updated_date",
                    "ipo_date",
                    "eps",
                    "bvps",
                    "total_assets",
                    "net_assets",
                    "revenue",
                    "net_profit",
                    "operating_profit",
                    "total_shares",
                    "float_shares",
                    "shareholders",
                ],
                rows,
            )
        }
        "capital_changes" | "capital-changes" => {
            let rows = rows(store.list_capital_changes(text(filters, "code")?, limit, offset)?)?;
            (
                "capital_changes",
                vec![
                    "code",
                    "change_date",
                    "category",
                    "category_name",
                    "c1",
                    "c2",
                    "c3",
                    "c4",
                ],
                rows,
            )
        }
        "news" | "news_articles" => {
            let rows = rows(store.list_news_page(
                text(filters, "dataset")?,
                text(filters, "scope_key")?,
                limit,
                offset,
            )?)?;
            (
                "news",
                vec![
                    "id",
                    "dataset",
                    "source",
                    "scope_type",
                    "scope_key",
                    "kind",
                    "published_at",
                    "title",
                    "summary",
                    "url",
                    "category",
                ],
                rows,
            )
        }
        "payloads" | "collected_payloads" => {
            let rows = rows(store.list_payloads(
                text(filters, "dataset")?,
                text(filters, "code")?,
                limit,
                offset,
            )?)?;
            (
                "payloads",
                vec![
                    "id",
                    "dataset",
                    "code",
                    "trade_date",
                    "fetched_at",
                    "bytes",
                    "run_id",
                ],
                rows,
            )
        }
        other => {
            return Err(StoreError::Invalid(format!(
                "unknown dataset {other:?}; use klines, quotes, minutes, ticks, f10, financials, \
                 capital_changes, news or payloads"
            )))
        }
    };
    let next_cursor = next(&rows);
    Ok(DataPage {
        dataset: name.to_owned(),
        columns,
        rows,
        next_cursor,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use serde_json::json;

    use super::*;

    fn store() -> Store {
        match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("open store: {error}"),
        }
    }

    #[test]
    fn unknown_datasets_are_rejected() {
        let store = store();
        let error = query(&store, "drop_table", &Map::new(), None, None).unwrap_err();
        assert!(error.to_string().contains("unknown dataset"));
    }

    #[test]
    fn cursor_is_an_offset_and_short_pages_have_no_next() {
        let store = store();
        let page = query(&store, "klines", &Map::new(), Some(10), Some("20")).unwrap();
        assert_eq!(page.dataset, "klines");
        assert!(page.rows.is_empty());
        assert!(page.next_cursor.is_none());
    }

    #[test]
    fn filters_must_be_strings() {
        let store = store();
        let mut filters = Map::new();
        filters.insert("code".to_owned(), json!(1));
        let error = query(&store, "klines", &filters, None, None).unwrap_err();
        assert!(error.to_string().contains("must be a non-empty string"));
    }
}
