//! Pure projection functions for Sector Center upstream payloads.
//!
//! Every function is deterministic and network-free. Missing dates or fields
//! are skipped with warnings; nothing is filled with the request or collection
//! date, and unconfirmed units stay `"unknown"`.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::{
    accept_upstream_trade_date, exchange_for_stock, make_sector_id, normalize_stock_digits,
    parse_sector_id, trade_date_from_value, ParsedSectorData, SectorCatalogRecord,
    SectorFlowRecord, SectorMemberRecord, SectorSnapshotRecord, SECTOR_MAX_MEMBER_FLOW_PAIRS,
    SECTOR_SOURCE_EM, SECTOR_SOURCE_F10, SECTOR_SOURCE_KPH, SECTOR_SOURCE_MONEY_FLOW,
};

fn json_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text == "-" {
                None
            } else {
                Some(text.to_owned())
            }
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn json_code(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text == "-" {
                None
            } else {
                Some(text.to_owned())
            }
        }
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Some(integer.to_string())
            } else {
                number.as_f64().map(|value| format!("{value:.0}"))
            }
        }
        _ => None,
    }
}

fn json_f64(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64().filter(|value| value.is_finite()),
        Value::String(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite()),
        _ => None,
    }
}

fn json_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|value| value.is_finite() && value.fract() == 0.0)
                .map(|value| value as i64)
        }),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn row_json(row: &Map<String, Value>) -> Option<String> {
    serde_json::to_string(&Value::Object(row.clone())).ok()
}

fn f10_rows(payload: &Value) -> Option<Vec<&Map<String, Value>>> {
    let table = payload
        .get("result_sets")
        .and_then(Value::as_array)
        .and_then(|tables| tables.first())?;
    let rows = table.get("rows")?.as_array()?;
    Some(rows.iter().filter_map(Value::as_object).collect())
}

fn extra_n006_n010(row: &Map<String, Value>) -> Option<String> {
    let mut extra = Map::new();
    for key in ["N006", "N007", "N008", "N009", "N010"] {
        if let Some(value) = row.get(key) {
            extra.insert(key.to_owned(), value.clone());
        }
    }
    if extra.is_empty() {
        None
    } else {
        serde_json::to_string(&Value::Object(extra)).ok()
    }
}

/// Project TDX F10 `board_trading` rows (`section=board_trading`, arg `004`).
///
/// `N001` is the authoritative trade date under the frozen rule: a valid
/// calendar date not later than Shanghai today; weekends/holidays are accepted.
pub fn parse_f10_board_trading(payload: &Value, sector_id: &str) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(rows) = f10_rows(payload) else {
        parsed.skipped_reason = Some("f10_board_trading_missing_result_sets".to_owned());
        return parsed;
    };
    for (index, row) in rows.into_iter().enumerate() {
        let trade_date = match accept_upstream_trade_date(row.get("N001").unwrap_or(&Value::Null)) {
            Some(date) => date,
            None => {
                parsed
                    .warnings
                    .push(format!("f10_board_trading_invalid_trade_date_row_{index}"));
                continue;
            }
        };
        parsed.snapshot_rows.push(SectorSnapshotRecord {
            sector_id: sector_id.to_owned(),
            trade_date,
            source: SECTOR_SOURCE_F10.to_owned(),
            index_value: json_f64(row.get("N002")),
            change_pct: None,
            change_pct_unit: "unknown".to_owned(),
            turnover_amount: json_f64(row.get("N003")),
            amount_unit: "unknown".to_owned(),
            turnover_rate: None,
            amplitude: None,
            up_count: json_i64(row.get("N004")),
            down_count: json_i64(row.get("N005")),
            member_count: None,
            lead_stock_code: None,
            lead_stock_name: None,
            lead_stock_change_pct: None,
            raw_json: row_json(row),
        });
    }
    if parsed.snapshot_rows.is_empty() && parsed.warnings.is_empty() {
        parsed.skipped_reason = Some("f10_board_trading_empty".to_owned());
    }
    parsed
}

/// Project TDX F10 `board_flow` rows (`section=board_flow`).
///
/// The response mixes a sector summary row (`N002 == "板块"` and `N003 ==
/// requested code`) with member rows. Only rows with a frozen-rule valid
/// `N001` produce flow rows. `N005` maps to `main_net`; `N006`..`N010` are kept
/// verbatim in `extra_json` and never mapped to four-tier columns.
pub fn parse_f10_board_flow(
    payload: &Value,
    sector_id: &str,
    fallback_name: &str,
) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(rows) = f10_rows(payload) else {
        parsed.skipped_reason = Some("f10_board_flow_missing_result_sets".to_owned());
        return parsed;
    };
    let (namespace, requested_code) = match parse_sector_id(sector_id) {
        Some((namespace, code)) => (namespace.to_owned(), code.to_owned()),
        None => ("tdx".to_owned(), sector_id.to_owned()),
    };
    let mut saw_summary = false;
    for (index, row) in rows.into_iter().enumerate() {
        let n002 = json_text(row.get("N002"));
        let n003 = json_code(row.get("N003"));
        let is_summary = n002.as_deref() == Some("板块")
            && n003.as_deref().is_some_and(|code| code == requested_code);
        let trade_date = accept_upstream_trade_date(row.get("N001").unwrap_or(&Value::Null));
        if is_summary {
            saw_summary = true;
            let name = if fallback_name.trim().is_empty() {
                json_text(row.get("N004")).unwrap_or_else(|| requested_code.clone())
            } else {
                fallback_name.trim().to_owned()
            };
            if let Some(sector_id) = make_sector_id(&namespace, &requested_code) {
                parsed.catalog_rows.push(SectorCatalogRecord {
                    sector_id,
                    source: namespace.clone(),
                    sector_code: requested_code.clone(),
                    sector_name: name,
                    category: "board".to_owned(),
                    level: None,
                    parent_id: None,
                    member_count: None,
                    raw_json: row_json(row),
                });
            }
            match trade_date {
                Some(trade_date) => parsed.flow_rows.push(SectorFlowRecord {
                    sector_id: sector_id.to_owned(),
                    trade_date,
                    source: SECTOR_SOURCE_F10.to_owned(),
                    stock_code: String::new(),
                    main_net: json_f64(row.get("N005")),
                    main_net_ratio: None,
                    super_large_net: None,
                    large_net: None,
                    medium_net: None,
                    small_net: None,
                    main_buy_net: None,
                    amount_unit: "unknown".to_owned(),
                    ratio_unit: "unknown".to_owned(),
                    extra_json: extra_n006_n010(row),
                    raw_json: row_json(row),
                }),
                None => parsed
                    .warnings
                    .push(format!("f10_board_flow_invalid_trade_date_row_{index}")),
            }
            continue;
        }
        let Some(code) = n003.as_deref().and_then(normalize_stock_digits) else {
            // Non-summary rows without a valid six-digit member code are not
            // silently turned into member flows.
            continue;
        };
        let Some(trade_date) = trade_date else {
            parsed
                .warnings
                .push(format!("f10_board_flow_invalid_trade_date_row_{index}"));
            continue;
        };
        parsed.flow_rows.push(SectorFlowRecord {
            sector_id: sector_id.to_owned(),
            trade_date,
            source: SECTOR_SOURCE_F10.to_owned(),
            stock_code: code,
            main_net: json_f64(row.get("N005")),
            main_net_ratio: None,
            super_large_net: None,
            large_net: None,
            medium_net: None,
            small_net: None,
            main_buy_net: None,
            amount_unit: "unknown".to_owned(),
            ratio_unit: "unknown".to_owned(),
            extra_json: extra_n006_n010(row),
            raw_json: row_json(row),
        });
    }
    if !saw_summary && parsed.warnings.is_empty() {
        parsed
            .warnings
            .push("f10_board_flow_summary_row_missing".to_owned());
    }
    if parsed.catalog_rows.is_empty() && parsed.flow_rows.is_empty() && parsed.warnings.is_empty() {
        parsed.skipped_reason = Some("f10_board_flow_empty".to_owned());
    }
    parsed
}

fn trusted_response_date(payload: &Value, item: &Map<String, Value>) -> Option<String> {
    // Only explicit response trade-date fields are trusted. Request dates such
    // as top-level `date` are deliberately ignored.
    if let Some(value) = item.get("trade_date") {
        if let Some(date) = accept_upstream_trade_date(value) {
            return Some(date);
        }
    }
    if let Some(value) = payload.get("trade_date") {
        if let Some(date) = accept_upstream_trade_date(value) {
            return Some(date);
        }
    }
    if let Some(value) = payload.pointer("/data/trade_date") {
        if let Some(date) = accept_upstream_trade_date(value) {
            return Some(date);
        }
    }
    None
}

/// Project Eastmoney sector ranking rows (`market.em_sectors`).
///
/// Catalog rows are always produced. Snapshot rows are produced only when the
/// response itself carries a trusted trade-date field; a request date is never
/// substituted.
pub fn parse_em_sectors(
    payload: &Value,
    sector_type: &str,
    target_code: Option<&str>,
) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(items) = payload.get("items").and_then(Value::as_array) else {
        parsed.skipped_reason = Some("em_sectors_missing_items".to_owned());
        return parsed;
    };
    let payload_type =
        json_text(payload.get("sector_type")).unwrap_or_else(|| sector_type.to_owned());
    let mut verified_date = false;
    let mut unverified_warned = false;
    for item in items.iter().filter_map(Value::as_object) {
        let Some(code) = json_text(item.get("sector_code")) else {
            continue;
        };
        if let Some(target) = target_code {
            if !code.eq_ignore_ascii_case(target.trim()) {
                continue;
            }
        }
        let Some(sector_id) = make_sector_id("em", &code) else {
            parsed
                .warnings
                .push(format!("em_sectors_invalid_code:{code}"));
            continue;
        };
        parsed.catalog_rows.push(SectorCatalogRecord {
            sector_id: sector_id.clone(),
            source: SECTOR_SOURCE_EM.to_owned(),
            sector_code: code,
            sector_name: json_text(item.get("sector_name")).unwrap_or_default(),
            category: payload_type.clone(),
            level: None,
            parent_id: None,
            member_count: None,
            raw_json: row_json(item),
        });
        if let Some(trade_date) = trusted_response_date(payload, item) {
            verified_date = true;
            parsed.snapshot_rows.push(SectorSnapshotRecord {
                sector_id,
                trade_date,
                source: SECTOR_SOURCE_EM.to_owned(),
                index_value: json_f64(item.get("price")),
                change_pct: json_f64(item.get("change_pct")),
                change_pct_unit: "unknown".to_owned(),
                turnover_amount: None,
                amount_unit: "unknown".to_owned(),
                turnover_rate: None,
                amplitude: None,
                up_count: json_i64(item.get("up_count")),
                down_count: json_i64(item.get("down_count")),
                member_count: None,
                lead_stock_code: json_text(item.get("lead_stock_code")),
                lead_stock_name: json_text(item.get("lead_stock_name")),
                lead_stock_change_pct: json_f64(item.get("lead_stock_chg")),
                raw_json: row_json(item),
            });
        } else if !unverified_warned {
            unverified_warned = true;
            parsed.warnings.push("trade_date_unverified".to_owned());
        }
    }
    if target_code.is_some() && parsed.catalog_rows.is_empty() {
        parsed.warnings.push("em_sector_not_found".to_owned());
    }
    let _ = verified_date;
    parsed
}

/// Project Eastmoney sector member rows (`market.em_sector_stocks`).
pub fn parse_em_sector_stocks(payload: &Value, sector_id: &str) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(items) = payload.get("items").and_then(Value::as_array) else {
        parsed.skipped_reason = Some("em_sector_stocks_missing_items".to_owned());
        return parsed;
    };
    for item in items.iter().filter_map(Value::as_object) {
        let Some(code) = json_text(item.get("stock_code"))
            .as_deref()
            .and_then(normalize_stock_digits)
        else {
            continue;
        };
        parsed.member_rows.push(SectorMemberRecord {
            sector_id: sector_id.to_owned(),
            exchange: exchange_for_stock(&code).map(str::to_owned),
            stock_code: code,
            stock_name: json_text(item.get("stock_name")),
            weight: None,
            in_date: None,
            source: SECTOR_SOURCE_EM.to_owned(),
            raw_json: row_json(item),
        });
    }
    parsed
}

/// Project Eastmoney sector daily fund-flow rows (`market.em_sector_flow`).
pub fn parse_em_sector_flow(payload: &Value, sector_id: &str) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(items) = payload.get("items").and_then(Value::as_array) else {
        parsed.skipped_reason = Some("em_sector_flow_missing_items".to_owned());
        return parsed;
    };
    for item in items.iter().filter_map(Value::as_object) {
        let Some(trade_date) = item.get("trade_date").and_then(accept_upstream_trade_date) else {
            parsed
                .warnings
                .push("em_sector_flow_invalid_trade_date".to_owned());
            continue;
        };
        parsed.flow_rows.push(SectorFlowRecord {
            sector_id: sector_id.to_owned(),
            trade_date,
            source: SECTOR_SOURCE_EM.to_owned(),
            stock_code: String::new(),
            main_net: json_f64(item.get("main_net")),
            main_net_ratio: json_f64(item.get("main_net_ratio")),
            super_large_net: json_f64(item.get("super_large_net")),
            large_net: json_f64(item.get("large_net")),
            medium_net: json_f64(item.get("medium_net")),
            small_net: json_f64(item.get("small_net")),
            main_buy_net: None,
            amount_unit: "unknown".to_owned(),
            ratio_unit: "unknown".to_owned(),
            extra_json: None,
            raw_json: row_json(item),
        });
    }
    parsed
}

/// Project Eastmoney sector daily K-line rows (`market.em_sector_kline`).
pub fn parse_em_sector_kline(payload: &Value, sector_id: &str) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(items) = payload.get("items").and_then(Value::as_array) else {
        parsed.skipped_reason = Some("em_sector_kline_missing_items".to_owned());
        return parsed;
    };
    for item in items.iter().filter_map(Value::as_object) {
        let Some(trade_date) = item.get("trade_date").and_then(accept_upstream_trade_date) else {
            parsed
                .warnings
                .push("em_sector_kline_invalid_trade_date".to_owned());
            continue;
        };
        parsed.snapshot_rows.push(SectorSnapshotRecord {
            sector_id: sector_id.to_owned(),
            trade_date,
            source: SECTOR_SOURCE_EM.to_owned(),
            index_value: json_f64(item.get("close")),
            change_pct: json_f64(item.get("change_pct")),
            change_pct_unit: "unknown".to_owned(),
            turnover_amount: json_f64(item.get("amount")),
            amount_unit: "unknown".to_owned(),
            turnover_rate: json_f64(item.get("turnover_rate")),
            amplitude: json_f64(item.get("amplitude")),
            up_count: None,
            down_count: None,
            member_count: None,
            lead_stock_code: None,
            lead_stock_name: None,
            lead_stock_change_pct: None,
            raw_json: row_json(item),
        });
    }
    parsed
}

/// Project Kaipanhong sector ranking rows (`market.kph_sector_ranking`).
///
/// The request `date` returned by the gateway is never used as `trade_date`.
/// Only an explicit item/top-level `trade_date` produces snapshot/flow rows.
pub fn parse_kph_sector_ranking(payload: &Value, target_plate: Option<&str>) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(items) = payload.get("items").and_then(Value::as_array) else {
        parsed.skipped_reason = Some("kph_sector_ranking_missing_items".to_owned());
        return parsed;
    };
    let category = json_text(payload.get("zs_type")).unwrap_or_else(|| "industry".to_owned());
    let target = target_plate
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let mut matched_target = false;
    for item in items.iter().filter_map(Value::as_object) {
        let Some(plate_id) = json_code(item.get("plate_id")) else {
            continue;
        };
        if let Some(target) = target {
            if plate_id != target {
                continue;
            }
            matched_target = true;
        }
        let Some(sector_id) = make_sector_id("kph", &plate_id) else {
            parsed
                .warnings
                .push(format!("kph_sector_invalid_plate_id:{plate_id}"));
            continue;
        };
        parsed.catalog_rows.push(SectorCatalogRecord {
            sector_id: sector_id.clone(),
            source: SECTOR_SOURCE_KPH.to_owned(),
            sector_code: plate_id,
            sector_name: json_text(item.get("plate_name")).unwrap_or_default(),
            category: category.clone(),
            level: None,
            parent_id: None,
            member_count: json_i64(item.get("stock_count")),
            raw_json: row_json(item),
        });
        let trade_date = trusted_response_date(payload, item);
        match trade_date {
            Some(trade_date) => {
                parsed.snapshot_rows.push(SectorSnapshotRecord {
                    sector_id: sector_id.clone(),
                    trade_date: trade_date.clone(),
                    source: SECTOR_SOURCE_KPH.to_owned(),
                    index_value: None,
                    change_pct: json_f64(item.get("change_pct")),
                    change_pct_unit: "unknown".to_owned(),
                    turnover_amount: None,
                    amount_unit: "unknown".to_owned(),
                    turnover_rate: None,
                    amplitude: None,
                    up_count: None,
                    down_count: None,
                    member_count: json_i64(item.get("stock_count")),
                    lead_stock_code: None,
                    lead_stock_name: None,
                    lead_stock_change_pct: None,
                    raw_json: row_json(item),
                });
                let mut extra = Map::new();
                for key in [
                    "net_inflow_5d",
                    "change_pct2",
                    "amount",
                    "buy_amount",
                    "sell_amount",
                ] {
                    if let Some(value) = item.get(key) {
                        extra.insert(key.to_owned(), value.clone());
                    }
                }
                parsed.flow_rows.push(SectorFlowRecord {
                    sector_id,
                    trade_date,
                    source: SECTOR_SOURCE_KPH.to_owned(),
                    stock_code: String::new(),
                    main_net: json_f64(item.get("net_inflow")),
                    main_net_ratio: None,
                    super_large_net: None,
                    large_net: None,
                    medium_net: None,
                    small_net: None,
                    main_buy_net: None,
                    amount_unit: "unknown".to_owned(),
                    ratio_unit: "unknown".to_owned(),
                    extra_json: if extra.is_empty() {
                        None
                    } else {
                        serde_json::to_string(&Value::Object(extra)).ok()
                    },
                    raw_json: row_json(item),
                });
            }
            None => {
                if !parsed
                    .warnings
                    .iter()
                    .any(|item| item == "trade_date_unverified")
                {
                    parsed.warnings.push("trade_date_unverified".to_owned());
                }
            }
        }
    }
    if target.is_some() && !matched_target {
        parsed
            .warnings
            .push("kph_target_plate_not_in_ranking".to_owned());
    }
    parsed
}

/// Project Kaipanhong sector member rows (`market.kph_sector_stocks`).
pub fn parse_kph_sector_stocks(payload: &Value, sector_id: &str) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let Some(items) = payload.get("items").and_then(Value::as_array) else {
        parsed.skipped_reason = Some("kph_sector_stocks_missing_items".to_owned());
        return parsed;
    };
    for item in items.iter().filter_map(Value::as_object) {
        let Some(code) = json_text(item.get("code"))
            .as_deref()
            .and_then(normalize_stock_digits)
        else {
            continue;
        };
        parsed.member_rows.push(SectorMemberRecord {
            sector_id: sector_id.to_owned(),
            exchange: exchange_for_stock(&code).map(str::to_owned),
            stock_code: code,
            stock_name: json_text(item.get("name")),
            weight: None,
            in_date: None,
            source: SECTOR_SOURCE_KPH.to_owned(),
            raw_json: row_json(item),
        });
    }
    parsed
}

fn canonical_code(raw: &str) -> Option<String> {
    normalize_stock_digits(raw)
}

/// Expand `money_flow.daily` records into per-sector member flow rows.
///
/// `by_code` maps a canonical six-digit stock code to the sector ids that own
/// it. An object payload (`{code: [record, ...]}`) is the normal multi-code
/// gateway shape; an array payload is accepted only when `by_code` has exactly
/// one code. Rows without a valid `date` are skipped.
pub fn parse_money_flow_daily(
    payload: &Value,
    by_code: &HashMap<String, Vec<String>>,
) -> ParsedSectorData {
    let mut parsed = ParsedSectorData::default();
    let mut normalized: HashMap<String, Vec<String>> = HashMap::new();
    for (raw_code, sectors) in by_code {
        let Some(code) = canonical_code(raw_code) else {
            parsed
                .warnings
                .push(format!("member_flow_invalid_code:{raw_code}"));
            continue;
        };
        let entry = normalized.entry(code).or_default();
        for sector in sectors {
            if !entry.contains(sector) {
                entry.push(sector.clone());
            }
        }
    }
    for sectors in normalized.values_mut() {
        sectors.sort();
    }

    let mut blocks: Vec<(String, &Vec<Value>)> = Vec::new();
    match payload {
        Value::Object(map) => {
            for (raw_code, records) in map {
                let Some(code) = canonical_code(raw_code) else {
                    parsed
                        .warnings
                        .push(format!("member_flow_invalid_payload_code:{raw_code}"));
                    continue;
                };
                match records {
                    Value::Array(records) => blocks.push((code, records)),
                    _ => parsed
                        .warnings
                        .push(format!("member_flow_invalid_records:{raw_code}")),
                }
            }
        }
        Value::Array(records) => {
            if normalized.len() == 1 {
                if let Some(code) = normalized.keys().next().cloned() {
                    blocks.push((code, records));
                }
            } else {
                parsed
                    .warnings
                    .push("member_flow_array_without_code".to_owned());
            }
        }
        Value::Null => {
            parsed.skipped_reason = Some("member_flow_empty".to_owned());
            return parsed;
        }
        _ => {
            parsed.skipped_reason = Some("member_flow_invalid_payload".to_owned());
            return parsed;
        }
    }
    if blocks.is_empty() {
        parsed.skipped_reason = Some("member_flow_empty".to_owned());
        return parsed;
    }
    blocks.sort_by(|left, right| left.0.cmp(&right.0));
    let received_codes = blocks
        .iter()
        .map(|(code, _)| code.clone())
        .collect::<Vec<_>>();

    let mut pairs = 0_usize;
    let mut capped = false;
    for (code, records) in blocks {
        let Some(sectors) = normalized.get(&code).filter(|sectors| !sectors.is_empty()) else {
            parsed.warnings.push(format!("member_flow_unmapped:{code}"));
            continue;
        };
        for record in records.iter().filter_map(Value::as_object) {
            let Some(trade_date) = record
                .get("date")
                .and_then(trade_date_from_value)
                .filter(|date| super::valid_past_or_today_date(date))
            else {
                parsed
                    .warnings
                    .push(format!("member_flow_invalid_date:{code}"));
                continue;
            };
            let raw_json = row_json(record);
            for sector_id in sectors {
                if pairs >= SECTOR_MAX_MEMBER_FLOW_PAIRS {
                    capped = true;
                    break;
                }
                pairs += 1;
                parsed.flow_rows.push(SectorFlowRecord {
                    sector_id: sector_id.clone(),
                    trade_date: trade_date.clone(),
                    source: SECTOR_SOURCE_MONEY_FLOW.to_owned(),
                    stock_code: code.clone(),
                    main_net: json_f64(record.get("main_net")),
                    main_net_ratio: json_f64(record.get("main_ratio")),
                    super_large_net: json_f64(record.get("main_super_large_net")),
                    large_net: json_f64(record.get("main_large_net")),
                    medium_net: json_f64(record.get("main_medium_net")),
                    small_net: json_f64(record.get("main_small_net")),
                    main_buy_net: json_f64(record.get("main_buy_net")),
                    amount_unit: "unknown".to_owned(),
                    ratio_unit: "percentage_points".to_owned(),
                    extra_json: None,
                    raw_json: raw_json.clone(),
                });
            }
            if capped {
                break;
            }
        }
        if capped {
            break;
        }
    }
    if capped {
        parsed.warnings.push(format!(
            "member_flow_pair_limit:{SECTOR_MAX_MEMBER_FLOW_PAIRS}"
        ));
    }
    if parsed.flow_rows.is_empty() {
        for code in normalized.keys() {
            if !received_codes.iter().any(|received| received == code) {
                parsed
                    .warnings
                    .push(format!("member_flow_missing_code:{code}"));
            }
        }
    }
    parsed
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use serde_json::json;

    fn f10_payload(rows: Vec<Value>) -> Value {
        json!({"result_sets": [{"rows": rows}]})
    }

    #[test]
    fn f10_board_trading_uses_n001_frozen_rule_and_keeps_raw() {
        let payload = f10_payload(vec![
            json!({"N001": "2026-12-20", "N002": 1373.92, "N003": 12219684864_u64, "N004": 5, "N005": 42, "N006": null, "N007": -0.6}),
            json!({"N001": "2099-01-01", "N002": 1, "N003": 2, "N004": 3, "N005": 4}),
            json!({"N001": "bad", "N002": 1}),
        ]);
        let parsed = parse_f10_board_trading(&payload, "tdx:880472");
        assert_eq!(parsed.snapshot_rows.len(), 1);
        let row = &parsed.snapshot_rows[0];
        assert_eq!(row.trade_date, "2026-12-20");
        assert_eq!(row.source, "f10");
        assert_eq!(row.index_value, Some(1373.92));
        assert_eq!(row.turnover_amount, Some(12219684864.0));
        assert_eq!(row.amount_unit, "unknown");
        assert_eq!(row.up_count, Some(5));
        assert_eq!(row.down_count, Some(42));
        assert_eq!(row.change_pct, None);
        assert!(row.raw_json.as_deref().unwrap().contains("N007"));
        assert_eq!(parsed.warnings.len(), 2);
    }

    #[test]
    fn f10_board_flow_separates_summary_members_and_extra_fields() {
        let payload = f10_payload(vec![
            json!({"N001": 20261223, "N002": "板块", "N003": "880472", "N004": "证券", "N005": -983676674_i64, "N006": -2253107477_i64, "N008": -1137787479.5}),
            json!({"N001": 20261223, "N002": "1", "N003": "600030", "N004": "中信证券", "N005": 12345.5}),
            json!({"N001": "bad", "N002": "1", "N003": "000001", "N005": 1}),
            json!({"N001": 20261223, "N002": "1", "N003": "bad", "N005": 1}),
        ]);
        let parsed = parse_f10_board_flow(&payload, "tdx:880472", "证券");
        assert_eq!(parsed.catalog_rows.len(), 1);
        assert_eq!(parsed.catalog_rows[0].sector_name, "证券");
        assert_eq!(parsed.flow_rows.len(), 2);
        let summary = &parsed.flow_rows[0];
        assert_eq!(summary.stock_code, "");
        assert_eq!(summary.trade_date, "2026-12-23");
        assert_eq!(summary.main_net, Some(-983676674.0));
        assert_eq!(summary.amount_unit, "unknown");
        let extra: Value = serde_json::from_str(summary.extra_json.as_deref().unwrap()).unwrap();
        assert_eq!(extra["N006"], -2253107477_i64);
        assert_eq!(extra["N008"], -1137787479.5);
        assert!(extra.get("N005").is_none());
        let member = &parsed.flow_rows[1];
        assert_eq!(member.stock_code, "600030");
        assert_eq!(member.main_net, Some(12345.5));
        assert!(parsed
            .warnings
            .iter()
            .any(|item| item.contains("invalid_trade_date")));
    }

    #[test]
    fn em_and_kph_do_not_turn_request_date_into_trade_date() {
        let em = json!({
            "sector_type": "industry",
            "date": "2026-12-20",
            "items": [{"sector_code": "BK0475", "sector_name": "证券", "change_pct": 1.2, "up_count": 10, "down_count": 2, "lead_stock_code": "600030", "lead_stock_name": "中信证券", "lead_stock_chg": 2.1}]
        });
        let parsed = parse_em_sectors(&em, "industry", None);
        assert_eq!(parsed.catalog_rows.len(), 1);
        assert_eq!(parsed.catalog_rows[0].sector_id, "em:BK0475");
        assert!(parsed.snapshot_rows.is_empty());
        assert!(parsed.flow_rows.is_empty());
        assert!(parsed
            .warnings
            .iter()
            .any(|item| item == "trade_date_unverified"));

        let kph = json!({
            "zs_type": "industry",
            "date": "2026-12-20",
            "items": [{"plate_id": "BK001", "plate_name": "半导体", "change_pct": 2.35, "net_inflow": 100, "net_inflow_5d": 500, "stock_count": 88}]
        });
        let parsed = parse_kph_sector_ranking(&kph, None);
        assert_eq!(parsed.catalog_rows.len(), 1);
        assert_eq!(parsed.catalog_rows[0].sector_id, "kph:BK001");
        assert_eq!(parsed.catalog_rows[0].member_count, Some(88));
        assert!(parsed.snapshot_rows.is_empty());
        assert!(parsed.flow_rows.is_empty());

        let dated = json!({
            "zs_type": "industry",
            "items": [{"plate_id": "BK001", "plate_name": "半导体", "trade_date": "2026-12-20", "change_pct": 2.35, "net_inflow": 100, "net_inflow_5d": 500, "stock_count": 88}]
        });
        let parsed = parse_kph_sector_ranking(&dated, Some("BK001"));
        assert_eq!(parsed.snapshot_rows.len(), 1);
        assert_eq!(parsed.flow_rows.len(), 1);
        assert_eq!(parsed.flow_rows[0].trade_date, "2026-12-20");
        assert_eq!(parsed.flow_rows[0].main_net, Some(100.0));
    }

    #[test]
    fn money_flow_expands_membership_and_skips_missing_dates() {
        let mut by_code = HashMap::new();
        by_code.insert(
            "600030".to_owned(),
            vec!["tdx:880472".to_owned(), "em:BK0475".to_owned()],
        );
        by_code.insert("000001".to_owned(), Vec::new());
        let payload = json!({
            "600030": [
                {"date": "2026-12-23", "date_raw": 20261223, "main_net": -10.5, "main_ratio": 1.2, "main_super_large_net": -1.0, "main_large_net": -2.0, "main_medium_net": -3.0, "main_small_net": -4.0, "main_buy_net": 5.0},
                {"date": null, "date_raw": 0, "main_net": 1.0},
                {"date": "2099-01-01", "main_net": 2.0}
            ],
            "000001": [{"date": "2026-12-23", "main_net": 3.0}],
            "300750": [{"date": "2026-12-23", "main_net": 4.0}]
        });
        let parsed = parse_money_flow_daily(&payload, &by_code);
        assert_eq!(parsed.flow_rows.len(), 2);
        assert!(parsed
            .flow_rows
            .iter()
            .all(|row| row.stock_code == "600030"));
        assert!(parsed
            .flow_rows
            .iter()
            .all(|row| row.source == "money_flow.daily"));
        assert!(parsed
            .flow_rows
            .iter()
            .all(|row| row.ratio_unit == "percentage_points"));
        assert_eq!(parsed.flow_rows[0].main_net, Some(-10.5));
        assert_eq!(parsed.flow_rows[0].main_net_ratio, Some(1.2));
        assert_eq!(parsed.flow_rows[0].super_large_net, Some(-1.0));
        assert!(parsed
            .warnings
            .iter()
            .any(|item| item.contains("unmapped:300750")));
        assert!(parsed
            .warnings
            .iter()
            .any(|item| item.contains("invalid_date:600030")));
    }

    #[test]
    fn member_parsers_normalize_codes_and_exchange() {
        let em = json!({"items": [{"stock_code": "600030", "stock_name": "中信证券"}]});
        let parsed = parse_em_sector_stocks(&em, "em:BK0475");
        assert_eq!(parsed.member_rows[0].stock_code, "600030");
        assert_eq!(parsed.member_rows[0].exchange.as_deref(), Some("sh"));
        let kph = json!({"items": [{"code": "sh600030", "name": "中信证券"}]});
        let parsed = parse_kph_sector_stocks(&kph, "kph:BK001");
        assert_eq!(parsed.member_rows[0].stock_code, "600030");
        assert_eq!(parsed.member_rows[0].source, "kph");
    }
}
