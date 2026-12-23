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
use crate::api_stocks::normalize_code;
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
    report_type: Option<String>,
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
        "stock-profile" => ("个股画像", "stock-profile"),
        "stock-financials" => ("个股财务指标", "stock-financials"),
        "stock-valuation" => ("个股估值", "stock-valuation"),
        "stock-statements" => ("个股财务报表", "stock-statements"),
        "stock-share-capital" => ("个股股本结构", "stock-share-capital"),
        "stock-shareholder-counts" => ("个股股东户数", "stock-shareholder-counts"),
        "stock-dividends" => ("个股分红方案", "stock-dividends"),
        "stock-business-composition" => ("个股主营构成", "stock-business-composition"),
        "stock-capital-changes" => ("个股股本变动", "stock-capital-changes"),
        "stock-buybacks" => ("个股股票回购", "stock-buybacks"),
        "stock-restricted-listings" => ("个股限售流通", "stock-restricted-listings"),
        "stock-restricted-details" => ("个股解禁明细", "stock-restricted-details"),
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
        "stock-profile"
        | "stock-financials"
        | "stock-valuation"
        | "stock-statements"
        | "stock-share-capital"
        | "stock-shareholder-counts"
        | "stock-dividends"
        | "stock-business-composition"
        | "stock-capital-changes"
        | "stock-buybacks"
        | "stock-restricted-listings"
        | "stock-restricted-details" => {
            return render_stock_export(state, name, query, range).await;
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

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn csv_number(value: Option<f64>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

/// Stock projection exports are read directly from the normalized tables so
/// missing values stay empty cells rather than becoming zeroes.
async fn render_stock_export(
    state: &Arc<ConsoleState>,
    name: &str,
    query: &ExportQuery,
    range: &DateRange,
) -> Result<String, Response> {
    let raw_code = query
        .code
        .as_deref()
        .ok_or_else(|| ApiError::bad_request("导出个股数据需要 code 参数").into_response())?;
    let code = normalize_code(raw_code)
        .ok_or_else(|| ApiError::bad_request("code 必须是 6 位股票代码").into_response())?;
    let limit = query.limit.unwrap_or(2000).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let from = range.from.clone();
    let to = range.to.clone();
    let report_type = query.report_type.clone();
    if let Some(value) = report_type.as_deref() {
        if !matches!(value, "zcfzb" | "lyb" | "xjllb") {
            return Err(
                ApiError::bad_request("report_type 必须是 zcfzb、lyb 或 xjllb").into_response(),
            );
        }
    }
    let kind = name.to_owned();
    let store = state.store_handle();
    let csv = tokio::task::spawn_blocking(move || -> Result<String, etdx_store::StoreError> {
        let mut out = String::new();
        match kind.as_str() {
            "stock-profile" => {
                out.push_str("code,name,market,industry_code,industry_name,province_code,ipo_date,total_shares,float_shares,shareholders,stock_type,themes_json,source,fetched_at,run_id\n");
                if let Some(row) = store.get_stock_profile(&code)? {
                    let cells = [
                        row.code,
                        row.name.unwrap_or_default(),
                        row.market.unwrap_or_default(),
                        row.industry_code.map(|value| value.to_string()).unwrap_or_default(),
                        row.industry_name.unwrap_or_default(),
                        row.province_code.map(|value| value.to_string()).unwrap_or_default(),
                        row.ipo_date.unwrap_or_default(),
                        csv_number(row.total_shares),
                        csv_number(row.float_shares),
                        row.shareholders.map(|value| value.to_string()).unwrap_or_default(),
                        row.stock_type.unwrap_or_default(),
                        row.themes_json.unwrap_or_default(),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(&cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","));
                    out.push('\n');
                }
            }
            "stock-financials" => {
                out.push_str("code,report_date,period_type,metric_key,value_num,value_text,unit,source,source_field,normalizer_version,fetched_at,run_id\n");
                for row in store.list_stock_financial_metrics(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.period_type,
                        row.metric_key,
                        csv_number(row.value_num),
                        row.value_text.unwrap_or_default(),
                        row.unit.unwrap_or_default(),
                        row.source,
                        row.source_field.unwrap_or_default(),
                        row.normalizer_version,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(&cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","));
                    out.push('\n');
                }
            }
            "stock-valuation" => {
                out.push_str("code,as_of_date,pe_ttm,pe_percentile,pb_mrq,pb_percentile,pcf_ttm,ps_ttm,peg,float_market_cap,total_market_cap,source,fetched_at,run_id\n");
                for row in store.list_stock_valuation_snapshots(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.as_of_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.as_of_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.as_of_date,
                        csv_number(row.pe_ttm),
                        csv_number(row.pe_percentile),
                        csv_number(row.pb_mrq),
                        csv_number(row.pb_percentile),
                        csv_number(row.pcf_ttm),
                        csv_number(row.ps_ttm),
                        csv_number(row.peg),
                        csv_number(row.float_market_cap),
                        csv_number(row.total_market_cap),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(&cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","));
                    out.push('\n');
                }
            }
            "stock-statements" => {
                out.push_str("code,report_date,report_type,industry_template,field_key,field_label,field_note,value_num,value_text,unit,source,normalizer_version,fetched_at,run_id\n");
                for row in store.list_stock_financial_statements(
                    &code,
                    report_type.as_deref(),
                    limit,
                    offset,
                )? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.report_type,
                        row.industry_template.to_string(),
                        row.field_key,
                        row.field_label.unwrap_or_default(),
                        row.field_note.unwrap_or_default(),
                        csv_number(row.value_num),
                        row.value_text.unwrap_or_default(),
                        row.unit.unwrap_or_default(),
                        row.source,
                        row.normalizer_version,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-share-capital" => {
                out.push_str("code,as_of_date,total_shares,circulating_shares,restricted_shares,a_shares,unrestricted_circulating,circulating_total,source,fetched_at,run_id\n");
                for row in store.list_stock_share_capital(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.as_of_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.as_of_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.as_of_date,
                        csv_number(row.total_shares),
                        csv_number(row.circulating_shares),
                        csv_number(row.restricted_shares),
                        csv_number(row.a_shares),
                        csv_number(row.unrestricted_circulating),
                        csv_number(row.circulating_total),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-shareholder-counts" => {
                out.push_str("code,report_date,shareholder_count,avg_shares,shareholders_change_pct,avg_shares_change_pct,avg_market_value_wan,shareholders_change,source,fetched_at,run_id\n");
                for row in store.list_stock_shareholder_counts(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        csv_number(row.shareholder_count),
                        csv_number(row.avg_shares),
                        csv_number(row.shareholders_change_pct),
                        csv_number(row.avg_shares_change_pct),
                        csv_number(row.avg_market_value_wan),
                        csv_number(row.shareholders_change),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-dividends" => {
                out.push_str("code,report_date,board_date,plan_text,eps,roe_weighted,record_date,ex_dividend_date,progress,progress_code,payout_ratio,distribution_target,source,fetched_at,run_id\n");
                for row in store.list_stock_dividends(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.board_date,
                        row.plan_text.unwrap_or_default(),
                        csv_number(row.eps),
                        csv_number(row.roe_weighted),
                        row.record_date.unwrap_or_default(),
                        row.ex_dividend_date.unwrap_or_default(),
                        row.progress.unwrap_or_default(),
                        row.progress_code.unwrap_or_default(),
                        csv_number(row.payout_ratio),
                        row.distribution_target.unwrap_or_default(),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-business-composition" => {
                out.push_str("code,report_date,category,sequence,item_name,revenue,revenue_share_pct,cost,cost_share_pct,gross_profit,profit_share_pct,gross_margin_pct,source,fetched_at,run_id\n");
                for row in store.list_stock_business_compositions(&code, None, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.category,
                        row.sequence,
                        row.item_name,
                        csv_number(row.revenue),
                        csv_number(row.revenue_share_pct),
                        csv_number(row.cost),
                        csv_number(row.cost_share_pct),
                        csv_number(row.gross_profit),
                        csv_number(row.profit_share_pct),
                        csv_number(row.gross_margin_pct),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-capital-changes" => {
                out.push_str("code,change_date,total_shares_after,total_shares_before,change_shares,change_pct,reason_code,source,fetched_at,run_id\n");
                for row in store.list_stock_capital_changes(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.change_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.change_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.change_date,
                        csv_number(row.total_shares_after),
                        csv_number(row.total_shares_before),
                        csv_number(row.change_shares),
                        csv_number(row.change_pct),
                        row.reason_code,
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-buybacks" => {
                out.push_str("code,latest_announcement_date,first_announcement_date,progress,repurchased_shares,repurchased_share_pct,avg_price,planned_amount_cap,start_date,end_date,purpose,latest_close_price,source,fetched_at,run_id\n");
                for row in store.list_stock_buybacks(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.latest_announcement_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.latest_announcement_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.latest_announcement_date,
                        row.first_announcement_date,
                        row.progress.unwrap_or_default(),
                        csv_number(row.repurchased_shares),
                        csv_number(row.repurchased_share_pct),
                        csv_number(row.avg_price),
                        csv_number(row.planned_amount_cap),
                        row.start_date.unwrap_or_default(),
                        row.end_date.unwrap_or_default(),
                        row.purpose.unwrap_or_default(),
                        csv_number(row.latest_close_price),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-restricted-listings" => {
                out.push_str("code,unlock_date,announcement_date,start_date,unlock_shares,unlock_shares_wan,unlock_market_value_wan,query_date,status,share_source,price,source,fetched_at,run_id\n");
                for row in store.list_stock_restricted_listings(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.unlock_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.unlock_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.unlock_date,
                        row.announcement_date.unwrap_or_default(),
                        row.start_date.unwrap_or_default(),
                        csv_number(row.unlock_shares),
                        csv_number(row.unlock_shares_wan),
                        csv_number(row.unlock_market_value_wan),
                        row.query_date.unwrap_or_default(),
                        row.status.unwrap_or_default(),
                        row.share_source,
                        csv_number(row.price),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-restricted-details" => {
                out.push_str("code,unlock_date,shareholder_name,unlock_quantity,announcement_date,reason,query_date,source,fetched_at,run_id\n");
                for row in store.list_stock_restricted_details(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.unlock_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.unlock_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.unlock_date,
                        row.shareholder_name,
                        csv_number(row.unlock_quantity),
                        row.announcement_date.unwrap_or_default(),
                        row.reason.unwrap_or_default(),
                        row.query_date.unwrap_or_default(),
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells
                            .iter()
                            .map(|cell| csv_cell(cell))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                    out.push('\n');
                }
            }
            _ => {}
        }
        Ok(out)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()).into_response())?
    .map_err(|error| ApiError::internal(error.to_string()).into_response())?;
    Ok(csv)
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
    #![allow(clippy::unwrap_used, clippy::expect_used)]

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
            "stock-profile",
            "stock-financials",
            "stock-valuation",
            "stock-statements",
            "stock-share-capital",
            "stock-shareholder-counts",
            "stock-dividends",
            "stock-business-composition",
            "stock-capital-changes",
            "stock-buybacks",
            "stock-restricted-listings",
            "stock-restricted-details",
        ] {
            let pair = label(name);
            assert!(pair.is_some(), "{name} is missing a label");
        }
        assert!(label("nope").is_none());
    }

    #[tokio::test]
    async fn stock_projection_exports_validate_code_and_keep_missing_cells_empty() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use etdx_store::{
            StockBuybackRow, StockCapitalChangeRow, StockFinancialStatementRow, StockProfileRow,
            StockRestrictedDetailRow, StockRestrictedListingRow, StockShareCapitalRow, Store,
        };
        use serde_json::Value;
        use tower::ServiceExt;

        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .upsert_stock_profile(&StockProfileRow {
                code: "sz000001".to_owned(),
                name: Some("平安银行".to_owned()),
                market: Some("sz".to_owned()),
                industry_code: None,
                industry_name: None,
                province_code: None,
                ipo_date: Some("1991-04-03".to_owned()),
                total_shares: None,
                float_shares: None,
                shareholders: None,
                stock_type: None,
                themes_json: None,
                source: "f10.stock_info".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_share_capital(&StockShareCapitalRow {
                code: "sz000001".to_owned(),
                as_of_date: "2026-06-30".to_owned(),
                total_shares: Some(80_088_000.0),
                circulating_shares: Some(80_088_000.0),
                restricted_shares: None,
                a_shares: Some(80_088_000.0),
                unrestricted_circulating: Some(80_088_000.0),
                circulating_total: Some(80_088_000.0),
                source: "f10.capital_structure:structure".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_capital_change(&StockCapitalChangeRow {
                code: "sz000001".to_owned(),
                change_date: "2026-03-31".to_owned(),
                total_shares_after: Some(500_000_000.0),
                total_shares_before: Some(480_000_000.0),
                change_shares: Some(20_000_000.0),
                change_pct: Some(4.1667),
                reason_code: "1".to_owned(),
                source: "f10.capital_structure:changes".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_buyback(&StockBuybackRow {
                code: "sz000001".to_owned(),
                latest_announcement_date: "2025-10-10".to_owned(),
                first_announcement_date: "2024-10-09".to_owned(),
                progress: Some("回购完成".to_owned()),
                repurchased_shares: Some(1_332_623.0),
                repurchased_share_pct: Some(1.6639),
                avg_price: Some(37.52),
                planned_amount_cap: Some(50_000_000.0),
                start_date: Some("2024-10-07".to_owned()),
                end_date: Some("2025-10-06".to_owned()),
                purpose: Some("员工持股计划".to_owned()),
                latest_close_price: Some(42.73),
                source: "f10.capital_structure:buyback".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_restricted_listing(&StockRestrictedListingRow {
                code: "sz000001".to_owned(),
                unlock_date: "2023-06-12".to_owned(),
                announcement_date: Some("2023-06-05".to_owned()),
                start_date: Some("2020-06-12".to_owned()),
                unlock_shares: Some(5680.0),
                unlock_shares_wan: Some(28.77),
                unlock_market_value_wan: Some(1695.668),
                query_date: Some("2026-10-13".to_owned()),
                status: Some("实施".to_owned()),
                share_source: "首发、公开增发网下配售股份".to_owned(),
                price: Some(39.1),
                source: "f10.capital_structure:restricted".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_restricted_detail(&StockRestrictedDetailRow {
                code: "sz000001".to_owned(),
                unlock_date: "2026-06-30".to_owned(),
                shareholder_name: "股东A".to_owned(),
                unlock_quantity: Some(123_456.0),
                announcement_date: Some("2026-01-01".to_owned()),
                reason: Some("首发限售".to_owned()),
                query_date: Some("2026-06-30".to_owned()),
                source: "f10.capital_structure:restricted_detail".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_financial_statement(&StockFinancialStatementRow {
                code: "sz000001".to_owned(),
                report_date: "2026-03-31".to_owned(),
                report_type: "zcfzb".to_owned(),
                industry_template: 0,
                field_key: "T039".to_owned(),
                field_label: Some("资产总计".to_owned()),
                field_note: None,
                value_num: Some(56_061_255_922.07),
                value_text: None,
                unit: None,
                source: "f10.finance_report".to_owned(),
                normalizer_version: "stock-normalizer-v1".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        let state = crate::server::test_console_state(store);

        let request = Request::builder()
            .uri("/api/export/stock-profile?code=000001")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let csv = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(csv.contains("sz000001"), "{csv}");
        assert!(csv.contains("平安银行"), "{csv}");
        assert!(csv.contains("1991-04-03"), "{csv}");
        // stock_type/themes/run_id are missing and must stay empty cells, not zeroes.
        assert!(!csv.contains(",A股,"));
        assert!(csv.lines().count() == 2, "{csv}");

        let request = Request::builder()
            .uri("/api/export/stock-financials")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let error: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(error["error"]["code"], "invalid_request");

        let request = Request::builder()
            .uri("/api/export/stock-statements?code=000001&report_type=zcfzb")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let csv = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(csv.contains("资产总计"), "{csv}");
        assert!(csv.contains("56061255922.07"), "{csv}");
        assert!(csv.contains(",T039,"), "{csv}");

        let request = Request::builder()
            .uri("/api/export/stock-share-capital?code=000001")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let csv = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(csv.contains("2026-06-30"), "{csv}");
        assert!(csv.contains("80088000"), "{csv}");

        for (uri, expected) in [
            (
                "/api/export/stock-capital-changes?code=000001",
                "2026-03-31,500000000,480000000,20000000,4.1667,1",
            ),
            (
                "/api/export/stock-buybacks?code=000001",
                "2025-10-10,2024-10-09,回购完成,1332623",
            ),
            (
                "/api/export/stock-restricted-listings?code=000001",
                "2023-06-12,2023-06-05,2020-06-12,5680,28.77,1695.668",
            ),
            (
                "/api/export/stock-restricted-details?code=000001",
                "2026-06-30,股东A,123456,2026-01-01,首发限售",
            ),
        ] {
            let request = Request::builder()
                .uri(uri)
                .header("host", "127.0.0.1:8787")
                .body(Body::empty())
                .unwrap();
            let response = crate::server::router(state.clone())
                .oneshot(request)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let csv = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(csv.contains(expected), "{uri}: {csv}");
        }

        let request = Request::builder()
            .uri("/api/export/stock-statements?code=000001&report_type=bad")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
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
