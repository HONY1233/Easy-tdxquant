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
    sector_id: Option<String>,
    scope: Option<String>,
    report_type: Option<String>,
    section: Option<String>,
    query_key: Option<String>,
    kind: Option<String>,
    detail_type: Option<String>,
    record_id: Option<String>,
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
        "stock-shareholder-controllers" => ("个股控股股东", "stock-shareholder-controllers"),
        "stock-top-shareholders" => ("个股十大股东", "stock-top-shareholders"),
        "stock-shareholder-changes" => ("个股重要股东变动", "stock-shareholder-changes"),
        "stock-shareholder-change-plans" => ("个股增减持计划", "stock-shareholder-change-plans"),
        "stock-institutions" => ("个股机构持股汇总", "stock-institutions"),
        "stock-institution-types" => ("个股机构持股分类", "stock-institution-types"),
        "stock-shareholder-rankings" => ("个股同行业股东排名", "stock-shareholder-rankings"),
        "stock-top-circulating-snapshots" => {
            ("个股十大流通股东快照", "stock-top-circulating-snapshots")
        }
        "stock-bond-holders" => ("个股十大债券持有人", "stock-bond-holders"),
        "stock-overall-ratings" => ("个股综合评分", "stock-overall-ratings"),
        "stock-profit-forecasts" => ("个股盈利预测", "stock-profit-forecasts"),
        "stock-profit-forecast-actuals" => ("个股盈利预测实际值", "stock-profit-forecast-actuals"),
        "stock-finance-diagnoses" => ("个股财务诊断", "stock-finance-diagnoses"),
        "stock-violations" => ("个股违规处理", "stock-violations"),
        "stock-guarantees" => ("个股担保明细", "stock-guarantees"),
        "stock-northbound-holdings" => ("个股沪深股通持仓", "stock-northbound-holdings"),
        "stock-allotment-dates" => ("个股增发获配日期", "stock-allotment-dates"),
        "stock-allotment-details" => ("个股增发获配明细", "stock-allotment-details"),
        "stock-index-changes" => ("个股指数调入调出", "stock-index-changes"),
        "stock-f10-raw-rows" => ("个股F10原始行", "stock-f10-raw-rows"),
        "stock-research-reports" => ("个股研报", "stock-research-reports"),
        "stock-supervision-measures" => ("个股监管措施", "stock-supervision-measures"),
        "stock-finance-reviews" => ("个股财报点评", "stock-finance-reviews"),
        "stock-news-cache" => ("个股新闻公告路演缓存", "stock-news-cache"),
        "stock-detail-bodies" => ("F10详情正文", "stock-detail-bodies"),
        "sector-catalog" | "sectors" => ("板块目录", "sector-catalog"),
        "sector-members" => ("板块成员", "sector-members"),
        "sector-snapshots" => ("板块快照", "sector-snapshots"),
        "sector-flows" => ("板块资金流", "sector-flows"),
        "sector-watchlist" => ("板块观察列表", "sector-watchlist"),
        "sector-aliases" => ("板块别名", "sector-aliases"),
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
        | "stock-restricted-details"
        | "stock-shareholder-controllers"
        | "stock-top-shareholders"
        | "stock-shareholder-changes"
        | "stock-shareholder-change-plans"
        | "stock-institutions"
        | "stock-institution-types"
        | "stock-shareholder-rankings"
        | "stock-top-circulating-snapshots"
        | "stock-bond-holders"
        | "stock-overall-ratings"
        | "stock-profit-forecasts"
        | "stock-profit-forecast-actuals"
        | "stock-finance-diagnoses"
        | "stock-violations"
        | "stock-guarantees"
        | "stock-northbound-holdings"
        | "stock-allotment-dates"
        | "stock-allotment-details"
        | "stock-index-changes"
        | "stock-f10-raw-rows"
        | "stock-research-reports"
        | "stock-supervision-measures"
        | "stock-finance-reviews"
        | "stock-news-cache" => {
            return render_stock_export(state, name, query, range).await;
        }
        "stock-detail-bodies" => {
            return render_stock_detail_export(state, query, range).await;
        }
        "sector-catalog" | "sectors" | "sector-members" | "sector-snapshots" | "sector-flows"
        | "sector-watchlist" | "sector-aliases" => {
            return render_sector_export(state, name, query, range).await;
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

/// Detail bodies are keyed by `detail_type` + `record_id`, not by a stock code.
async fn render_stock_detail_export(
    state: &Arc<ConsoleState>,
    query: &ExportQuery,
    range: &DateRange,
) -> Result<String, Response> {
    let limit = query.limit.unwrap_or(2000).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0).max(0);
    let detail_type = query
        .detail_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let record_id = query
        .record_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let from = range.from.clone();
    let to = range.to.clone();
    let store = state.store_handle();
    let csv = tokio::task::spawn_blocking(move || -> Result<String, etdx_store::StoreError> {
        let mut out = String::new();
        out.push_str(
            "detail_type,record_id,title,content,content_hash,query_key,source,fetched_at,run_id\n",
        );
        for row in store.list_stock_detail_bodies(
            detail_type.as_deref(),
            record_id.as_deref(),
            limit,
            offset,
        )? {
            let day = row.fetched_at.get(..10).unwrap_or("");
            if from.as_deref().is_some_and(|from| day < from)
                || to.as_deref().is_some_and(|to| day > to)
            {
                continue;
            }
            let cells = [
                row.detail_type,
                row.record_id,
                row.title.unwrap_or_default(),
                row.content.unwrap_or_default(),
                row.content_hash.unwrap_or_default(),
                row.query_key,
                row.source,
                row.fetched_at,
                row.run_id
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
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
        Ok(out)
    })
    .await;
    match csv {
        Ok(Ok(body)) => Ok(body),
        Ok(Err(error)) => Err(ApiError::internal(error.to_string()).into_response()),
        Err(error) => Err(ApiError::internal(error.to_string()).into_response()),
    }
}

/// Sector Center exports read the normalized sector tables directly. Missing
/// numeric values stay empty cells instead of becoming zeroes, and `extra_json`
/// is emitted verbatim.
async fn render_sector_export(
    state: &Arc<ConsoleState>,
    name: &str,
    query: &ExportQuery,
    range: &DateRange,
) -> Result<String, Response> {
    let limit = usize::try_from(query.limit.unwrap_or(2000).clamp(1, 2000)).unwrap_or(2000);
    let offset = usize::try_from(query.offset.unwrap_or(0).max(0)).unwrap_or(usize::MAX);
    let kind = if name == "sectors" {
        "sector-catalog".to_owned()
    } else {
        name.to_owned()
    };
    let sector_id = match query
        .sector_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => {
            if !crate::api_sectors::valid_sector_id(raw) {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_sector_id",
                    format!("invalid sector_id: {raw}"),
                )
                .into_response());
            }
            Some(raw.to_owned())
        }
        None => None,
    };
    let scope = match query
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("sector")
    {
        "sector" => etdx_store::SectorFlowScope::Sector,
        "member" => etdx_store::SectorFlowScope::Member,
        other => {
            return Err(ApiError::bad_request(format!(
                "scope must be sector or member (got {other})"
            ))
            .into_response());
        }
    };
    let stock_code = query
        .code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let filter_source = query
        .source
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let from = range.from.clone();
    let to = range.to.clone();
    let store = state.store_handle();
    let csv = tokio::task::spawn_blocking(move || -> Result<String, etdx_store::StoreError> {
        let mut out = String::new();
        let push_row = |out: &mut String, cells: &[String]| {
            out.push_str(
                &cells
                    .iter()
                    .map(|cell| csv_cell(cell))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            out.push('\n');
        };
        let catalog = store.list_sector_catalog(&etdx_store::SectorCatalogFilter {
            limit: 2000,
            offset: 0,
            ..etdx_store::SectorCatalogFilter::default()
        })?;
        match kind.as_str() {
            "sector-catalog" => {
                out.push_str("sector_id,namespace,sector_code,sector_name,category,level,parent_id,member_count,fetched_at,run_id\n");
                let (rows, _) = store.list_sector_catalog(&etdx_store::SectorCatalogFilter {
                    limit: i64::try_from(limit).unwrap_or(2000),
                    offset: i64::try_from(offset).unwrap_or(0),
                    ..etdx_store::SectorCatalogFilter::default()
                })?;
                for row in rows {
                    if sector_id
                        .as_deref()
                        .is_some_and(|wanted| row.sector_id != wanted)
                    {
                        continue;
                    }
                    push_row(
                        &mut out,
                        &[
                            row.sector_id,
                            row.source,
                            row.sector_code,
                            row.sector_name,
                            row.category,
                            row.level.map(|value| value.to_string()).unwrap_or_default(),
                            row.parent_id.unwrap_or_default(),
                            row.member_count
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                            row.fetched_at,
                            row.run_id
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                        ],
                    );
                }
            }
            "sector-members" => {
                out.push_str("sector_id,stock_code,stock_name,exchange,weight,in_date,source,fetched_at,run_id\n");
                let mut remaining = offset.saturating_add(limit);
                let mut seen = 0_usize;
                let sector_ids: Vec<String> = match &sector_id {
                    Some(id) => vec![id.clone()],
                    None => catalog.0.iter().map(|row| row.sector_id.clone()).collect(),
                };
                let mut rows = Vec::new();
                if remaining > 0 {
                    for id in sector_ids {
                        let (mut members, _) =
                            store.list_sector_members(&id, None, 2000, 0)?;
                        rows.append(&mut members);
                        if rows.len() >= 2000 {
                            break;
                        }
                    }
                }
                for row in rows {
                    if stock_code
                        .as_deref()
                        .is_some_and(|wanted| row.stock_code != wanted)
                    {
                        continue;
                    }
                    if filter_source
                        .as_deref()
                        .is_some_and(|wanted| row.source != wanted)
                    {
                        continue;
                    }
                    if seen < offset {
                        seen += 1;
                        continue;
                    }
                    seen += 1;
                    push_row(
                        &mut out,
                        &[
                            row.sector_id,
                            row.stock_code,
                            row.stock_name.unwrap_or_default(),
                            row.exchange.unwrap_or_default(),
                            csv_number(row.weight),
                            row.in_date.unwrap_or_default(),
                            row.source,
                            row.fetched_at,
                            row.run_id
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                        ],
                    );
                    remaining = remaining.saturating_sub(1);
                    if remaining == 0 {
                        break;
                    }
                }
            }
            "sector-snapshots" => {
                out.push_str("sector_id,trade_date,source,index_value,change_pct,change_pct_unit,turnover_amount,amount_unit,turnover_rate,amplitude,up_count,down_count,member_count,lead_stock_code,lead_stock_name,lead_stock_change_pct,fetched_at,run_id\n");
                let sector_ids: Vec<String> = match &sector_id {
                    Some(id) => vec![id.clone()],
                    None => catalog.0.iter().map(|row| row.sector_id.clone()).collect(),
                };
                let mut rows = Vec::new();
                for id in sector_ids {
                    let mut found = store.list_sector_snapshots(
                        &id,
                        from.as_deref(),
                        to.as_deref(),
                        2000,
                    )?;
                    rows.append(&mut found);
                    if rows.len() >= 2000 {
                        break;
                    }
                }
                let mut seen = 0_usize;
                let mut emitted = 0_usize;
                for row in rows {
                    if filter_source
                        .as_deref()
                        .is_some_and(|wanted| row.source != wanted)
                    {
                        continue;
                    }
                    if seen < offset {
                        seen += 1;
                        continue;
                    }
                    seen += 1;
                    push_row(
                        &mut out,
                        &[
                            row.sector_id,
                            row.trade_date,
                            row.source,
                            csv_number(row.index_value),
                            csv_number(row.change_pct),
                            row.change_pct_unit,
                            csv_number(row.turnover_amount),
                            row.amount_unit,
                            csv_number(row.turnover_rate),
                            csv_number(row.amplitude),
                            row.up_count.map(|value| value.to_string()).unwrap_or_default(),
                            row.down_count
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                            row.member_count
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                            row.lead_stock_code.unwrap_or_default(),
                            row.lead_stock_name.unwrap_or_default(),
                            csv_number(row.lead_stock_change_pct),
                            row.fetched_at,
                            row.run_id
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                        ],
                    );
                    emitted += 1;
                    if emitted >= limit {
                        break;
                    }
                }
            }
            "sector-flows" => {
                out.push_str("sector_id,trade_date,source,stock_code,main_net,main_net_ratio,super_large_net,large_net,medium_net,small_net,main_buy_net,amount_unit,ratio_unit,extra_json,fetched_at,run_id\n");
                let sector_ids: Vec<String> = match &sector_id {
                    Some(id) => vec![id.clone()],
                    None => catalog.0.iter().map(|row| row.sector_id.clone()).collect(),
                };
                let mut rows = Vec::new();
                for id in sector_ids {
                    let mut found = store.list_sector_flows(
                        &id,
                        scope,
                        from.as_deref(),
                        to.as_deref(),
                        2000,
                    )?;
                    rows.append(&mut found);
                    if rows.len() >= 2000 {
                        break;
                    }
                }
                let mut seen = 0_usize;
                let mut emitted = 0_usize;
                for row in rows {
                    if filter_source
                        .as_deref()
                        .is_some_and(|wanted| row.source != wanted)
                    {
                        continue;
                    }
                    if stock_code
                        .as_deref()
                        .is_some_and(|wanted| row.stock_code != wanted)
                    {
                        continue;
                    }
                    if seen < offset {
                        seen += 1;
                        continue;
                    }
                    seen += 1;
                    push_row(
                        &mut out,
                        &[
                            row.sector_id,
                            row.trade_date,
                            row.source,
                            row.stock_code,
                            csv_number(row.main_net),
                            csv_number(row.main_net_ratio),
                            csv_number(row.super_large_net),
                            csv_number(row.large_net),
                            csv_number(row.medium_net),
                            csv_number(row.small_net),
                            csv_number(row.main_buy_net),
                            row.amount_unit,
                            row.ratio_unit,
                            row.extra_json.unwrap_or_default(),
                            row.fetched_at,
                            row.run_id
                                .map(|value| value.to_string())
                                .unwrap_or_default(),
                        ],
                    );
                    emitted += 1;
                    if emitted >= limit {
                        break;
                    }
                }
            }
            "sector-watchlist" => {
                out.push_str("sector_id,note,created_at,updated_at\n");
                for row in store.list_sector_watch()? {
                    if sector_id
                        .as_deref()
                        .is_some_and(|wanted| row.sector_id != wanted)
                    {
                        continue;
                    }
                    push_row(
                        &mut out,
                        &[
                            row.sector_id,
                            row.note.unwrap_or_default(),
                            row.created_at,
                            row.updated_at,
                        ],
                    );
                }
            }
            "sector-aliases" => {
                out.push_str("alias_key,alias,sector_id,note,created_at,updated_at\n");
                for row in store.list_all_sector_aliases()? {
                    if sector_id
                        .as_deref()
                        .is_some_and(|wanted| row.sector_id != wanted)
                    {
                        continue;
                    }
                    push_row(
                        &mut out,
                        &[
                            row.alias_key,
                            row.alias,
                            row.sector_id,
                            row.note.unwrap_or_default(),
                            row.created_at,
                            row.updated_at,
                        ],
                    );
                }
            }
            _ => {}
        }
        Ok(out)
    })
    .await;
    match csv {
        Ok(Ok(body)) => Ok(body),
        Ok(Err(error)) => Err(ApiError::internal(error.to_string()).into_response()),
        Err(error) => Err(ApiError::internal(error.to_string()).into_response()),
    }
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
    let from_year = from
        .as_deref()
        .map(|value| value[..value.len().min(4)].to_owned());
    let to_year = to
        .as_deref()
        .map(|value| value[..value.len().min(4)].to_owned());
    let report_type = query.report_type.clone();
    if let Some(value) = report_type.as_deref() {
        if !matches!(value, "zcfzb" | "lyb" | "xjllb") {
            return Err(
                ApiError::bad_request("report_type 必须是 zcfzb、lyb 或 xjllb").into_response(),
            );
        }
    }
    let filter_entry = query.entry.clone();
    let filter_section = query.section.clone();
    let filter_query_key = query.query_key.clone();
    let filter_kind = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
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
            "stock-shareholder-controllers" => {
                out.push_str("code,report_date,controlling_shareholder,actual_controller,ultimate_controller,controlling_share_pct,controlling_total_pct,controlling_shares,control_chain,control_chain_detail,controller_summary,company_full_name,source,fetched_at,run_id\n");
                for row in store.list_stock_controllers(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.controlling_shareholder.unwrap_or_default(),
                        row.actual_controller.unwrap_or_default(),
                        row.ultimate_controller.unwrap_or_default(),
                        csv_number(row.controlling_share_pct),
                        csv_number(row.controlling_total_pct),
                        csv_number(row.controlling_shares),
                        row.control_chain.unwrap_or_default(),
                        row.control_chain_detail.unwrap_or_default(),
                        row.controller_summary.unwrap_or_default(),
                        row.company_full_name.unwrap_or_default(),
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
            "stock-top-shareholders" => {
                out.push_str("code,report_date,shareholder_name,rank,shares,holding_pct,share_nature,shareholder_type,source,fetched_at,run_id\n");
                for row in store.list_stock_top_shareholders(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.shareholder_name,
                        row.rank,
                        csv_number(row.shares),
                        csv_number(row.holding_pct),
                        row.share_nature.unwrap_or_default(),
                        row.shareholder_type.unwrap_or_default(),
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
            "stock-shareholder-changes" => {
                out.push_str("code,start_date,end_date,shareholder_name,avg_price,change_shares,shares_after,change_method,identity,source,fetched_at,run_id\n");
                for row in store.list_stock_shareholder_changes(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.start_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.start_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.start_date,
                        row.end_date,
                        row.shareholder_name,
                        csv_number(row.avg_price),
                        csv_number(row.change_shares),
                        csv_number(row.shares_after),
                        row.change_method,
                        row.identity.unwrap_or_default(),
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
            "stock-shareholder-change-plans" => {
                out.push_str("code,latest_announcement_date,shareholder_name,detail_record_id,direction,shareholder_identity,planned_max_shares,planned_max_pct,planned_max_amount,start_date,end_date,progress,source,fetched_at,run_id\n");
                for row in store.list_stock_shareholder_change_plans(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.latest_announcement_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.latest_announcement_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.latest_announcement_date,
                        row.shareholder_name,
                        row.detail_record_id,
                        row.direction.unwrap_or_default(),
                        row.shareholder_identity.unwrap_or_default(),
                        csv_number(row.planned_max_shares),
                        csv_number(row.planned_max_pct),
                        csv_number(row.planned_max_amount),
                        row.start_date.unwrap_or_default(),
                        row.end_date.unwrap_or_default(),
                        row.progress.unwrap_or_default(),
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
            "stock-institutions" => {
                out.push_str("code,report_date,institution_count,total_shares,change_shares,market_value,holding_pct,market_value_pct,avg_shares,source,fetched_at,run_id\n");
                for row in store.list_stock_institutions(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        csv_number(row.institution_count),
                        csv_number(row.total_shares),
                        csv_number(row.change_shares),
                        csv_number(row.market_value),
                        csv_number(row.holding_pct),
                        csv_number(row.market_value_pct),
                        csv_number(row.avg_shares),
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
            "stock-institution-types" => {
                out.push_str("code,report_date,institution_type,shares,holding_pct,change_value,change_text,source,fetched_at,run_id\n");
                for row in store.list_stock_institution_types(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        row.institution_type,
                        csv_number(row.shares),
                        csv_number(row.holding_pct),
                        csv_number(row.change_value),
                        row.change_text.unwrap_or_default(),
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
            "stock-profit-forecasts" => {
                out.push_str("code,base_year,alignment_flag,eps_year1,eps_year2,eps_year3,net_profit_year1,net_profit_year2,net_profit_year3,revenue_year1,revenue_year2,revenue_year3,institution_count,source,fetched_at,run_id\n");
                for row in store.list_stock_profit_forecasts(&code, limit, offset)? {
                    if from_year.as_deref().is_some_and(|from| row.base_year.as_str() < from)
                        || to_year.as_deref().is_some_and(|to| row.base_year.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.base_year,
                        row.alignment_flag.map(|value| value.to_string()).unwrap_or_default(),
                        csv_number(row.eps_year1),
                        csv_number(row.eps_year2),
                        csv_number(row.eps_year3),
                        csv_number(row.net_profit_year1),
                        csv_number(row.net_profit_year2),
                        csv_number(row.net_profit_year3),
                        csv_number(row.revenue_year1),
                        csv_number(row.revenue_year2),
                        csv_number(row.revenue_year3),
                        row.institution_count.map(|value| value.to_string()).unwrap_or_default(),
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
            "stock-profit-forecast-actuals" => {
                out.push_str("code,year,eps_actual,net_profit_actual,source,fetched_at,run_id\n");
                for row in store.list_stock_profit_forecast_actuals(&code, limit, offset)? {
                    if from_year.as_deref().is_some_and(|from| row.year.as_str() < from)
                        || to_year.as_deref().is_some_and(|to| row.year.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.year,
                        csv_number(row.eps_actual),
                        csv_number(row.net_profit_actual),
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
            "stock-finance-diagnoses" => {
                out.push_str("code,section,report_date,stock_name,benchmark,rank,rank_change,grade_code,score,percentile,z_value,source,fetched_at,run_id\n");
                for row in store.list_stock_finance_diagnoses(&code, limit, offset)? {
                    if from.as_deref().is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.section,
                        row.report_date,
                        row.stock_name.unwrap_or_default(),
                        row.benchmark.unwrap_or_default(),
                        row.rank.map(|value| value.to_string()).unwrap_or_default(),
                        row.rank_change.map(|value| value.to_string()).unwrap_or_default(),
                        row.grade_code.unwrap_or_default(),
                        csv_number(row.score),
                        csv_number(row.percentile),
                        csv_number(row.z_value),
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
            "stock-violations" => {
                out.push_str("code,row_key,detail_id,filing_date,progress,penalty_decision,penalty_published_date,case_type,extension,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_violations(&code, limit, offset)? {
                    if row
                        .filing_date
                        .as_deref()
                        .is_some_and(|date| {
                            from.as_deref().is_some_and(|from| date < from)
                                || to.as_deref().is_some_and(|to| date > to)
                        })
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.row_key,
                        row.detail_id.unwrap_or_default(),
                        row.filing_date.unwrap_or_default(),
                        row.progress.unwrap_or_default(),
                        row.penalty_decision.unwrap_or_default(),
                        row.penalty_published_date.unwrap_or_default(),
                        row.case_type.unwrap_or_default(),
                        row.extension.unwrap_or_default(),
                        row.query_key,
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
            "stock-guarantees" => {
                out.push_str("code,row_key,report_date,guarantor,guaranteed_party,amount,currency,guarantee_type,completed_text,related_party_text,actual_date,term,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_guarantees(&code, limit, offset)? {
                    if row
                        .report_date
                        .as_deref()
                        .is_some_and(|date| {
                            from.as_deref().is_some_and(|from| date < from)
                                || to.as_deref().is_some_and(|to| date > to)
                        })
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.row_key,
                        row.report_date.unwrap_or_default(),
                        row.guarantor.unwrap_or_default(),
                        row.guaranteed_party.unwrap_or_default(),
                        csv_number(row.amount),
                        row.currency.unwrap_or_default(),
                        row.guarantee_type.unwrap_or_default(),
                        row.completed_text.unwrap_or_default(),
                        row.related_party_text.unwrap_or_default(),
                        row.actual_date.unwrap_or_default(),
                        row.term.unwrap_or_default(),
                        row.query_key,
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
            "stock-northbound-holdings" => {
                out.push_str("code,metric_date,holding_pct,holding_shares,change_shares,change_pct,close_price,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_northbound_holdings(&code, limit, offset)? {
                    if from
                        .as_deref()
                        .is_some_and(|from| row.metric_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.metric_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.metric_date,
                        csv_number(row.holding_pct),
                        csv_number(row.holding_shares),
                        csv_number(row.change_shares),
                        csv_number(row.change_pct),
                        csv_number(row.close_price),
                        row.query_key,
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
            "stock-allotment-dates" => {
                out.push_str("code,allotment_date,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_allotment_dates(&code, limit, offset)? {
                    if from
                        .as_deref()
                        .is_some_and(|from| row.allotment_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.allotment_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.allotment_date,
                        row.query_key,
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
            "stock-allotment-details" => {
                out.push_str("code,allotment_date,row_key,institution_name,shareholder_id,detail_param,detail_flag,allotted_shares,subscribed_shares,allotted_amount,lockup_months,institution_type,unlock_date,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_allotment_details(&code, limit, offset)? {
                    if from
                        .as_deref()
                        .is_some_and(|from| row.allotment_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.allotment_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.allotment_date,
                        row.row_key,
                        row.institution_name.unwrap_or_default(),
                        row.shareholder_id.unwrap_or_default(),
                        row.detail_param.unwrap_or_default(),
                        row.detail_flag.unwrap_or_default(),
                        csv_number(row.allotted_shares),
                        csv_number(row.subscribed_shares),
                        csv_number(row.allotted_amount),
                        row.lockup_months
                            .map(|value| value.to_string())
                            .unwrap_or_default(),
                        row.institution_type.unwrap_or_default(),
                        row.unlock_date.unwrap_or_default(),
                        row.query_key,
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
            "stock-research-reports" => {
                out.push_str("code,row_key,detail_id,title,rating,analyst,report_date,server_flag,attachment,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_research_reports(&code, limit, offset)? {
                    if row.report_date.as_deref().is_some_and(|date| {
                        from.as_deref().is_some_and(|from| date < from)
                            || to.as_deref().is_some_and(|to| date > to)
                    }) {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.row_key,
                        row.detail_id.unwrap_or_default(),
                        row.title.unwrap_or_default(),
                        row.rating.unwrap_or_default(),
                        row.analyst.unwrap_or_default(),
                        row.report_date.unwrap_or_default(),
                        row.server_flag.unwrap_or_default(),
                        row.attachment.unwrap_or_default(),
                        row.query_key,
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-supervision-measures" => {
                out.push_str("code,row_key,publish_date,target,measure,content,link,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_supervision_measures(&code, limit, offset)? {
                    if row.publish_date.as_deref().is_some_and(|date| {
                        from.as_deref().is_some_and(|from| date < from)
                            || to.as_deref().is_some_and(|to| date > to)
                    }) {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.row_key,
                        row.publish_date.unwrap_or_default(),
                        row.target.unwrap_or_default(),
                        row.measure.unwrap_or_default(),
                        row.content.unwrap_or_default(),
                        row.link.unwrap_or_default(),
                        row.query_key,
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-finance-reviews" => {
                out.push_str("code,row_key,detail_id,title,institution,review_date,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_finance_reviews(&code, limit, offset)? {
                    if row.review_date.as_deref().is_some_and(|date| {
                        from.as_deref().is_some_and(|from| date < from)
                            || to.as_deref().is_some_and(|to| date > to)
                    }) {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.row_key,
                        row.detail_id.unwrap_or_default(),
                        row.title.unwrap_or_default(),
                        row.institution.unwrap_or_default(),
                        row.review_date.unwrap_or_default(),
                        row.query_key,
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-news-cache" => {
                out.push_str("code,kind,row_key,rec_id,title,issue_date,redistime,tableid,typecode,typename,url,source_name,relatecolumn,roadshow_type,start_date,start_time,end_time,summary,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_news_cache(
                    &code,
                    filter_kind.as_deref(),
                    from.as_deref(),
                    to.as_deref(),
                    limit,
                    offset,
                )? {
                    let cells = [
                        row.code,
                        row.kind,
                        row.row_key,
                        row.rec_id.unwrap_or_default(),
                        row.title.unwrap_or_default(),
                        row.issue_date.unwrap_or_default(),
                        row.redistime.unwrap_or_default(),
                        row.tableid.unwrap_or_default(),
                        row.typecode.unwrap_or_default(),
                        row.typename.unwrap_or_default(),
                        row.url.unwrap_or_default(),
                        row.source_name.unwrap_or_default(),
                        row.relatecolumn.unwrap_or_default(),
                        row.roadshow_type.unwrap_or_default(),
                        row.start_date.unwrap_or_default(),
                        row.start_time.unwrap_or_default(),
                        row.end_time.unwrap_or_default(),
                        row.summary.unwrap_or_default(),
                        row.query_key,
                        row.source,
                        row.fetched_at,
                        row.run_id.map(|value| value.to_string()).unwrap_or_default(),
                    ];
                    out.push_str(
                        &cells.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(","),
                    );
                    out.push('\n');
                }
            }
            "stock-index-changes" => {
                out.push_str("code,row_key,announce_date,direction,index_name,announce_day_pct,adjust_date,adjust_day_pct,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_index_changes(&code, limit, offset)? {
                    if row
                        .adjust_date
                        .as_deref()
                        .is_some_and(|date| {
                            from.as_deref().is_some_and(|from| date < from)
                                || to.as_deref().is_some_and(|to| date > to)
                        })
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.row_key,
                        row.announce_date.unwrap_or_default(),
                        row.direction.unwrap_or_default(),
                        row.index_name.unwrap_or_default(),
                        csv_number(row.announce_day_pct),
                        row.adjust_date.unwrap_or_default(),
                        csv_number(row.adjust_day_pct),
                        row.query_key,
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
            "stock-shareholder-rankings" => {
                out.push_str("code,peer_code,peer_name,market,shareholder_count,change_pct,row_order,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_shareholder_rankings(&code, limit, offset)? {
                    let cells = [
                        row.code,
                        row.peer_code,
                        row.peer_name.unwrap_or_default(),
                        row.market.unwrap_or_default(),
                        row.shareholder_count
                            .map(|value| value.to_string())
                            .unwrap_or_default(),
                        csv_number(row.change_pct),
                        row.row_order.to_string(),
                        row.query_key,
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
            "stock-top-circulating-snapshots" => {
                out.push_str("code,report_date,total_shares,circulating_shares,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_top_circulating_snapshots(&code, limit, offset)? {
                    if from
                        .as_deref()
                        .is_some_and(|from| row.report_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.report_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.report_date,
                        csv_number(row.total_shares),
                        csv_number(row.circulating_shares),
                        row.query_key,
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
            "stock-bond-holders" => {
                out.push_str("code,row_key,bond_code,bond_name,holding_count,holding_pct,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_bond_holders(&code, limit, offset)? {
                    let cells = [
                        row.code,
                        row.row_key,
                        row.bond_code.unwrap_or_default(),
                        row.bond_name.unwrap_or_default(),
                        csv_number(row.holding_count),
                        csv_number(row.holding_pct),
                        row.query_key,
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
            "stock-overall-ratings" => {
                out.push_str("code,as_of_date,total_score,industry_rank,industry_total,market_rank,market_total,beat_market_pct,capital_score,fundamental_score,news_score,theme_score,industry_name,stock_name,query_key,source,fetched_at,run_id\n");
                for row in store.list_stock_overall_ratings(&code, limit, offset)? {
                    if from
                        .as_deref()
                        .is_some_and(|from| row.as_of_date.as_str() < from)
                        || to.as_deref().is_some_and(|to| row.as_of_date.as_str() > to)
                    {
                        continue;
                    }
                    let cells = [
                        row.code,
                        row.as_of_date,
                        csv_number(row.total_score),
                        row.industry_rank
                            .map(|value| value.to_string())
                            .unwrap_or_default(),
                        row.industry_total
                            .map(|value| value.to_string())
                            .unwrap_or_default(),
                        row.market_rank
                            .map(|value| value.to_string())
                            .unwrap_or_default(),
                        row.market_total
                            .map(|value| value.to_string())
                            .unwrap_or_default(),
                        csv_number(row.beat_market_pct),
                        csv_number(row.capital_score),
                        csv_number(row.fundamental_score),
                        csv_number(row.news_score),
                        csv_number(row.theme_score),
                        row.industry_name.unwrap_or_default(),
                        row.stock_name.unwrap_or_default(),
                        row.query_key,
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
            "stock-f10-raw-rows" => {
                out.push_str("code,entry,section,query_key,result_set,row_ordinal,row_key,columns_json,row_cells_json,row_json,source,fetched_at,run_id\n");
                for row in store.list_stock_f10_raw_rows(
                    &code,
                    filter_entry.as_deref(),
                    filter_section.as_deref(),
                    filter_query_key.as_deref(),
                    limit,
                    offset,
                )? {
                    let cells = [
                        row.code,
                        row.entry,
                        row.section,
                        row.query_key,
                        row.result_set.to_string(),
                        row.row_ordinal.to_string(),
                        row.row_key,
                        row.columns_json,
                        row.row_cells_json.unwrap_or_default(),
                        row.row_json,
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
            "stock-shareholder-controllers",
            "stock-top-shareholders",
            "stock-shareholder-changes",
            "stock-shareholder-change-plans",
            "stock-institutions",
            "stock-institution-types",
            "stock-profit-forecasts",
            "stock-profit-forecast-actuals",
            "stock-finance-diagnoses",
            "stock-violations",
            "stock-guarantees",
            "stock-northbound-holdings",
            "stock-allotment-dates",
            "stock-allotment-details",
            "stock-index-changes",
            "stock-f10-raw-rows",
            "stock-research-reports",
            "stock-supervision-measures",
            "stock-finance-reviews",
            "stock-news-cache",
            "stock-detail-bodies",
            "sectors",
            "sector-catalog",
            "sector-members",
            "sector-snapshots",
            "sector-flows",
            "sector-watchlist",
            "sector-aliases",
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
            StockAllotmentDateRow, StockAllotmentDetailRow, StockBondHolderRow, StockBuybackRow,
            StockCapitalChangeRow, StockControllerRow, StockF10RawRow, StockFinanceDiagnosisRow,
            StockFinancialStatementRow, StockGuaranteeRow, StockIndexChangeRow,
            StockInstitutionRow, StockInstitutionTypeRow, StockNorthboundHoldingRow,
            StockOverallRatingRow, StockProfileRow, StockProfitForecastActualRow,
            StockProfitForecastRow, StockRestrictedDetailRow, StockRestrictedListingRow,
            StockShareCapitalRow, StockShareholderChangePlanRow, StockShareholderChangeRow,
            StockShareholderRankingRow, StockTopCirculatingSnapshotRow, StockTopShareholderRow,
            StockViolationRow, Store,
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
            .upsert_stock_controller(&StockControllerRow {
                code: "sz000001".to_owned(),
                report_date: "2025-12-31".to_owned(),
                controlling_shareholder: Some("股东甲".to_owned()),
                actual_controller: Some("股东甲".to_owned()),
                ultimate_controller: Some("股东甲".to_owned()),
                controlling_share_pct: Some(17.61),
                controlling_total_pct: Some(17.61),
                controlling_shares: Some(112_146.0),
                control_chain: Some("控制链A".to_owned()),
                control_chain_detail: Some("控制链B".to_owned()),
                controller_summary: Some("股东甲(17.61%)".to_owned()),
                company_full_name: Some("示例股份有限公司".to_owned()),
                source: "f10.shareholders:controller".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_top_shareholder(&StockTopShareholderRow {
                code: "sz000001".to_owned(),
                report_date: "2026-06-30".to_owned(),
                shareholder_name: "股东甲".to_owned(),
                rank: "1".to_owned(),
                shares: Some(112_146.0),
                holding_pct: Some(17.61),
                share_nature: Some("流通A股".to_owned()),
                shareholder_type: Some("境内非国有法人".to_owned()),
                source: "f10.shareholders:top".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_shareholder_change(&StockShareholderChangeRow {
                code: "sz000001".to_owned(),
                start_date: "2026-01-01".to_owned(),
                end_date: "2026-03-31".to_owned(),
                shareholder_name: "股东乙".to_owned(),
                avg_price: Some(12.5),
                change_shares: Some(200_000.0),
                shares_after: Some(1_200_000.0),
                change_method: "集中竞价".to_owned(),
                identity: Some("董事".to_owned()),
                source: "f10.shareholders:changes".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_shareholder_change_plan(&StockShareholderChangePlanRow {
                code: "sz000001".to_owned(),
                latest_announcement_date: "2026-03-13".to_owned(),
                shareholder_name: "股东乙".to_owned(),
                detail_record_id: "1078327".to_owned(),
                direction: Some("减持".to_owned()),
                shareholder_identity: Some("董事".to_owned()),
                planned_max_shares: Some(220_937.0),
                planned_max_pct: Some(0.0305),
                planned_max_amount: Some(3_000_000.0),
                start_date: Some("2026-04-07".to_owned()),
                end_date: Some("2026-07-06".to_owned()),
                progress: Some("进行中".to_owned()),
                source: "f10.shareholders:plan".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_institution(&StockInstitutionRow {
                code: "sz000001".to_owned(),
                report_date: "2026-06-30".to_owned(),
                institution_count: Some(42.0),
                total_shares: Some(12_345_678.0),
                change_shares: Some(234_567.0),
                market_value: Some(987_654_321.0),
                holding_pct: Some(15.25),
                market_value_pct: Some(14.75),
                avg_shares: Some(293_944.7),
                source: "f10.shareholders:institutions".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_institution_type(&StockInstitutionTypeRow {
                code: "sz000001".to_owned(),
                report_date: "2026-06-30".to_owned(),
                institution_type: "基金".to_owned(),
                shares: Some(8_000_000.0),
                holding_pct: Some(9.88),
                change_value: Some(120_000.0),
                change_text: Some("增持".to_owned()),
                source: "f10.shareholders:institution_types".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_profit_forecast(&StockProfitForecastRow {
                code: "sz000001".to_owned(),
                base_year: "2026".to_owned(),
                alignment_flag: Some(0),
                eps_year1: Some(1.183),
                eps_year2: Some(1.513),
                eps_year3: Some(2.0),
                net_profit_year1: Some(85_636.75),
                net_profit_year2: Some(109_685.5),
                net_profit_year3: Some(145_129.25),
                revenue_year1: Some(16_179_042.5),
                revenue_year2: Some(18_074_898.75),
                revenue_year3: Some(20_479_405.0),
                institution_count: Some(18),
                source: "f10.profit_forecast:ylyctj".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_profit_forecast_actual(&StockProfitForecastActualRow {
                code: "sz000001".to_owned(),
                year: "2025".to_owned(),
                eps_actual: Some(1.05),
                net_profit_actual: Some(70_000.0),
                source: "f10.profit_forecast:actuals".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_finance_diagnosis(&StockFinanceDiagnosisRow {
                code: "sz000001".to_owned(),
                section: "yynl".to_owned(),
                report_date: "2025-12-31".to_owned(),
                stock_name: Some("神州数码".to_owned()),
                benchmark: Some("软件服务".to_owned()),
                rank: Some(12),
                rank_change: Some(3),
                grade_code: Some("A".to_owned()),
                score: Some(78.0),
                percentile: Some(85.5),
                z_value: None,
                source: "f10.finance_diagnosis:yynl".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_finance_diagnosis(&StockFinanceDiagnosisRow {
                code: "sz000001".to_owned(),
                section: "zzyj".to_owned(),
                report_date: "2025-12-31".to_owned(),
                stock_name: None,
                benchmark: None,
                rank: None,
                rank_change: None,
                grade_code: None,
                score: None,
                percentile: None,
                z_value: Some(2.35),
                source: "f10.finance_diagnosis:zzyj".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
            })
            .unwrap();
        store
            .upsert_stock_violation(&StockViolationRow {
                code: "sz000001".to_owned(),
                row_key: "rec_id:1002115".to_owned(),
                detail_id: Some("1002115".to_owned()),
                filing_date: Some("2025-07-03".to_owned()),
                progress: Some("案情进展".to_owned()),
                penalty_decision: Some("处罚决定".to_owned()),
                penalty_published_date: Some("2025-07-10".to_owned()),
                case_type: Some("立案类型".to_owned()),
                extension: None,
                query_key: "q1:aa".to_owned(),
                source: "f10.governance:wgcl".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_guarantee(&StockGuaranteeRow {
                code: "sz000001".to_owned(),
                row_key: "rs0:r0".to_owned(),
                report_date: Some("2025-12-31".to_owned()),
                guarantor: Some("担保方".to_owned()),
                guaranteed_party: Some("被担保方".to_owned()),
                amount: Some(1234.5),
                currency: Some("人民币".to_owned()),
                guarantee_type: Some("连带责任".to_owned()),
                completed_text: Some("否".to_owned()),
                related_party_text: Some("是".to_owned()),
                actual_date: Some("2025-06-01".to_owned()),
                term: Some("3年".to_owned()),
                query_key: "q1:bb".to_owned(),
                source: "f10.governance:dbmx".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_northbound_holding(&StockNorthboundHoldingRow {
                code: "sz000001".to_owned(),
                metric_date: "2026-03-31".to_owned(),
                holding_pct: Some(0.63),
                holding_shares: Some(4_604_186.0),
                change_shares: Some(-1_960_712.0),
                change_pct: Some(-29.8666),
                close_price: Some(33.37),
                query_key: "q1:cc".to_owned(),
                source: "f10.northbound_holding:bszj".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_allotment_date(&StockAllotmentDateRow {
                code: "sz000001".to_owned(),
                allotment_date: "2016-03-01".to_owned(),
                query_key: "q1:dd".to_owned(),
                source: "f10.allotment_details:zfpg_bgq".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_allotment_detail(&StockAllotmentDetailRow {
                code: "sz000001".to_owned(),
                allotment_date: "2016-03-01".to_owned(),
                row_key: "id:7".to_owned(),
                institution_name: Some("获配机构".to_owned()),
                shareholder_id: Some("股东ID".to_owned()),
                detail_param: Some("详情参数".to_owned()),
                detail_flag: Some("7".to_owned()),
                allotted_shares: Some(1_000_000.0),
                subscribed_shares: Some(1_200_000.0),
                allotted_amount: Some(12_345_678.0),
                lockup_months: Some(6),
                institution_type: Some("机构类型".to_owned()),
                unlock_date: Some("2016-09-01".to_owned()),
                query_key: "q1:ee".to_owned(),
                source: "f10.allotment_details:zfpg".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_index_change(&StockIndexChangeRow {
                code: "sz000001".to_owned(),
                row_key: "rs0:r0".to_owned(),
                announce_date: Some("2026-05-01".to_owned()),
                direction: Some("调入".to_owned()),
                index_name: Some("沪深300".to_owned()),
                announce_day_pct: Some(1.2),
                adjust_date: Some("2026-06-15".to_owned()),
                adjust_day_pct: Some(-0.5),
                query_key: "q1:ff".to_owned(),
                source: "f10.company_profile:9".to_owned(),
                fetched_at: "2026-12-23T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_shareholder_ranking(&StockShareholderRankingRow {
                code: "sz000001".to_owned(),
                peer_code: "sz000001".to_owned(),
                peer_name: Some("平安银行".to_owned()),
                market: Some("0".to_owned()),
                shareholder_count: Some(5450),
                change_pct: Some(-9.1),
                row_order: 0,
                query_key: "q1:rk".to_owned(),
                source: "f10.shareholders:ranking".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_top_circulating_snapshot(&StockTopCirculatingSnapshotRow {
                code: "sz000001".to_owned(),
                report_date: "2026-06-30".to_owned(),
                total_shares: Some(80_088_000.0),
                circulating_shares: Some(60_000_000.0),
                query_key: "q1:lt".to_owned(),
                source: "f10.shareholders:top_circulating".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_bond_holder(&StockBondHolderRow {
                code: "sz000001".to_owned(),
                row_key: "rec_id:88".to_owned(),
                bond_code: Some("123001".to_owned()),
                bond_name: Some("转债".to_owned()),
                holding_count: Some(1000.0),
                holding_pct: Some(2.5),
                query_key: "q1:bd".to_owned(),
                source: "f10.shareholders:bonds".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_overall_rating(&StockOverallRatingRow {
                code: "sz000001".to_owned(),
                as_of_date: "2026-05-28".to_owned(),
                total_score: Some(3.26),
                industry_rank: Some(2),
                industry_total: Some(40),
                market_rank: Some(714),
                market_total: Some(5523),
                beat_market_pct: Some(87.09),
                capital_score: Some(1.0),
                fundamental_score: Some(2.9),
                news_score: Some(4.5),
                theme_score: Some(5.0),
                industry_name: Some("行业名".to_owned()),
                stock_name: Some("股票名".to_owned()),
                query_key: "q1:pf".to_owned(),
                source: "f10.stock_score:pf".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_f10_raw_row(&StockF10RawRow {
                code: "sz000001".to_owned(),
                entry: "CWServ.tdxf10_gg_zbyz".to_owned(),
                section: "gqzr".to_owned(),
                query_key: "q1:gqzr".to_owned(),
                result_set: 0,
                row_ordinal: 0,
                row_key: "r:abc".to_owned(),
                columns_json: r#"["T001"]"#.to_owned(),
                row_cells_json: None,
                row_json: r#"{"T001":"原值"}"#.to_owned(),
                source: "f10.governance:gqzr".to_owned(),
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
            (
                "/api/export/stock-shareholder-controllers?code=000001",
                "2025-12-31,股东甲,股东甲,股东甲,17.61,17.61,112146",
            ),
            (
                "/api/export/stock-top-shareholders?code=000001",
                "2026-06-30,股东甲,1,112146,17.61,流通A股,境内非国有法人",
            ),
            (
                "/api/export/stock-shareholder-changes?code=000001",
                "2026-01-01,2026-03-31,股东乙,12.5,200000,1200000,集中竞价,董事",
            ),
            (
                "/api/export/stock-shareholder-change-plans?code=000001",
                "2026-03-13,股东乙,1078327,减持,董事,220937,0.0305,3000000,2026-04-07,2026-07-06,进行中",
            ),
            (
                "/api/export/stock-institutions?code=000001",
                "2026-06-30,42,12345678,234567,987654321,15.25,14.75,293944.7",
            ),
            (
                "/api/export/stock-institution-types?code=000001",
                "2026-06-30,基金,8000000,9.88,120000,增持",
            ),
            (
                "/api/export/stock-profit-forecasts?code=000001",
                "2026,0,1.183,1.513,2,85636.75,109685.5,145129.25,16179042.5,18074898.75,20479405,18",
            ),
            (
                "/api/export/stock-profit-forecast-actuals?code=000001",
                "2025,1.05,70000",
            ),
            (
                "/api/export/stock-finance-diagnoses?code=000001",
                "yynl,2025-12-31,神州数码,软件服务,12,3,A,78,85.5",
            ),
            (
                "/api/export/stock-violations?code=000001",
                "rec_id:1002115,1002115,2025-07-03,案情进展,处罚决定,2025-07-10,立案类型",
            ),
            (
                "/api/export/stock-guarantees?code=000001",
                "rs0:r0,2025-12-31,担保方,被担保方,1234.5,人民币,连带责任,否,是,2025-06-01,3年",
            ),
            (
                "/api/export/stock-northbound-holdings?code=000001",
                "2026-03-31,0.63,4604186,-1960712,-29.8666,33.37",
            ),
            (
                "/api/export/stock-allotment-dates?code=000001",
                "2016-03-01,q1:dd",
            ),
            (
                "/api/export/stock-allotment-details?code=000001",
                "2016-03-01,id:7,获配机构,股东ID,详情参数,7,1000000,1200000,12345678,6,机构类型,2016-09-01",
            ),
            (
                "/api/export/stock-index-changes?code=000001",
                "rs0:r0,2026-05-01,调入,沪深300,1.2,2026-06-15,-0.5",
            ),
            (
                "/api/export/stock-shareholder-rankings?code=000001",
                "000001,平安银行,0,5450,-9.1,0,q1:rk",
            ),
            (
                "/api/export/stock-top-circulating-snapshots?code=000001",
                "2026-06-30,80088000,60000000,q1:lt",
            ),
            (
                "/api/export/stock-bond-holders?code=000001",
                "rec_id:88,123001,转债,1000,2.5,q1:bd",
            ),
            (
                "/api/export/stock-overall-ratings?code=000001",
                "2026-05-28,3.26,2,40,714,5523,87.09,1,2.9,4.5,5,行业名,股票名,q1:pf",
            ),
            (
                "/api/export/stock-f10-raw-rows?code=000001&entry=CWServ.tdxf10_gg_zbyz&section=gqzr",
                r#""[""T001""]",,"{""T001"":""原值""}""#,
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

    #[tokio::test]
    async fn company_news_cache_and_detail_exports_keep_missing_cells_empty() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        use etdx_store::{
            StockDetailBodyRow, StockFinanceReviewRow, StockNewsCacheRow, StockResearchReportRow,
            StockSupervisionMeasureRow, Store,
        };

        let store = Arc::new(Store::open_in_memory().unwrap());
        let code = "sz000001";
        store
            .upsert_stock_research_report(&StockResearchReportRow {
                code: code.to_owned(),
                row_key: "T011:1629068".to_owned(),
                detail_id: Some("1629068".to_owned()),
                title: Some("研报标题".to_owned()),
                rating: None,
                analyst: Some("研究员".to_owned()),
                report_date: Some("2026-05-05".to_owned()),
                server_flag: None,
                attachment: Some("ybdz-1".to_owned()),
                query_key: "q1:r".to_owned(),
                source: "f10.company_news:gsyj".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_supervision_measure(&StockSupervisionMeasureRow {
                code: code.to_owned(),
                row_key: "rs0:r0".to_owned(),
                publish_date: Some("2026-05-01".to_owned()),
                target: Some("对象".to_owned()),
                measure: None,
                content: None,
                link: Some("https://example.test/letter".to_owned()),
                query_key: "q1:s".to_owned(),
                source: "f10.company_news:jgcs".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_finance_review(&StockFinanceReviewRow {
                code: code.to_owned(),
                row_key: "rec_id:9001".to_owned(),
                detail_id: Some("9001".to_owned()),
                title: Some("点评标题".to_owned()),
                institution: Some("机构".to_owned()),
                review_date: Some("2026-05-05".to_owned()),
                query_key: "q1:f".to_owned(),
                source: "f10.company_news:finance_review".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_news_cache(&StockNewsCacheRow {
                code: code.to_owned(),
                kind: "gg".to_owned(),
                row_key: "rec_id:1225329064".to_owned(),
                rec_id: Some("1225329064".to_owned()),
                title: Some("公告标题".to_owned()),
                issue_date: Some("2026-05-26 00:00:00".to_owned()),
                redistime: None,
                tableid: Some("tb_gg_abg".to_owned()),
                typecode: None,
                typename: None,
                url: Some("http://example.test/a.pdf".to_owned()),
                source_name: Some("交易所".to_owned()),
                relatecolumn: None,
                roadshow_type: None,
                start_date: None,
                start_time: None,
                end_time: None,
                summary: None,
                query_key: "q1:gg".to_owned(),
                source: "f10.cache_list:gg".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        store
            .upsert_stock_detail_body(&StockDetailBodyRow {
                detail_type: "cwfx".to_owned(),
                record_id: "9001".to_owned(),
                title: Some("点评正文".to_owned()),
                content: Some("全文内容".to_owned()),
                content_hash: None,
                query_key: "q1:d".to_owned(),
                source: "f10.detail:cwfx".to_owned(),
                fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
                run_id: None,
                raw_json: "{}".to_owned(),
            })
            .unwrap();
        let state = crate::server::test_console_state(store);

        for (uri, expected) in [
            (
                "/api/export/stock-research-reports?code=000001",
                "1629068,研报标题,,研究员,2026-05-05,,ybdz-1",
            ),
            (
                "/api/export/stock-supervision-measures?code=000001",
                "2026-05-01,对象,,,https://example.test/letter",
            ),
            (
                "/api/export/stock-finance-reviews?code=000001",
                "9001,点评标题,机构,2026-05-05",
            ),
            (
                "/api/export/stock-news-cache?code=000001&kind=gg",
                "gg,rec_id:1225329064,1225329064,公告标题,2026-05-26 00:00:00,,tb_gg_abg",
            ),
            (
                "/api/export/stock-detail-bodies?detail_type=cwfx&record_id=9001",
                "cwfx,9001,点评正文,全文内容",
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
            assert_eq!(csv.lines().count(), 2, "{uri}: {csv}");
        }

        // stock-news-cache still requires a stock code.
        let request = Request::builder()
            .uri("/api/export/stock-news-cache")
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
