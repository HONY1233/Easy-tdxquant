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

use crate::api_data::{self, PageQuery, PayloadQuery, RangeQuery, TypedQuery};
use crate::clock::{now_epoch, shanghai_date};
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
    limit: Option<i64>,
    offset: Option<i64>,
    format: Option<String>,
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
        match render(&state, name, &query).await {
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
    let zip_ascii = format!("eltdx-export-{date}.zip");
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
                }),
            )
            .await
        }
        "minutes" => {
            api_data::minutes(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv)),
            )
            .await
        }
        "ticks" => {
            api_data::ticks(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv)),
            )
            .await
        }
        "f10" => {
            api_data::f10_list(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv)),
            )
            .await
        }
        "financials" => {
            api_data::financials(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv)),
            )
            .await
        }
        "capital-changes" => {
            api_data::capital_changes(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv)),
            )
            .await
        }
        "financial-reports" => {
            api_data::financial_reports(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(typed(query, code, limit, offset, csv)),
            )
            .await
        }
        "news" => {
            api_data::news(
                State(Arc::clone(state)),
                HeaderMap::new(),
                Query(PageQuery {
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
