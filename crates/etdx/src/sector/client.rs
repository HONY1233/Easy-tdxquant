//! Direct data-source helpers for Sector Center collection.
//!
//! These helpers are thin wrappers over the existing F10 HTTP client and the
//! money-flow service. Public market sources (Eastmoney/Kaipanhong) go through
//! `MarketClient`, which keeps every request on the shared market rate-limiter
//! queue; F10 single-sector history uses the independent
//! [`super::gate::F10HistoryLimiter`] (concurrency 1, >=300ms, daily cap).

use std::collections::HashMap;
use std::num::NonZeroU32;

use serde_json::{json, Map, Value};

use crate::f10::{
    AshareCode, CodeUse, F10Client, F10MarketCode, JsonValue, MarketReportQuery, Response,
};
use crate::pacing::{PaceError, PaceOutcome};
use crate::{Error, ErrorKind, OperationOptions, Result, TdxClient};

use super::gate::F10HistoryLimiter;
use super::{
    accept_upstream_trade_date, normalize_stock_digits, F10_BOARD_FLOW_DEFAULT_ARG,
    F10_BOARD_TRADING_ARG,
};

fn json_value(value: &JsonValue) -> Result<Value> {
    let bytes = value.to_json_bytes().map_err(|error| {
        Error::new(
            ErrorKind::Protocol,
            format!("cannot serialize F10 JSON value: {error}"),
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        Error::new(
            ErrorKind::Protocol,
            format!("cannot convert F10 JSON value: {error}"),
        )
    })
}

fn project_row(row: &crate::f10::Row) -> Result<Value> {
    let mut object = Map::new();
    for (name, value) in row.python_projection() {
        object.insert(name, json_value(value)?);
    }
    Ok(Value::Object(object))
}

/// Convert an F10 [`Response`] to the same JSON shape the gateway exposes:
/// `{"entry", "error_code", "result_sets":[{"rows":[{...}]}]}`.
pub fn response_to_value(response: &Response) -> Result<Value> {
    let mut tables = Vec::with_capacity(response.result_sets().len());
    for (index, table) in response.result_sets().iter().enumerate() {
        let rows = table
            .rows()
            .iter()
            .map(project_row)
            .collect::<Result<Vec<_>>>()?;
        tables.push(json!({
            "key": table
                .key()
                .filter(|key| !key.is_empty())
                .map_or_else(|| format!("table{index}"), str::to_owned),
            "columns": table.columns(),
            "rows": rows,
        }));
    }
    Ok(json!({
        "entry": response.entry(),
        "error_code": response.error_code(),
        "result_sets": tables,
        "raw": response
            .meta()
            .raw()
            .and_then(|raw| raw.payloads().first())
            .and_then(|payload| serde_json::from_slice::<Value>(payload).ok()),
    }))
}

fn board_code(code: &str) -> Result<AshareCode> {
    let code = code.trim();
    if code.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidArgument,
            "F10 board code is required",
        ));
    }
    AshareCode::new(F10MarketCode::new(1), code).map(|code| code.with_usage(CodeUse::Board))
}

/// Fetch F10 `board_trading` (`CWServ.skef10_bk_cpbd_jczl`, arg `004`) as JSON.
/// The endpoint has no date parameter and only returns the current window.
pub fn f10_board_trading_value(
    client: &F10Client,
    code: &str,
    options: &OperationOptions,
) -> Result<Value> {
    let query = MarketReportQuery::new(Some(board_code(code)?))
        .with_section(crate::f10::SectionCode::new(
            "market_report",
            "board_trading",
        )?)?
        .with_arg(F10_BOARD_TRADING_ARG)?
        .with_page_size(NonZeroU32::new(200).unwrap_or(NonZeroU32::MIN))?;
    let response = client.market_report(&query, options)?;
    response_to_value(&response)
}

/// Fetch F10 `board_flow` (`CWServ.skef10_bk_zjlx`) as JSON. The default arg
/// is `001_1`; `002_1`/`003_1` switch the reporting convention.
pub fn f10_board_flow_value(
    client: &F10Client,
    code: &str,
    arg: Option<&str>,
    options: &OperationOptions,
) -> Result<Value> {
    let arg = arg
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(F10_BOARD_FLOW_DEFAULT_ARG);
    let query = MarketReportQuery::new(Some(board_code(code)?))
        .with_section(crate::f10::SectionCode::new("market_report", "board_flow")?)?
        .with_arg(arg)?
        .with_page_size(NonZeroU32::new(200).unwrap_or(NonZeroU32::MIN))?;
    let response = client.market_report(&query, options)?;
    response_to_value(&response)
}

fn f10_pace_error(error: PaceError) -> Error {
    let mut mapped =
        Error::new(ErrorKind::Connection, error.to_string()).with_context("pace_error", "true");
    if error.is_cooldown() {
        mapped = mapped.with_context("pace_cooldown", "true");
    }
    if let Some(remaining) = error.remaining_ms() {
        mapped = mapped.with_context("cooldown_remaining_ms", remaining.to_string());
    }
    if error.is_daily_limit() {
        mapped = mapped.with_context("f10_daily_limit", "true");
    }
    mapped
}

fn finish_f10_permit(permit: crate::pacing::PacePermit, result: &Result<Value>) {
    let outcome = match result {
        Ok(_) => PaceOutcome::Success,
        Err(error) => match error.http_status() {
            Some(429 | 403) => PaceOutcome::RateLimited {
                retry_after_ms: error.retry_after_ms(),
            },
            Some(status) if status >= 500 => PaceOutcome::Retryable,
            Some(status) if (400..500).contains(&status) => PaceOutcome::Permanent,
            _ => PaceOutcome::Retryable,
        },
    };
    permit.finish(outcome);
}

/// Fetch `board_trading` under the independent F10 single-sector history
/// limiter (serial, >=300ms, daily cap).
pub fn fetch_f10_board_trading(
    client: &F10Client,
    limiter: &F10HistoryLimiter,
    code: &str,
    options: &OperationOptions,
) -> Result<Value> {
    let permit = limiter.acquire().map_err(f10_pace_error)?;
    let result = f10_board_trading_value(client, code, options);
    finish_f10_permit(permit, &result);
    result
}

/// Fetch `board_flow` under the independent F10 single-sector history limiter.
pub fn fetch_f10_board_flow(
    client: &F10Client,
    limiter: &F10HistoryLimiter,
    code: &str,
    arg: Option<&str>,
    options: &OperationOptions,
) -> Result<Value> {
    let permit = limiter.acquire().map_err(f10_pace_error)?;
    let result = f10_board_flow_value(client, code, arg, options);
    finish_f10_permit(permit, &result);
    result
}

/// Fetch `money_flow.daily` for explicit member stock codes and return the
/// gateway-compatible `{code: [record, ...]}` shape. Callers must pass only an
/// explicit bounded code list (never an implicit whole-market sweep).
pub fn fetch_member_money_flow_payload(
    client: &TdxClient,
    codes: &[String],
    options: &OperationOptions,
) -> Result<Value> {
    if codes.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let mut ids = Vec::with_capacity(codes.len());
    for raw in codes {
        let code = normalize_stock_digits(raw).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidArgument,
                format!("invalid stock code: {raw}"),
            )
        })?;
        let id = code.parse::<crate::SecurityId>().map_err(|_| {
            Error::new(
                ErrorKind::InvalidArgument,
                format!("cannot resolve market for stock code: {raw}"),
            )
        })?;
        ids.push(id);
    }
    let outcome = client.money_flow().daily_many(&ids, options)?;
    let mut blocks = Map::new();
    for item in outcome.items() {
        match item.state() {
            crate::types::batch::BatchItemState::Present(row) => {
                let records = row
                    .records()
                    .iter()
                    .map(|record| {
                        let [super_large, large, medium, small] = record.main_size_net();
                        let [buy_super_large, buy_large, buy_medium, buy_small] =
                            record.main_buy_size_net();
                        json!({
                            "date_raw": record.date_raw(),
                            "date": record.date().map(|date| format!("{date}")),
                            "total_amount": record.total_amount().value().as_f64(),
                            "buckets": record.buckets(),
                            "main_net": record.main_net().value().as_f64(),
                            "main_ratio": record.main_ratio().value().as_f64(),
                            "main_buy_net": record.main_buy_net().value().as_f64(),
                            "main_buy_ratio": record.main_buy_ratio().value().as_f64(),
                            "main_super_large_net": super_large.value().as_f64(),
                            "main_large_net": large.value().as_f64(),
                            "main_medium_net": medium.value().as_f64(),
                            "main_small_net": small.value().as_f64(),
                            "main_buy_super_large_net": buy_super_large.value().as_f64(),
                            "main_buy_large_net": buy_large.value().as_f64(),
                            "main_buy_medium_net": buy_medium.value().as_f64(),
                            "main_buy_small_net": buy_small.value().as_f64(),
                            "raw": record.raw_values(),
                        })
                    })
                    .collect::<Vec<_>>();
                blocks.insert(format!("{}", item.security()), Value::Array(records));
            }
            _ => {
                blocks.insert(format!("{}", item.security()), Value::Array(Vec::new()));
            }
        }
    }
    Ok(Value::Object(blocks))
}

/// Build the `by_code` map for [`super::parse_money_flow_daily`] from explicit
/// sector memberships. Membership rows are `(sector_id, stock_code)` pairs.
pub fn membership_map(pairs: &[(String, String)]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for (sector_id, stock_code) in pairs {
        let Some(code) = normalize_stock_digits(stock_code) else {
            continue;
        };
        let sectors = map.entry(code).or_default();
        if !sectors.contains(sector_id) {
            sectors.push(sector_id.clone());
        }
    }
    map
}

/// Filter explicitly requested flow rows by a trade date (used by em/kph
/// backfill requests). `date` is YYYY-MM-DD; invalid values are ignored.
pub fn filter_by_trade_date(value: &Value, date: Option<&str>) -> Value {
    let Some(date) =
        date.and_then(|value| accept_upstream_trade_date(&Value::String(value.to_owned())))
    else {
        return value.clone();
    };
    let mut filtered = value.clone();
    if let Some(map) = filtered.as_object_mut() {
        if let Some(Value::Array(items)) = map.get_mut("items") {
            items.retain(|item| {
                item.get("trade_date")
                    .and_then(Value::as_str)
                    .is_some_and(|item_date| item_date == date)
            });
        }
    }
    filtered
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::sector::gate::{
        F10HistoryLimiter, F10HistoryPolicy, ManualGateClock, SectorRateGate, SectorRatePolicy,
    };

    fn read_request(stream: &mut std::net::TcpStream) -> String {
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..read]);
            if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..position]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if bytes.len() >= position + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn spawn_tqlex_server(
        body: &'static str,
        requests: Arc<Mutex<Vec<String>>>,
    ) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                requests.lock().unwrap().push(read_request(&mut stream));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        address
    }

    const BOARD_TRADING_BODY: &str = r#"{"ErrorCode":0,"ResultSets":[{"ColName":["N001","N002","N003","N004","N005","N006"],"Content":[["2026-12-23",1373.92,12219684864,5,42,null],["2099-01-01",1,2,3,4,5]]}]}"#;
    const BOARD_FLOW_BODY: &str = r#"{"ErrorCode":0,"ResultSets":[{"ColName":["N001","N002","N003","N004","N005","N006","N007"],"Content":[[20261223,"板块","880472","证券",-983676674,-2253107477,-8645699961],[20261223,"1","600030","中信证券",12345.5,null,null]]}]}"#;

    #[test]
    fn f10_board_trading_value_projects_rows_and_uses_limiter() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let address = spawn_tqlex_server(BOARD_TRADING_BODY, Arc::clone(&requests));
        let client = F10Client::builder()
            .with_base_url(format!("http://{address}/"))
            .with_timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let limiter = F10HistoryLimiter::with_clock(
            F10HistoryPolicy {
                min_interval_ms: 300,
                jitter_percent: 0,
                daily_call_limit: 5,
            },
            clock.clone(),
        );
        let start = clock.current();
        let value =
            fetch_f10_board_trading(&client, &limiter, "880472", &OperationOptions::default())
                .unwrap();
        let second =
            fetch_f10_board_trading(&client, &limiter, "880472", &OperationOptions::default())
                .unwrap();
        assert!(clock.current().duration_since(start) >= Duration::from_millis(300));
        assert_eq!(limiter.diagnostics().calls_today, 2);
        let parsed = crate::sector::parse_f10_board_trading(&value, "tdx:880472");
        assert_eq!(parsed.snapshot_rows.len(), 1);
        assert_eq!(parsed.snapshot_rows[0].trade_date, "2026-12-23");
        assert_eq!(parsed.warnings.len(), 1);
        let parsed_second = crate::sector::parse_f10_board_trading(&second, "tdx:880472");
        assert_eq!(parsed_second.snapshot_rows.len(), 1);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("Entry=CWServ.skef10_bk_cpbd_jczl"));
        assert!(requests[0].contains("880472"));
        client.close().unwrap();
    }

    #[test]
    fn f10_board_flow_uses_shared_pacer_at_http_boundary() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let address = spawn_tqlex_server(BOARD_FLOW_BODY, Arc::clone(&requests));
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let gate = Arc::new(SectorRateGate::with_clock(
            SectorRatePolicy {
                min_interval_ms: 5_000,
                jitter_percent: 0,
                ..SectorRatePolicy::for_test()
            },
            clock.clone(),
        ));
        let client = F10Client::builder()
            .with_base_url(format!("http://{address}/"))
            .with_timeout(Duration::from_secs(2))
            .with_request_pacer(gate.clone())
            .build()
            .unwrap();
        let start = clock.current();
        let first =
            f10_board_flow_value(&client, "880472", None, &OperationOptions::default()).unwrap();
        let second = f10_board_flow_value(
            &client,
            "880472",
            Some("002_1"),
            &OperationOptions::default(),
        )
        .unwrap();
        assert!(clock.current().duration_since(start) >= Duration::from_millis(5_000));
        assert_eq!(gate.diagnostics().requests_started, 2);
        let parsed = crate::sector::parse_f10_board_flow(&first, "tdx:880472", "证券");
        assert_eq!(parsed.catalog_rows.len(), 1);
        assert_eq!(parsed.flow_rows.len(), 2);
        assert_eq!(parsed.flow_rows[0].stock_code, "");
        assert_eq!(parsed.flow_rows[1].stock_code, "600030");
        let _ = second;
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("CWServ.skef10_bk_zjlx"));
        assert!(requests[0].contains("001_1"));
        assert!(requests[1].contains("002_1"));
        client.close().unwrap();
    }

    #[test]
    fn f10_history_daily_limit_blocks_before_http() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let address = spawn_tqlex_server(BOARD_TRADING_BODY, Arc::clone(&requests));
        let client = F10Client::builder()
            .with_base_url(format!("http://{address}/"))
            .with_timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let limiter = F10HistoryLimiter::with_clock(
            F10HistoryPolicy {
                min_interval_ms: 300,
                jitter_percent: 0,
                daily_call_limit: 1,
            },
            clock,
        );
        fetch_f10_board_trading(&client, &limiter, "880472", &OperationOptions::default()).unwrap();
        let error =
            fetch_f10_board_trading(&client, &limiter, "880472", &OperationOptions::default())
                .unwrap_err();
        assert!(error
            .context()
            .iter()
            .any(|(key, value)| key == "f10_daily_limit" && value == "true"));
        assert_eq!(requests.lock().unwrap().len(), 1);
        client.close().unwrap();
    }

    #[test]
    fn membership_map_and_date_filter() {
        let map = membership_map(&[
            ("tdx:880472".to_owned(), "sh600030".to_owned()),
            ("em:BK0475".to_owned(), "600030".to_owned()),
            ("tdx:880472".to_owned(), "600030".to_owned()),
        ]);
        assert_eq!(map.get("600030").map(Vec::len), Some(2));
        let payload = json!({"items": [
            {"trade_date": "2026-12-23", "close": 1.0},
            {"trade_date": "2026-12-22", "close": 2.0}
        ]});
        let filtered = filter_by_trade_date(&payload, Some("2026-12-22"));
        assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["items"][0]["close"], 2.0);
    }
}
