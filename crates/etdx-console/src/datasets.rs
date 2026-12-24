//! Dataset adapters that project gateway payloads into typed tables.
//!
//! Raw payloads are always kept; these projections make the typed tables
//! (`kline_bars`, `quote_snapshots`, `minute_bars`, `trade_ticks`,
//! `f10_documents`) queryable without re-parsing JSON.
//!
//! Field shapes are taken from real gateway responses:
//! - `bars.get` → `{ code, period_name, adjust_mode, bars: [{ time, open, high,
//!   low, close, volume_lots, amount }] }`
//! - `quotes.get_snapshots` → `[{ exchange, code, last_price, pre_close_price,
//!   open_price, high_price, low_price, total_hand, amount, time_raw,
//!   buy_levels, sell_levels }]`
//! - `minutes.*` → `{ exchange, code, points: [{ index, price, avg_price,
//!   volume, time_label }] }`
//! - `trades.*` → `{ exchange, code, ticks: [{ index, absolute_index,
//!   time_label, time_minutes, price, volume, side }] }`
//! - `f10.*` → `{ entry, error_code, raw: { ResultSets: [...] } }`
//!
//! Missing numeric fields are stored as `None`; the untouched value stays in
//! `collected_payloads` so nothing is lost.

use etdx_store::{
    Batch, CapitalChangeRow, FinancialSnapshotRow, KlineRow, MinuteRow, QuoteSnapshotRow, Store,
    StoreError, TickRow,
};
use serde_json::{json, Value};

use crate::clock::{format_iso_utc, now_epoch, shanghai_date};

#[derive(Debug, Clone, PartialEq)]
pub struct TypedOutcome {
    pub kind: &'static str,
    pub rows: i64,
    /// Highest date/timestamp written, used to advance the dataset watermark.
    pub watermark: Option<String>,
    /// Why a dataset that *does* own a typed table produced no rows.
    ///
    /// `None` means "this dataset has no typed projection at all" — news, for
    /// example, and the correct answer there is silence. `Some(reason)` means
    /// the dataset family matched but the payload shape did not, which is a
    /// contract drift. The two used to be the same value, so a renamed gateway
    /// field produced a shard that reported success with a plausible row count
    /// while its typed table stayed empty — invisible to every monitor.
    pub skipped: Option<&'static str>,
}

impl TypedOutcome {
    /// No typed projection by design.
    fn none() -> Self {
        Self {
            kind: "raw",
            rows: 0,
            watermark: None,
            skipped: None,
        }
    }

    /// A typed projection exists for this family, but this payload did not
    /// match it. Callers surface `reason` instead of ignoring it.
    fn skipped(reason: &'static str) -> Self {
        Self {
            kind: "raw",
            rows: 0,
            watermark: None,
            skipped: Some(reason),
        }
    }
}

/// Projects one payload into its typed table when the dataset is known.
///
/// `params` and `trade_date` come from the collection task: F10 responses carry
/// no code of their own, and minute/tick payloads only carry a time label, so
/// both need the request context to key their rows correctly.
///
/// Runs as its own transaction. Callers that must commit the projection
/// together with the raw payload and the checkpoint use [`persist_typed_in`]
/// instead.
pub fn persist_typed(
    store: &Store,
    dataset: &str,
    payload: &Value,
    params: &Value,
    trade_date: &str,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    store.write_batch(|batch| persist_typed_in(batch, dataset, payload, params, trade_date, run_id))
}

/// Splits a per-security response map into one payload per security.
///
/// A request carrying a single string `code` answers with a bare object
/// (`{ code, exchange, bars: [...] }`), but an array `code` answers with a map
/// keyed by code (`{ "sz000001": {...}, "sh600000": {...} }`). Every projection
/// below looks for `bars`/`points`/`ticks` at the top level, which a map does not
/// have — so without this split a multi-code shard stores its raw payload, counts
/// the map as one row and writes **zero** typed rows. That is exactly the shape
/// full-market collection produces, so it has to be handled here rather than
/// downstream.
///
/// The detection is deliberately narrow: the payload must be a non-empty object
/// whose keys all look like security codes and whose values are all objects.
/// Envelopes such as `{"records": [...]}`, `{"entry": ...}` or `{"result": ...}`
/// fail the key test and are left to the dataset adapters.
pub fn expand_code_map(payload: &Value) -> Option<Vec<Value>> {
    let map = payload.as_object()?;
    if map.is_empty() {
        return None;
    }
    let mut items = Vec::with_capacity(map.len());
    for (key, value) in map {
        if !is_security_key(key) || !value.is_object() {
            return None;
        }
        let mut item = value.clone();
        // The inner object normally repeats its own `code`/`exchange`; when it
        // does not, the grouping key is the only identity left, so keep it
        // verbatim (it is already in the prefixed form the typed tables use).
        if item.get("code").and_then(Value::as_str).is_none() {
            if let Some(inner) = item.as_object_mut() {
                inner.insert("code".to_owned(), Value::String(key.clone()));
            }
        }
        items.push(item);
    }
    Some(items)
}

/// `sz000001` / `sh600000` / `bj430047` / bare `000001`.
fn is_security_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.len() < 6 || !bytes.is_ascii() {
        return false;
    }
    let (prefix, digits) = bytes.split_at(bytes.len() - 6);
    prefix.len() <= 2
        && prefix.iter().all(|byte| byte.is_ascii_lowercase())
        && digits.iter().all(u8::is_ascii_digit)
}

/// Projects one payload inside an existing transaction.
pub fn persist_typed_in(
    batch: &Batch<'_>,
    dataset: &str,
    payload: &Value,
    params: &Value,
    trade_date: &str,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    if let Some(items) = expand_code_map(payload) {
        return persist_grouped(batch, dataset, &items, params, trade_date, run_id);
    }
    if dataset.starts_with("quote.snapshot") {
        persist_quotes(batch, payload, run_id)
    } else if dataset.starts_with("kline") {
        persist_klines(batch, payload, run_id)
    } else if dataset.starts_with("minute") {
        persist_minutes(batch, payload, trade_date, run_id)
    } else if dataset.starts_with("tick") || dataset.starts_with("trade") {
        // Bare `trade` rather than `trade.tick.`: the method is `trades.today`,
        // so `trade.today` and `trades.today` are the spellings an operator
        // reaches for, and the retention expectations already treat the whole
        // `trade.` family as ticks. Matching only `trade.tick.` sent those to
        // the fallback below, which returns `none()` — the shard still reported
        // success with the right row count, because `count_rows` counts ticks
        // inside the payload, while `trade_ticks` stayed empty. Silent, and
        // invisible to monitoring.
        persist_ticks(batch, payload, trade_date, run_id)
    } else if dataset.starts_with("f10") || dataset.starts_with("hy") || dataset.contains("board") {
        persist_f10(batch, payload, params, run_id)
    } else if dataset.contains("finance") {
        persist_financials(batch, payload, run_id)
    } else if dataset.contains("capital") {
        persist_capital_changes(batch, payload, run_id)
    } else {
        Ok(TypedOutcome::none())
    }
}

/// Folds one projection per security back into a single shard outcome.
///
/// The recursion is one level deep: each element has already been unwrapped, so
/// [`expand_code_map`] returns `None` for it and the dataset adapters run.
fn persist_grouped(
    batch: &Batch<'_>,
    dataset: &str,
    items: &[Value],
    params: &Value,
    trade_date: &str,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let mut kind = "raw";
    let mut rows = 0_i64;
    let mut watermark: Option<String> = None;
    // Kept only when nothing at all was projected: one security with a shape
    // the adapter understood is enough to prove the contract still holds, so
    // reporting a skip then would be noise.
    let mut skipped: Option<&'static str> = None;
    for item in items {
        let outcome = persist_typed_in(batch, dataset, item, params, trade_date, run_id)?;
        rows += outcome.rows;
        if outcome.kind != "raw" {
            kind = outcome.kind;
        }
        if skipped.is_none() {
            skipped = outcome.skipped;
        }
        if let Some(next) = outcome.watermark {
            if watermark
                .as_deref()
                .is_none_or(|current| next.as_str() > current)
            {
                watermark = Some(next);
            }
        }
    }
    Ok(TypedOutcome {
        kind,
        rows,
        watermark,
        skipped: if rows == 0 { skipped } else { None },
    })
}

fn persist_minutes(
    batch: &Batch<'_>,
    payload: &Value,
    trade_date: &str,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let Some(points) = payload.get("points").and_then(Value::as_array) else {
        return Ok(TypedOutcome::skipped(
            "minute payload has no `points` array — gateway contract drifted",
        ));
    };
    let exchange = payload
        .get("exchange")
        .and_then(Value::as_str)
        .unwrap_or("");
    let raw_code = payload.get("code").and_then(Value::as_str).unwrap_or("");
    if raw_code.is_empty() {
        return Ok(TypedOutcome::skipped(
            "minute payload has no `code` — gateway contract drifted",
        ));
    }
    let code = prefixed_code(exchange, raw_code);
    let mut rows: Vec<MinuteRow> = Vec::with_capacity(points.len());
    for point in points {
        let Some(minute) = point
            .get("time_label")
            .and_then(Value::as_str)
            .filter(|label| is_clock_label(label))
        else {
            continue;
        };
        rows.push(MinuteRow {
            code: code.clone(),
            trade_date: trade_date.to_owned(),
            minute: minute.to_owned(),
            price: number_opt(point, "price"),
            volume: number_opt(point, "volume"),
            amount: number_opt(point, "amount"),
            avg_price: number_opt(point, "avg_price"),
        });
    }
    let written = batch.upsert_minutes(&rows, Some(run_id))? as i64;
    Ok(TypedOutcome {
        kind: "minute",
        rows: written,
        watermark: Some(trade_date.to_owned()),
        skipped: None,
    })
}

fn persist_ticks(
    batch: &Batch<'_>,
    payload: &Value,
    trade_date: &str,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let Some(ticks) = payload.get("ticks").and_then(Value::as_array) else {
        return Ok(TypedOutcome::skipped(
            "tick payload has no `ticks` array — gateway contract drifted",
        ));
    };
    let exchange = payload
        .get("exchange")
        .and_then(Value::as_str)
        .unwrap_or("");
    let raw_code = payload.get("code").and_then(Value::as_str).unwrap_or("");
    if raw_code.is_empty() {
        return Ok(TypedOutcome::skipped(
            "tick payload has no `code` — gateway contract drifted",
        ));
    }
    let code = prefixed_code(exchange, raw_code);
    let mut rows: Vec<TickRow> = Vec::with_capacity(ticks.len());
    for tick in ticks {
        // `absolute_index` is stable across paged requests; `index` restarts at
        // zero per page, so it would collide when several pages are stored.
        let Some(seq) = tick
            .get("absolute_index")
            .and_then(Value::as_i64)
            .or_else(|| tick.get("index").and_then(Value::as_i64))
        else {
            continue;
        };
        let time = tick
            .get("time_label")
            .and_then(Value::as_str)
            .filter(|label| is_clock_label(label))
            .map(str::to_owned)
            .or_else(|| {
                tick.get("time_minutes")
                    .and_then(Value::as_i64)
                    .and_then(minutes_to_clock)
            });
        rows.push(TickRow {
            code: code.clone(),
            trade_date: trade_date.to_owned(),
            seq,
            time,
            price: number_opt(tick, "price"),
            volume: number_opt(tick, "volume"),
            side: tick.get("side").and_then(Value::as_str).map(str::to_owned),
        });
    }
    let written = batch.upsert_ticks(&rows, Some(run_id))? as i64;
    Ok(TypedOutcome {
        kind: "tick",
        rows: written,
        watermark: Some(trade_date.to_owned()),
        skipped: None,
    })
}

/// F10 answers arrive as an opaque `ResultSets` envelope, so the whole payload
/// is stored as one document keyed by entry + section instead of being forced
/// into invented columns.
fn persist_f10(
    batch: &Batch<'_>,
    payload: &Value,
    params: &Value,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let entry = payload
        .get("entry")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            params
                .get("entry")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let is_detail = entry == "CWServ.tdxf10_gg_idreq";
    let code = params
        .get("code")
        .and_then(Value::as_str)
        // 板块类 F10 方法（hy_*）用 `hy` 承载板块代码，没有 `code`
        .or_else(|| params.get("hy").and_then(Value::as_str))
        .map(str::to_owned)
        .or_else(|| {
            payload
                .get("code")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| payload_code(&entry, payload));
    let code = match code {
        Some(code) => code,
        // `f10.detail` only carries detail_type + record_id, so its body is
        // keyed by those in `stock_detail_bodies`; the raw row still needs a
        // document key, and an empty code keeps it out of per-stock rollups.
        None if is_detail => String::new(),
        None => {
            return Ok(TypedOutcome::skipped(
                "f10 payload carries no `code` or `hy` — cannot key the document",
            ));
        }
    };
    let section = params
        .get("section")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();
    let fetched_at = format_iso_utc(now_epoch());
    batch.upsert_f10_document(&code, &entry, &section, payload, &fetched_at, Some(run_id))?;
    crate::stock_data::project_f10_payload_in_batch(
        batch,
        &code,
        &entry,
        &section,
        payload,
        &fetched_at,
        Some(run_id),
    )?;
    Ok(TypedOutcome {
        kind: "f10",
        rows: 1,
        watermark: None,
        skipped: None,
    })
}

/// Recovers the security code from the gateway request body for F10 report
/// methods whose task parameters may omit `code` (for example `f10.call` or
/// direct entry tasks). `f10.detail` carries no code and is handled separately.
fn payload_code(entry: &str, payload: &Value) -> Option<String> {
    let body = payload.get("request_body")?;
    match entry {
        "CWServ.tdxf10_gg_gszx"
        | "CWServ.tdxf10_gg_cwfx_cbdp"
        | "CWServ.tdxf10_gg_zxts"
        | "CWServ.tdxf10_gg_zxtstzzhd" => body
            .get("Params")
            .and_then(Value::as_array)
            .and_then(|params| params.first())
            .and_then(Value::as_str)
            .map(str::to_owned),
        "CWSearch.tzx_rcache" => body
            .get("key")
            .and_then(Value::as_str)
            .and_then(|key| key.split_once('_'))
            .map(|(_, code)| code.to_owned()),
        _ => None,
    }
}

fn persist_quotes(
    batch: &Batch<'_>,
    payload: &Value,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let Some(items) = payload.as_array() else {
        return Ok(TypedOutcome::skipped(
            "quote snapshot payload is not an array — gateway contract drifted",
        ));
    };
    let collected_on = shanghai_date(now_epoch());
    let fallback_ts = format_iso_utc(now_epoch());
    let mut rows = 0_i64;
    let mut watermark: Option<String> = None;
    for item in items {
        let exchange = item.get("exchange").and_then(Value::as_str).unwrap_or("");
        let raw_code = item.get("code").and_then(Value::as_str).unwrap_or("");
        if raw_code.is_empty() {
            continue;
        }
        let code = prefixed_code(exchange, raw_code);
        let ts = item
            .get("time_raw")
            .and_then(Value::as_i64)
            .and_then(|raw| market_timestamp(&collected_on, raw))
            .unwrap_or_else(|| fallback_ts.clone());
        let depth = json!({
            "buy": item.get("buy_levels").cloned().unwrap_or(Value::Null),
            "sell": item.get("sell_levels").cloned().unwrap_or(Value::Null),
        });
        batch.upsert_quote_snapshot(
            &QuoteSnapshotRow {
                code: code.clone(),
                ts: ts.clone(),
                price: number_opt(item, "last_price"),
                pre_close: number_opt(item, "pre_close_price"),
                open: number_opt(item, "open_price"),
                high: number_opt(item, "high_price"),
                low: number_opt(item, "low_price"),
                volume: number_opt(item, "total_hand"),
                amount: number_opt(item, "amount"),
            },
            Some(&depth),
            Some(run_id),
        )?;
        rows += 1;
        if watermark
            .as_deref()
            .is_none_or(|current| ts.as_str() > current)
        {
            watermark = Some(ts);
        }
    }
    Ok(TypedOutcome {
        kind: "quote_snapshot",
        rows,
        watermark,
        skipped: None,
    })
}

fn persist_klines(
    batch: &Batch<'_>,
    payload: &Value,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let Some(bars) = payload.get("bars").and_then(Value::as_array) else {
        return Ok(TypedOutcome::skipped(
            "kline payload has no `bars` array — gateway contract drifted",
        ));
    };
    let raw_code = payload.get("code").and_then(Value::as_str).unwrap_or("");
    if raw_code.is_empty() {
        return Ok(TypedOutcome::skipped(
            "kline payload has no `code` — gateway contract drifted",
        ));
    }
    let exchange = payload
        .get("exchange")
        .and_then(Value::as_str)
        .unwrap_or("");
    let code = prefixed_code(exchange, raw_code);
    let period = payload
        .get("period_name")
        .and_then(Value::as_str)
        .unwrap_or("day");
    let adjust = payload
        .get("adjust_mode")
        .and_then(Value::as_str)
        .unwrap_or("none");
    // `delisted_bars.get` marks its payloads; ordinary K-line payloads omit the
    // field and keep the historical `tdx` label.
    let source = payload
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("tdx")
        .to_owned();
    let mut rows: Vec<KlineRow> = Vec::with_capacity(bars.len());
    let mut watermark: Option<String> = None;
    for bar in bars {
        let Some(stamp) = bar.get("time").and_then(Value::as_str) else {
            continue;
        };
        let Some(trade_date) = stamp.get(..10) else {
            continue;
        };
        rows.push(KlineRow {
            code: code.clone(),
            source: source.clone(),
            period: period.to_owned(),
            adjust: adjust.to_owned(),
            trade_date: trade_date.to_owned(),
            open: number_opt(bar, "open"),
            high: number_opt(bar, "high"),
            low: number_opt(bar, "low"),
            close: number_opt(bar, "close"),
            volume: number_opt(bar, "volume_lots"),
            amount: number_opt(bar, "amount"),
        });
        if watermark
            .as_deref()
            .is_none_or(|current| trade_date > current)
        {
            watermark = Some(trade_date.to_owned());
        }
    }
    let written = batch.upsert_klines(&rows, Some(run_id))? as i64;
    Ok(TypedOutcome {
        kind: "kline",
        rows: written,
        watermark,
        skipped: None,
    })
}

/// 财务快照：一次 `corporate.finance_batch` 的每条记录是一份"数据更新日"截面，
/// 不是某一报告期的报表，因此主键是 `(code, updated_date)`。
///
/// 单位按 `docs/methods/7709-财务基础信息.md` 的口径统一换算成元与股：
/// 股本类原始单位为万股，资产/收入/利润类原始单位为千元，EPS/BVPS 已是元。
fn persist_financials(
    batch: &Batch<'_>,
    payload: &Value,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let Some(records) = payload.get("records").and_then(Value::as_array) else {
        return Ok(TypedOutcome::skipped(
            "financial payload has no `records` array — gateway contract drifted",
        ));
    };
    let mut rows = 0_i64;
    let mut watermark: Option<String> = None;
    let fetched_at = format_iso_utc(now_epoch());
    for record in records {
        let exchange = record.get("exchange").and_then(Value::as_str).unwrap_or("");
        let raw_code = record.get("code").and_then(Value::as_str).unwrap_or("");
        let Some(updated) = record
            .get("updated_date")
            .and_then(Value::as_str)
            .filter(|value| value.len() >= 10)
        else {
            continue;
        };
        if raw_code.is_empty() {
            continue;
        }
        let code = prefixed_code(exchange, raw_code);
        let updated = &updated[..10];
        let ipo = record
            .get("ipo_date")
            .and_then(Value::as_str)
            .filter(|value| value.len() >= 10)
            .map(|value| value[..10].to_owned());
        let snapshot = FinancialSnapshotRow {
            code: code.clone(),
            updated_date: updated.to_owned(),
            ipo_date: ipo.clone(),
            eps: number_opt(record, "eps_raw"),
            bvps: number_opt(record, "mei_gu_jing_zi_chan_raw_float"),
            total_assets: scaled(record, "zong_zi_chan_raw_float", 1_000.0),
            net_assets: scaled(record, "jing_zi_chan_raw_float", 1_000.0),
            revenue: scaled(record, "zhu_ying_shou_ru_raw_float", 1_000.0),
            net_profit: scaled(record, "jing_li_run_raw_float", 1_000.0),
            operating_profit: scaled(record, "ying_ye_li_run_raw_float", 1_000.0),
            total_shares: scaled(record, "zong_gu_ben_raw_float", 10_000.0),
            float_shares: scaled(record, "liu_tong_gu_ben_raw_float", 10_000.0),
            shareholders: number_opt(record, "gu_dong_ren_shu_raw_float").map(|value| value as i64),
            province_code: number_opt(record, "province_raw").map(|value| value as i64),
            industry_code: number_opt(record, "industry_raw").map(|value| value as i64),
        };
        batch.upsert_financial_snapshot(&snapshot, Some(run_id))?;
        crate::stock_data::project_financial_snapshot_in_batch(
            batch,
            &snapshot,
            &fetched_at,
            Some(run_id),
        )?;
        rows += 1;
        if watermark.as_deref().is_none_or(|current| updated > current) {
            watermark = Some(updated.to_owned());
        }
    }
    Ok(TypedOutcome {
        kind: "financial_snapshot",
        rows,
        watermark,
        skipped: None,
    })
}

/// 股本变迁：`c1..c4` 的含义随 `category` 变化（除权除息 / 送转 / 增发 …），
/// 因此按类别原样保存业务值，具体口径见 `docs/methods/7709-股本变迁GBBQ.md`。
fn persist_capital_changes(
    batch: &Batch<'_>,
    payload: &Value,
    run_id: i64,
) -> Result<TypedOutcome, StoreError> {
    let Some(records) = payload.get("records").and_then(Value::as_array) else {
        return Ok(TypedOutcome::skipped(
            "capital-change payload has no `records` array — gateway contract drifted",
        ));
    };
    let exchange = payload
        .get("exchange")
        .and_then(Value::as_str)
        .unwrap_or("");
    let raw_code = payload.get("code").and_then(Value::as_str).unwrap_or("");
    if raw_code.is_empty() {
        return Ok(TypedOutcome::skipped(
            "capital-change payload has no `code` — gateway contract drifted",
        ));
    }
    let code = prefixed_code(exchange, raw_code);
    let mut rows = 0_i64;
    let mut watermark: Option<String> = None;
    for record in records {
        let Some(change_date) = record
            .get("date")
            .and_then(Value::as_str)
            .filter(|value| value.len() >= 10)
        else {
            continue;
        };
        let Some(category) = record.get("category_raw").and_then(Value::as_i64) else {
            continue;
        };
        let change_date = &change_date[..10];
        batch.upsert_capital_change(
            &CapitalChangeRow {
                code: code.clone(),
                change_date: change_date.to_owned(),
                category,
                category_name: record
                    .get("category_name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                c1: number_opt(record, "c1_value"),
                c2: number_opt(record, "c2_value"),
                c3: number_opt(record, "c3_value"),
                c4: number_opt(record, "c4_value"),
            },
            Some(run_id),
        )?;
        rows += 1;
        if watermark
            .as_deref()
            .is_none_or(|current| change_date > current)
        {
            watermark = Some(change_date.to_owned());
        }
    }
    Ok(TypedOutcome {
        kind: "capital_change",
        rows,
        watermark,
        skipped: None,
    })
}

fn scaled(value: &Value, key: &str, factor: f64) -> Option<f64> {
    number_opt(value, key).map(|raw| raw * factor)
}

fn number_opt(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

/// Minute/tick rows are keyed by `HH:MM`; anything else would poison the key.
fn is_clock_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    matches!((label.get(..2), label.get(3..)), (Some(h), Some(m))
        if h.parse::<u32>().is_ok_and(|h| h < 24) && m.parse::<u32>().is_ok_and(|m| m < 60))
}

/// `808` → `13:28` (minutes since midnight).
fn minutes_to_clock(total: i64) -> Option<String> {
    if !(0..1440).contains(&total) {
        return None;
    }
    Some(format!("{:02}:{:02}", total / 60, total % 60))
}

/// Gateway payloads carry the bare code plus an exchange (`000001` + `sz`);
/// typed tables key on the prefixed form (`sz000001`).
fn prefixed_code(exchange: &str, code: &str) -> String {
    if exchange.is_empty() || code.starts_with(exchange) {
        code.to_owned()
    } else {
        format!("{exchange}{code}")
    }
}

/// `HHMMSSss` market time (for example `15331478` → 15:33:14) on `date`.
fn market_timestamp(date: &str, raw: i64) -> Option<String> {
    if !(0..100_000_000).contains(&raw) {
        return None;
    }
    let hour = raw / 1_000_000;
    let minute = (raw / 10_000) % 100;
    let second = (raw / 100) % 100;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(format!("{date}T{hour:02}:{minute:02}:{second:02}+08:00"))
}

#[cfg(test)]
mod tests {
    use etdx_store::Store;
    use serde_json::json;

    use super::*;

    fn store() -> Store {
        match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("open store: {error}"),
        }
    }

    #[test]
    fn snapshots_project_exchange_prefixed_codes_and_depth() {
        let store = store();
        let payload = json!([{
            "exchange": "sz",
            "code": "000001",
            "last_price": 12.23,
            "pre_close_price": 12.45,
            "open_price": 12.45,
            "high_price": 12.47,
            "low_price": 12.13,
            "total_hand": 2_122_407,
            "amount": 2_605_535_232.0,
            "time_raw": 15_331_478,
            "buy_levels": [{"price": 12.23, "volume": 1446}],
            "sell_levels": [{"price": 12.24, "volume": 1451}]
        }]);
        let outcome = match persist_typed(
            &store,
            "quote.snapshot",
            &payload,
            &json!({}),
            "2026-11-28",
            7,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "quote_snapshot");
        assert_eq!(outcome.rows, 1);
        let ts = match outcome.watermark {
            Some(ts) => ts,
            None => panic!("watermark must exist"),
        };
        assert!(ts.ends_with("T15:33:14+08:00"));
        let rows = match store.list_quote_snapshots(Some("sz000001"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].price, Some(12.23));
        assert_eq!(rows[0].volume, Some(2_122_407.0));
    }

    #[test]
    fn klines_project_trade_date_and_keep_watermark() {
        let store = store();
        let payload = json!({
            "code": "000001",
            "exchange": "sz",
            "period_name": "day",
            "adjust_mode": "qfq",
            "bars": [
                {"time": "2026-11-25T15:00:00+08:00", "open": 12.29, "high": 12.47, "low": 12.13, "close": 12.4, "volume_lots": 1_667_966.56, "amount": 2_057_867_008.0},
                {"time": "2026-11-27T15:00:00+08:00", "open": 12.45, "high": 12.47, "low": 12.13, "close": 12.23, "volume_lots": 2_122_407.68, "amount": 2_605_535_232.0}
            ]
        });
        let outcome =
            match persist_typed(&store, "kline.daily", &payload, &json!({}), "2026-11-28", 9) {
                Ok(outcome) => outcome,
                Err(error) => panic!("persist: {error}"),
            };
        assert_eq!(outcome.kind, "kline");
        assert_eq!(outcome.rows, 2);
        assert_eq!(outcome.watermark.as_deref(), Some("2026-11-27"));
        let rows = match store.list_klines(Some("sz000001"), Some("day"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].trade_date, "2026-11-27");
        assert_eq!(rows[0].adjust, "qfq");
        assert_eq!(rows[0].close, Some(12.23));
    }

    #[test]
    fn delisted_kline_payload_keeps_its_source_label() {
        let store = store();
        let payload = json!({
            "code": "000001",
            "exchange": "sz",
            "source": "delisted",
            "period_name": "day",
            "adjust_mode": "none",
            "bars": [
                {"time": "2020-12-31T15:00:00+08:00", "open": 3.1, "high": 3.2, "low": 3.0, "close": 3.15, "volume_lots": 100.0, "amount": 315.0}
            ]
        });
        let outcome = match persist_typed(
            &store,
            "kline.delisted",
            &payload,
            &json!({}),
            "2026-12-02",
            21,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.rows, 1);
        let rows = match store.list_klines(Some("sz000001"), Some("day"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, "delisted");
        assert_eq!(rows[0].adjust, "none");
    }

    #[test]
    fn multi_code_kline_map_projects_every_security() {
        // `bars.get` with an array `code` answers with a per-code map. Every
        // projection looks for `bars` at the top level, so an unfolded map used
        // to store the raw payload and write zero typed rows — which is exactly
        // what a full-market run does.
        let store = store();
        let payload = json!({
            "sz000001": {
                "code": "000001",
                "exchange": "sz",
                "period_name": "day",
                "adjust_mode": "none",
                "bars": [{"time": "2026-11-27T15:00:00+08:00", "close": 12.23}]
            },
            "sh600000": {
                "code": "600000",
                "exchange": "sh",
                "period_name": "day",
                "adjust_mode": "none",
                "bars": [{"time": "2026-11-26T15:00:00+08:00", "close": 10.67}]
            }
        });
        let outcome = match persist_typed(
            &store,
            "kline.daily",
            &payload,
            &json!({}),
            "2026-11-28",
            11,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "kline");
        assert_eq!(outcome.rows, 2);
        assert_eq!(outcome.watermark.as_deref(), Some("2026-11-27"));
        let sz = match store.list_klines(Some("sz000001"), Some("day"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(sz.len(), 1);
        assert_eq!(sz[0].close, Some(12.23));
        let sh = match store.list_klines(Some("sh600000"), Some("day"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(sh.len(), 1);
        assert_eq!(sh[0].close, Some(10.67));
    }

    #[test]
    fn multi_code_minute_and_tick_maps_project_every_security() {
        let store = store();
        let minutes = json!({
            "sz000001": {
                "code": "000001",
                "exchange": "sz",
                "points": [{"time_label": "09:31", "price": 12.3, "volume": 100}]
            },
            "sh600000": {
                "code": "600000",
                "exchange": "sh",
                "points": [{"time_label": "09:31", "price": 10.6, "volume": 200}]
            }
        });
        let outcome = match persist_typed(
            &store,
            "minute.today",
            &minutes,
            &json!({}),
            "2026-11-28",
            12,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "minute");
        assert_eq!(outcome.rows, 2);

        let ticks = json!({
            "sz000001": {
                "code": "000001",
                "exchange": "sz",
                "ticks": [{"absolute_index": 1, "time_label": "09:31", "price": 12.3}]
            },
            "sh600000": {
                "code": "600000",
                "exchange": "sh",
                "ticks": [{"absolute_index": 2, "time_label": "09:31", "price": 10.6}]
            }
        });
        let outcome =
            match persist_typed(&store, "trade.tick", &ticks, &json!({}), "2026-11-28", 13) {
                Ok(outcome) => outcome,
                Err(error) => panic!("persist: {error}"),
            };
        assert_eq!(outcome.kind, "tick");
        assert_eq!(outcome.rows, 2);
    }

    #[test]
    fn envelopes_are_not_mistaken_for_a_code_map() {
        // `{"records": [...]}` / `{"entry": ...}` / `{"result": ...}` must reach
        // their adapter untouched; only security-keyed maps are unfolded.
        assert!(expand_code_map(&json!({"records": [{"a": 1}]})).is_none());
        assert!(expand_code_map(&json!({"entry": "x", "raw": {}})).is_none());
        assert!(expand_code_map(&json!({"result": {}})).is_none());
        assert!(expand_code_map(&json!({})).is_none());
        assert!(expand_code_map(&json!([])).is_none());
        // A date-keyed map is 8 characters but its prefix is not an exchange.
        assert!(expand_code_map(&json!({"20261127": {"bars": []}})).is_none());
        // A mixed map (one security, one envelope key) is left alone as well.
        assert!(expand_code_map(&json!({"sz000001": {}, "extra": {}})).is_none());
        assert_eq!(
            expand_code_map(&json!({"sz000001": {}, "600000": {}})).map(|items| items.len()),
            Some(2)
        );
    }

    #[test]
    fn grouped_rows_are_counted_per_security() {
        // The shard row count used to report 1 for a whole basket of codes.
        let payload = json!({
            "sz000001": {"code": "000001", "bars": [{"time": "2026-11-27T15:00:00+08:00"}]},
            "sh600000": {
                "code": "600000",
                "bars": [
                    {"time": "2026-11-26T15:00:00+08:00"},
                    {"time": "2026-11-27T15:00:00+08:00"}
                ]
            }
        });
        assert_eq!(crate::collect::count_rows(&payload), 3);
        assert_eq!(crate::collect::count_rows(&json!({"records": [1, 2]})), 2);
        // `points` / `ticks` are series envelopes too; leaving them out made a
        // 1.3 MB tick page report a single row.
        assert_eq!(crate::collect::count_rows(&json!({"points": [1, 2, 3]})), 3);
        assert_eq!(crate::collect::count_rows(&json!({"ticks": [1, 2]})), 2);
        assert_eq!(
            crate::collect::count_rows(&json!({
                "sz000001": {"code": "000001", "points": [1, 2]},
                "sh600000": {"code": "600000", "points": [1, 2, 3]}
            })),
            5
        );
    }

    #[test]
    fn unknown_dataset_is_silent_but_shape_mismatch_is_reported() {
        let store = store();
        // A dataset with no typed table at all: silence is the correct answer.
        let unmapped = match persist_typed(
            &store,
            "unmapped.dataset",
            &json!({"a": 1}),
            &json!({}),
            "2026-11-28",
            1,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(unmapped.rows, 0);
        assert_eq!(unmapped.kind, "raw");
        assert_eq!(unmapped.skipped, None);

        // A dataset that *does* own a typed table but whose payload no longer
        // matches it. This is the case that used to be indistinguishable from
        // the one above — the exact failure mode that let `trade.today` report
        // nine million successful rows into an empty table.
        let mismatched = match persist_typed(
            &store,
            "quote.snapshot",
            &json!({"a": 1}),
            &json!({}),
            "2026-11-28",
            1,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(mismatched.rows, 0);
        assert!(
            mismatched
                .skipped
                .is_some_and(|reason| reason.contains("not an array")),
            "shape mismatch must be reported, got {:?}",
            mismatched.skipped
        );

        let no_bars = match persist_typed(
            &store,
            "kline.daily",
            &json!({"code": "sz000001"}),
            &json!({}),
            "2026-11-28",
            1,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(no_bars.rows, 0);
        assert!(
            no_bars
                .skipped
                .is_some_and(|reason| reason.contains("bars")),
            "missing bars array must be reported, got {:?}",
            no_bars.skipped
        );

        // A multi-code map whose members are all malformed must still surface
        // the reason: the per-security recursion is where the 9.3M-row case
        // went wrong, so the fold has to propagate it.
        let grouped = match persist_typed(
            &store,
            "kline.daily",
            &json!({
                "sz000001": {"code": "000001", "exchange": "sz"},
                "sz000002": {"code": "000002", "exchange": "sz"},
            }),
            &json!({}),
            "2026-11-28",
            1,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(grouped.rows, 0);
        assert!(
            grouped.skipped.is_some(),
            "a grouped fold with zero rows must keep the reason"
        );
    }

    #[test]
    fn a_successful_projection_clears_the_skip_reason() {
        let store = store();
        // One good member among bad ones: the contract is proven, so the fold
        // must report success rather than a skip.
        let mixed = match persist_typed(
            &store,
            "kline.daily",
            &json!({
                "sz000001": {"code": "000001", "exchange": "sz"},
                "sz000002": {
                    "code": "000002",
                    "exchange": "sz",
                    "bars": [{"time": "2026-11-28", "open": 1.0, "high": 2.0, "low": 0.5, "close": 1.5, "volume": 10.0, "amount": 15.0}]
                },
            }),
            &json!({}),
            "2026-11-28",
            1,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert!(mixed.rows > 0);
        assert_eq!(mixed.skipped, None);
    }

    #[test]
    fn minutes_project_time_labels_and_keep_requested_date() {
        let store = store();
        let payload = json!({
            "code": "000001",
            "exchange": "sz",
            "points": [
                {"index": 0, "price": 12.45, "avg_price": 12.4391, "volume": 37_878.0, "time_label": "09:31"},
                {"index": 1, "price": 12.4, "avg_price": 12.4352, "volume": 13_511.0, "time_label": "09:32"},
                {"index": 2, "price": 12.4, "avg_price": 12.4352, "volume": 0.0, "time_label": "bogus"}
            ]
        });
        let outcome = match persist_typed(
            &store,
            "minute.history",
            &payload,
            &json!({"code": "sz000001", "trading_date": "2026-11-27"}),
            "2026-11-27",
            5,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "minute");
        assert_eq!(outcome.rows, 2, "garbage time labels are skipped");
        let rows = match store.list_minutes(Some("sz000001"), Some("2026-11-27"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].minute, "09:31");
        assert_eq!(rows[0].price, Some(12.45));
        assert_eq!(rows[0].avg_price, Some(12.4391));
    }

    #[test]
    fn every_trade_dataset_spelling_reaches_the_tick_table() {
        // The failure this covers is silent: the shard still succeeds and its
        // row count is right, because that count comes from the payload, so an
        // operator only notices when `trade_ticks` turns out to be empty.
        let page = json!({
            "code": "000001",
            "exchange": "sz",
            "ticks": [
                {"index": 0, "absolute_index": 0, "time_label": "13:28", "price": 12.26, "volume": 107.0, "side": "sell"}
            ]
        });
        for dataset in [
            "tick.today",
            "trade.tick.today",
            "trade.today",
            "trades.today",
        ] {
            let store = store();
            if let Err(error) = persist_typed(
                &store,
                dataset,
                &page,
                &json!({"code": "sz000001"}),
                "2026-11-28",
                3,
            ) {
                panic!("persist {dataset}: {error}");
            }
            let rows = match store.list_ticks(Some("sz000001"), Some("2026-11-28"), 10, 0) {
                Ok(rows) => rows,
                Err(error) => panic!("list {dataset}: {error}"),
            };
            assert_eq!(
                rows.len(),
                1,
                "dataset {dataset} did not project a tick row"
            );
        }
    }

    #[test]
    fn ticks_use_absolute_index_so_pages_do_not_collide() {
        let store = store();
        let page_one = json!({
            "code": "000001",
            "exchange": "sz",
            "ticks": [
                {"index": 0, "absolute_index": 0, "time_label": "13:28", "price": 12.26, "volume": 107.0, "side": "sell"},
                {"index": 1, "absolute_index": 1, "time_label": "13:28", "price": 12.27, "volume": 200.0, "side": "buy"}
            ]
        });
        let page_two = json!({
            "code": "000001",
            "exchange": "sz",
            "ticks": [
                {"index": 0, "absolute_index": 1800, "time_label": "14:56", "price": 12.3, "volume": 55.0, "side": "buy"}
            ]
        });
        for page in [&page_one, &page_two] {
            if let Err(error) = persist_typed(
                &store,
                "tick.today",
                page,
                &json!({"code": "sz000001"}),
                "2026-11-28",
                3,
            ) {
                panic!("persist: {error}");
            }
        }
        let rows = match store.list_ticks(Some("sz000001"), Some("2026-11-28"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 3, "both pages coexist");
        assert_eq!(rows[0].seq, 0);
        assert_eq!(rows[2].seq, 1800);
        assert_eq!(rows[2].time.as_deref(), Some("14:56"));
        assert_eq!(rows[0].side.as_deref(), Some("sell"));
    }

    #[test]
    fn f10_documents_are_keyed_by_entry_and_section() {
        let store = store();
        let payload = json!({
            "entry": "CWServ.tdxf10_gg_gsgk",
            "error_code": 0,
            "raw": {"ResultSets": [{"ColName": ["T035"], "Content": [["A股"]]}]}
        });
        let outcome = match persist_typed(
            &store,
            "f10.company_profile",
            &payload,
            &json!({"code": "sz000001", "section": "8"}),
            "2026-11-28",
            11,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "f10");
        assert_eq!(outcome.rows, 1);
        let rows = match store.list_f10(Some("sz000001"), None, 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entry, "CWServ.tdxf10_gg_gsgk");
        assert_eq!(rows[0].section, "8");
        let document = match store.get_f10_document("sz000001", "CWServ.tdxf10_gg_gsgk", "8") {
            Ok(Some(document)) => document,
            Ok(None) => panic!("document must exist"),
            Err(error) => panic!("get: {error}"),
        };
        assert_eq!(document["error_code"], json!(0));
        assert_eq!(
            document["raw"]["ResultSets"][0]["ColName"][0],
            json!("T035")
        );
    }

    #[test]
    fn f10_without_a_code_or_board_is_skipped() {
        let store = store();
        let outcome = match persist_typed(
            &store,
            "f10.hy_summary",
            &json!({"entry": "CWServ.skef10_hy_hqtj"}),
            &json!({"section": "hqtj"}),
            "2026-11-28",
            2,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.rows, 0);
    }

    #[test]
    fn clock_helpers_reject_garbage() {
        assert!(is_clock_label("09:31"));
        assert!(!is_clock_label("9:31"));
        assert!(!is_clock_label("24:00"));
        assert!(!is_clock_label("09:60"));
        assert_eq!(minutes_to_clock(808).as_deref(), Some("13:28"));
        assert_eq!(minutes_to_clock(570).as_deref(), Some("09:30"));
        assert_eq!(minutes_to_clock(-1), None);
        assert_eq!(minutes_to_clock(1440), None);
    }

    #[test]
    fn financials_convert_documented_units() {
        let store = store();
        let payload = json!({
            "records": [{
                "exchange": "sz",
                "code": "000001",
                "updated_date": "2026-08-15",
                "ipo_date": "1991-04-03",
                "eps_raw": 1.2400000095367432,
                "mei_gu_jing_zi_chan_raw_float": 24.559999465942383,
                "zong_zi_chan_raw_float": 6_028_785_152.0,
                "jing_zi_chan_raw_float": 556_700_992.0,
                "zhu_ying_shou_ru_raw_float": 103_100_000.0,
                "jing_li_run_raw_float": 39_186_000.0,
                "ying_ye_li_run_raw_float": 46_847_000.0,
                "zong_gu_ben_raw_float": 1_940_591.875,
                "liu_tong_gu_ben_raw_float": 1_940_568.5,
                "gu_dong_ren_shu_raw_float": 406_492.0,
                "province_raw": 18,
                "industry_raw": 1
            }],
            "raw_payload": ""
        });
        let outcome = match persist_typed(
            &store,
            "finance.snapshot",
            &payload,
            &json!({"codes": ["sz000001"]}),
            "2026-11-28",
            4,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "financial_snapshot");
        assert_eq!(outcome.rows, 1);
        assert_eq!(outcome.watermark.as_deref(), Some("2026-08-15"));
        let rows = match store.list_financial_snapshots(Some("sz000001"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.updated_date, "2026-08-15");
        assert_eq!(row.ipo_date.as_deref(), Some("1991-04-03"));
        assert_eq!(row.eps, Some(1.2400000095367432));
        // 千元 → 元
        assert_eq!(row.total_assets, Some(6_028_785_152_000.0));
        assert_eq!(row.net_profit, Some(39_186_000_000.0));
        // 万股 → 股
        assert_eq!(row.total_shares, Some(19_405_918_750.0));
        assert_eq!(row.float_shares, Some(19_405_685_000.0));
        assert_eq!(row.shareholders, Some(406_492));
        assert_eq!(row.industry_code, Some(1));
    }

    #[test]
    fn financial_records_without_a_date_are_skipped() {
        let store = store();
        let payload = json!({"records": [{"exchange": "sz", "code": "000001", "eps_raw": 1.0}]});
        let outcome = match persist_typed(
            &store,
            "corporate.finance_batch",
            &payload,
            &json!({}),
            "2026-11-28",
            1,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.rows, 0);
        assert_eq!(outcome.watermark, None);
    }

    #[test]
    fn capital_changes_keep_category_and_values() {
        let store = store();
        let payload = json!({
            "code": "000001",
            "exchange": "sz",
            "records": [
                {"date": "1990-03-01", "category_raw": 1, "category_name": "除权除息",
                 "c1_value": 0.0, "c2_value": 3.56, "c3_value": 0.0, "c4_value": 1.0},
                {"date": "1991-04-03", "category_raw": 5, "category_name": "股本变化",
                 "c1_value": 0.0, "c2_value": 0.0, "c3_value": 2650.0, "c4_value": 4850.017}
            ]
        });
        let outcome = match persist_typed(
            &store,
            "capital.changes",
            &payload,
            &json!({"code": "sz000001"}),
            "2026-11-28",
            6,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "capital_change");
        assert_eq!(outcome.rows, 2);
        let rows = match store.list_capital_changes(Some("sz000001"), 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].change_date, "1991-04-03");
        assert_eq!(rows[0].category, 5);
        assert_eq!(rows[0].category_name.as_deref(), Some("股本变化"));
        assert_eq!(rows[1].c2, Some(3.56));
    }

    #[test]
    fn board_f10_documents_key_on_the_hy_parameter() {
        let store = store();
        let payload = json!({
            "entry": "CWServ.skef10_hy_hqtj",
            "error_code": 0,
            "result_sets": [{"ColName": ["T001", "T002"], "Content": [["2026-11-27", 1303.35]]}]
        });
        let outcome = match persist_typed(
            &store,
            "f10.hy_summary",
            &payload,
            &json!({"hy": "881319"}),
            "2026-11-28",
            8,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("persist: {error}"),
        };
        assert_eq!(outcome.kind, "f10");
        assert_eq!(outcome.rows, 1);
        let rows = match store.list_f10(Some("881319"), None, 10, 0) {
            Ok(rows) => rows,
            Err(error) => panic!("list: {error}"),
        };
        assert_eq!(rows.len(), 1, "board code is stored as the document key");
        assert_eq!(rows[0].entry, "CWServ.skef10_hy_hqtj");
        assert_eq!(rows[0].section, "default");
    }

    #[test]
    fn market_timestamps_reject_garbage() {
        assert_eq!(
            market_timestamp("2026-11-28", 9_300_000),
            Some("2026-11-28T09:30:00+08:00".to_owned())
        );
        assert_eq!(
            market_timestamp("2026-11-28", 15_331_478),
            Some("2026-11-28T15:33:14+08:00".to_owned())
        );
        assert_eq!(market_timestamp("2026-11-28", -1), None);
        assert_eq!(market_timestamp("2026-11-28", 250_000_000), None);
    }
}
