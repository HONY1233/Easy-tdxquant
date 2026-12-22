//! Unified export entry point.
//!
//! One URL per dataset instead of one per data endpoint, with a Chinese
//! filename and an optional ZIP bundle. The CSV body itself is produced by the
//! data handlers (`api_data`): calling them directly keeps the export columns
//! identical to what `/api/data/...?format=csv` returns, so the two surfaces
//! cannot drift.
//!
//! Example: `/api/export/klines?code=sh600519`, `/api/export/klines,quotes?format=zip`.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::api_data::{self, DateRange, NewsQuery, PayloadQuery, RangeQuery, TypedQuery};
use crate::clock::{civil_from_days, days_from_civil, now_epoch, shanghai_date};
use crate::server::{ApiError, ConsoleState};

/// Above this the export is refused rather than buffered in memory.
const MAX_EXPORT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ExportQuery {
    code: Option<String>,
    period: Option<String>,
    trade_date: Option<String>,
    report_date: Option<String>,
    entry: Option<String>,
    dataset: Option<String>,
    source: Option<String>,
    scope_key: Option<String>,
    category: Option<String>,
    cls_category: Option<String>,
    keyword: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    format: Option<String>,
}

/// 导出日期统一按 `YYYY-MM-DD` 比较；SQLite 里的业务日期也采用这一格式。
/// 空字符串等同于未传，方便页面始终拼接 `from=&to=`。
pub(crate) fn date_range(from: Option<&str>, to: Option<&str>) -> Result<DateRange, ApiError> {
    let normalize = |value: Option<&str>, name: &str| -> Result<Option<String>, ApiError> {
        let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        if !valid_date(value) {
            return Err(
                ApiError::bad_request(format!("{name} 必须是有效的 YYYY-MM-DD 日期"))
                    .with_hint("请选择日期，例如 2026-12-01；也可以留空表示不限制。"),
            );
        }
        Ok(Some(value.to_owned()))
    };
    let from = normalize(from, "from")?;
    let to = normalize(to, "to")?;
    if let (Some(from), Some(to)) = (&from, &to) {
        if from > to {
            return Err(ApiError::bad_request("开始日期不能晚于结束日期")
                .with_hint("请把开始日期调到结束日期之前，或清空其中一个日期。"));
        }
    }
    Ok(DateRange { from, to })
}

fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| index != 4 && index != 7 && !byte.is_ascii_digit())
    {
        return false;
    }
    let Ok(year) = value[0..4].parse::<i64>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = value[8..10].parse::<u32>() else {
        return false;
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    let days = days_from_civil(year, month, day);
    civil_from_days(days) == (year, month, day)
}

/// `(中文名, ASCII 名)` for the filename. Names follow the console's page
/// wording rather than the internal dataset keys.
fn label(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "payloads" => ("原始数据", "payloads"),
        "klines" => ("日K线", "klines"),
        "quotes" => ("行情快照", "quotes"),
        "minutes" => ("分时数据", "minutes"),
        "ticks" => ("逐笔成交", "ticks"),
        "f10" => ("F10资料", "f10"),
        "financials" => ("财务指标", "financials"),
        "capital-changes" => ("股本变动", "capital-changes"),
        "financial-reports" => ("财报", "financial-reports"),
        "news" => ("新闻", "news"),
        _ => return None,
    })
}

pub(crate) async fn export(
    State(state): State<Arc<ConsoleState>>,
    Path(dataset): Path<String>,
    Query(query): Query<ExportQuery>,
) -> Response {
    // A download is still CSV data leaving the machine; the CSV switch has to
    // cover it even though the request URL has no `format=csv`.
    if !state.egress().csv() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let range = match date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let names: Vec<String> = dataset
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    if names.is_empty() {
        return ApiError::bad_request("dataset 不能为空").into_response();
    }

    let mut rendered: Vec<(&'static str, String)> = Vec::with_capacity(names.len());
    for name in &names {
        let Some((chinese, _ascii)) = label(name) else {
            return ApiError::bad_request(format!("未知的数据集 {name}")).into_response();
        };
        match render(&state, name, &query, &range).await {
            Ok(csv) => rendered.push((chinese, csv)),
            Err(response) => return response,
        }
    }

    let date = shanghai_date(now_epoch());
    let wants_zip = query.format.as_deref() == Some("zip") || rendered.len() > 1;
    if !wants_zip {
        let (chinese, csv) = rendered.remove(0);
        let ascii_name = format!(
            "{}-{date}.csv",
            label(&names[0]).map_or("export", |pair| pair.1)
        );
        let chinese_name = format!("{chinese}-{date}.csv");
        return file_response(
            "text/csv; charset=utf-8",
            &ascii_name,
            &chinese_name,
            csv.into_bytes(),
        );
    }

    let zip_name = format!("数据导出-{date}.zip");
    let zip_ascii = format!("etdx-export-{date}.zip");
    match build_zip(rendered, date).await {
        Ok(bytes) => file_response("application/zip", &zip_ascii, &zip_name, bytes),
        Err(message) => ApiError::internal(message).into_response(),
    }
}

/// Runs one data handler in CSV mode and returns its body.
async fn render(
    state: &Arc<ConsoleState>,
    name: &str,
    query: &ExportQuery,
    range: &DateRange,
) -> Result<String, Response> {
    let csv = Some("csv".to_owned());
    let code = query.code.clone();
    let limit = query.limit;
    let offset = query.offset;
    let response = match name {
        "payloads" => {
            api_data::payloads(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(PayloadQuery {
                    dataset: None,
                    code,
                    limit,
                    offset,
                    format: csv,
                    range: range.clone(),
                }),
            )
            .await
        }
        "klines" => {
            api_data::klines(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(RangeQuery {
                    code,
                    period: query.period.clone(),
                    limit,
                    offset,
                    format: csv,
                    range: range.clone(),
                }),
            )
            .await
        }
        "quotes" => {
            api_data::quotes(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(RangeQuery {
                    code,
                    period: None,
                    limit,
                    offset,
                    format: csv,
                    range: range.clone(),
                }),
            )
            .await
        }
        "minutes" => {
            api_data::minutes(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv, range)),
            )
            .await
        }
        "ticks" => {
            api_data::ticks(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv, range)),
            )
            .await
        }
        "f10" => {
            api_data::f10_list(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv, range)),
            )
            .await
        }
        "financials" => {
            api_data::financials(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv, range)),
            )
            .await
        }
        "capital-changes" => {
            api_data::capital_changes(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv, range)),
            )
            .await
        }
        "financial-reports" => {
            api_data::financial_reports(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv, range)),
            )
            .await
        }
        "news" => {
            api_data::news(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(NewsQuery {
                    dataset: query.dataset.clone(),
                    source: query.source.clone(),
                    scope_key: query.scope_key.clone(),
                    category: query.category.clone(),
                    cls_category: query.cls_category.clone(),
                    keyword: query.keyword.clone(),
                    from: range.from.clone(),
                    to: range.to.clone(),
                    limit,
                    offset,
                    format: csv,
                }),
            )
            .await
        }
        _ => return Err(ApiError::bad_request(format!("未知的数据集 {name}")).into_response()),
    };
    if response.status() != StatusCode::OK {
        return Err(response);
    }
    let bytes = axum::body::to_bytes(response.into_body(), MAX_EXPORT_BYTES)
        .await
        .map_err(|error| ApiError::internal(error.to_string()).into_response())?;
    String::from_utf8(bytes.to_vec())
        .map_err(|error| ApiError::internal(error.to_string()).into_response())
}

fn typed(
    query: &ExportQuery,
    code: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    format: Option<String>,
    range: &DateRange,
) -> TypedQuery {
    TypedQuery {
        code,
        trade_date: query.trade_date.clone(),
        report_date: query.report_date.clone(),
        entry: query.entry.clone(),
        section: None,
        limit,
        offset,
        format,
        range: range.clone(),
    }
}

async fn build_zip(files: Vec<(&'static str, String)>, date: String) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (chinese, csv) in files {
            let name = format!("{chinese}-{date}.csv");
            writer
                .start_file(name, options)
                .map_err(|error| error.to_string())?;
            use std::io::Write;
            writer
                .write_all(csv.as_bytes())
                .map_err(|error| error.to_string())?;
        }
        let cursor = writer.finish().map_err(|error| error.to_string())?;
        Ok(cursor.into_inner())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn file_response(
    content_type: &'static str,
    ascii_name: &str,
    chinese_name: &str,
    body: Vec<u8>,
) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    // RFC 5987: `filename` keeps old clients working, `filename*` carries the
    // Chinese name unharmed.
    let disposition = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        ascii_name.replace('"', ""),
        percent_encode(chinese_name)
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_dataset_has_a_chinese_and_ascii_name() {
        for name in [
            "payloads",
            "klines",
            "quotes",
            "minutes",
            "ticks",
            "f10",
            "financials",
            "capital-changes",
            "financial-reports",
            "news",
        ] {
            let pair = label(name);
            assert!(pair.is_some(), "{name} is missing a label");
        }
        assert!(label("nope").is_none());
    }

    #[test]
    fn filenames_are_percent_encoded_for_the_header() {
        assert_eq!(
            percent_encode("日K线-2026-12-03.csv"),
            "%E6%97%A5K%E7%BA%BF-2026-12-03.csv"
        );
        assert_eq!(percent_encode("plain.csv"), "plain.csv");
    }
}
