//! CNINFO (巨潮资讯) read-only disclosure API and on-demand PDF cache.
//!
//! Company search and announcement queries go through the shared
//! `etdx::cninfo::CninfoClient` limiter. Local rows are the durable source for
//! history/export; remote queries upsert normalized metadata before returning.
//! PDFs are fetched only when an operator opens one and are cached in SQLite
//! with bounded size/count limits.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::{self, HeaderValue};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use etdx::cninfo::{
    CninfoAnnouncement, CninfoAnnouncementQuery, CninfoCompany, CninfoCompanyProfile,
    CninfoCompanyQuery, CninfoDataCenterDataset, CninfoIrmQuestion, CninfoIrmQuestionQuery,
};
use etdx::{ErrorKind, OperationOptions};
use etdx_store::{
    CninfoAnnouncementFilter, CninfoAnnouncementRow, CninfoCompanyProfileRow, CninfoCompanyRow,
    CninfoDataCenterRecordRow, CninfoDocumentCacheEntry, CninfoIrmQuestionFilter,
    CninfoIrmQuestionRow, CninfoUpsertStats, CollectionMode, NewTask,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{audit, require_actor, ApiError, ConsoleState};

const DEFAULT_PAGE_SIZE: u32 = 20;
const MAX_PAGE_SIZE: u32 = 30;
const MAX_SYNC_PAGES: u32 = 20;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/cninfo/companies", get(list_companies))
        .route("/api/cninfo/companies/refresh", post(refresh_companies))
        .route("/api/cninfo/announcements", get(list_announcements))
        .route("/api/cninfo/announcements/sync", post(sync_announcements))
        .route("/api/cninfo/irm/questions", get(list_irm_questions))
        .route("/api/cninfo/irm/sync", post(sync_irm))
        .route("/api/cninfo/profile", get(get_profile))
        .route("/api/cninfo/datacenter", get(get_datacenter))
        .route("/api/cninfo/datacenter/sync", post(sync_datacenter))
        .route("/api/cninfo/tasks", post(create_task))
        .route("/api/cninfo/announcements/{id}", get(get_announcement))
        .route("/api/cninfo/announcements/{id}/pdf", get(announcement_pdf))
        .route("/api/cninfo/status", get(status))
        .route(
            "/api/export/cninfo-announcements",
            get(export_announcements),
        )
        .route("/api/export/cninfo-irm", get(export_irm))
}

fn cninfo_error(error: etdx::Error) -> ApiError {
    let message = error.to_string();
    match error.kind() {
        ErrorKind::InvalidArgument => {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid_cninfo_request", message)
        }
        ErrorKind::LimitExceeded => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "cninfo_response_too_large",
            message,
        ),
        ErrorKind::Connection if message.to_ascii_lowercase().contains("cooldown") => {
            ApiError::new(StatusCode::TOO_MANY_REQUESTS, "cninfo_cooldown", message)
                .with_hint("巨潮接口处于冷却期，请稍后再试；不要连续点击刷新。")
        }
        _ => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "cninfo_upstream_error",
            format!("巨潮接口请求失败：{message}"),
        ),
    }
}

fn store_error(error: etdx_store::StoreError) -> ApiError {
    ApiError::internal(error.to_string())
}

fn normalize_code(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let stripped = trimmed
        .strip_prefix("sh")
        .or_else(|| trimmed.strip_prefix("sz"))
        .or_else(|| trimmed.strip_prefix("bj"))
        .unwrap_or(&trimmed);
    stripped.trim().to_owned()
}

/// Date-range check used defensively on remote rows so a one-sided range
/// cannot return or persist items outside the requested window.
pub(crate) fn date_within(date: &str, from: Option<&str>, to: Option<&str>) -> bool {
    let day = date.get(0..10).unwrap_or(date);
    let from = from.map(str::trim).filter(|value| !value.is_empty());
    let to = to.map(str::trim).filter(|value| !value.is_empty());
    from.is_none_or(|wanted| day >= wanted) && to.is_none_or(|wanted| day <= wanted)
}

fn parse_page(value: Option<u32>) -> Result<u32, ApiError> {
    let page = value.unwrap_or(1);
    if !(1..=100).contains(&page) {
        return Err(ApiError::bad_request("page 必须在 1–100 之间"));
    }
    Ok(page)
}

fn parse_page_size(value: Option<u32>) -> Result<u32, ApiError> {
    let page_size = value.unwrap_or(DEFAULT_PAGE_SIZE);
    if page_size == 0 || page_size > MAX_PAGE_SIZE {
        return Err(ApiError::bad_request("page_size 必须在 1–30 之间"));
    }
    Ok(page_size)
}

fn company_row_from_client(company: &CninfoCompany) -> CninfoCompanyRow {
    CninfoCompanyRow {
        code: company.code.clone(),
        name: company.name.clone(),
        pinyin: company.pinyin.clone(),
        category: company.category.clone(),
        org_id: company.org_id.clone(),
        exchange: company.exchange.clone(),
        delisted: company.delisted,
        updated_at: String::new(),
    }
}

fn announcement_row_from_client(item: &CninfoAnnouncement) -> CninfoAnnouncementRow {
    CninfoAnnouncementRow {
        announcement_id: item.announcement_id.clone(),
        code: item.code.clone(),
        sec_name: item.sec_name.clone(),
        org_id: item.org_id.clone(),
        title: item.title.clone(),
        published_at: item.published_at.clone(),
        timestamp_ms: item.timestamp_ms,
        category: item.category.clone(),
        column_id: item.column_id.clone(),
        page_column: item.page_column.clone(),
        announcement_type: item.announcement_type.clone(),
        pdf_url: item.pdf_url.clone(),
        detail_url: item.detail_url.clone(),
        adjunct_size: item.adjunct_size,
        adjunct_type: item.adjunct_type.clone(),
        content_hash: None,
        first_seen_at: String::new(),
        last_seen_at: String::new(),
        run_id: None,
    }
}

async fn resolve_company(
    state: &Arc<ConsoleState>,
    raw_code: &str,
) -> Result<CninfoCompanyRow, ApiError> {
    let code = normalize_code(raw_code);
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码"));
    }
    let store = state.store_handle();
    let lookup = code.clone();
    if let Some(row) = tokio::task::spawn_blocking(move || store.get_cninfo_company(&lookup))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?
    {
        return Ok(row);
    }
    let client = state.cninfo().clone();
    let search_code = code.clone();
    let companies = tokio::task::spawn_blocking(move || {
        client.search_companies(
            &CninfoCompanyQuery::new()
                .with_keyword(&search_code)
                .with_limit(10),
            &OperationOptions::default(),
        )
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(cninfo_error)?;
    let Some(company) = companies.iter().find(|company| company.code == code) else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "cninfo_company_not_found",
            format!("巨潮公司目录中未找到代码 {code}"),
        ));
    };
    let row = company_row_from_client(company);
    let store = state.store_handle();
    let save = row.clone();
    tokio::task::spawn_blocking(move || store.upsert_cninfo_company(&save))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    let store = state.store_handle();
    let canonical = row.code.clone();
    let saved = tokio::task::spawn_blocking(move || store.get_cninfo_company(&canonical))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    Ok(saved.unwrap_or(row))
}

struct RemotePage {
    page: etdx::cninfo::CninfoAnnouncementPage,
    stats: CninfoUpsertStats,
}

#[allow(clippy::too_many_arguments)]
async fn fetch_remote_page(
    state: &Arc<ConsoleState>,
    company: &CninfoCompanyRow,
    from: Option<&str>,
    to: Option<&str>,
    category: Option<&str>,
    keyword: Option<&str>,
    page: u32,
    page_size: u32,
) -> Result<RemotePage, ApiError> {
    let mut query = CninfoAnnouncementQuery::new(company.code.clone(), company.org_id.clone())
        .with_page(page)
        .with_page_size(page_size);
    if !company.exchange.is_empty() {
        query = query.with_column(company.exchange.clone());
    }
    if let Some(from) = from.map(str::trim).filter(|value| !value.is_empty()) {
        query = query.with_date_from(from);
    }
    if let Some(to) = to.map(str::trim).filter(|value| !value.is_empty()) {
        query = query.with_date_to(to);
    }
    if let Some(category) = category.map(str::trim).filter(|value| !value.is_empty()) {
        query = query.with_category(category);
    }
    if let Some(keyword) = keyword.map(str::trim).filter(|value| !value.is_empty()) {
        query = query.with_keyword(keyword);
    }
    let client = state.cninfo().clone();
    let mut result = tokio::task::spawn_blocking(move || {
        client.query_announcements(&query, &OperationOptions::default())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(cninfo_error)?;
    result
        .items
        .retain(|item| date_within(&item.published_at, from, to));
    let rows: Vec<CninfoAnnouncementRow> = result
        .items
        .iter()
        .map(announcement_row_from_client)
        .collect();
    let store = state.store_handle();
    let stats = tokio::task::spawn_blocking(move || store.upsert_cninfo_announcements(&rows))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    Ok(RemotePage {
        page: result,
        stats,
    })
}

#[allow(clippy::too_many_arguments)]
fn filter_for(
    code: &str,
    keyword: Option<&str>,
    category: Option<&str>,
    announcement_type: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    page: u32,
    page_size: u32,
) -> CninfoAnnouncementFilter {
    CninfoAnnouncementFilter {
        code: (!code.is_empty()).then(|| code.to_owned()),
        keyword: keyword
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        category: category
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        announcement_type: announcement_type
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        from: from.map(str::to_owned),
        to: to.map(str::to_owned),
        limit: page_size as usize,
        offset: ((page.saturating_sub(1)) as usize).saturating_mul(page_size as usize),
    }
}

async fn local_page(
    state: &Arc<ConsoleState>,
    filter: CninfoAnnouncementFilter,
) -> Result<(Vec<CninfoAnnouncementRow>, i64), ApiError> {
    let store = state.store_handle();
    let count_filter = filter.clone();
    let count =
        tokio::task::spawn_blocking(move || store.count_cninfo_announcements(&count_filter))
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?;
    let store = state.store_handle();
    let items = tokio::task::spawn_blocking(move || store.list_cninfo_announcements(&filter))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    Ok((items, count))
}

#[derive(Debug, Deserialize)]
struct CompaniesQuery {
    q: Option<String>,
    limit: Option<u32>,
    refresh: Option<bool>,
}

async fn list_companies(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<CompaniesQuery>,
) -> Response {
    match list_companies_inner(&state, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn refresh_companies(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<CompaniesQuery>,
) -> Response {
    let query = CompaniesQuery {
        refresh: Some(true),
        ..query
    };
    match list_companies_inner(&state, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn list_companies_inner(
    state: &Arc<ConsoleState>,
    query: CompaniesQuery,
) -> Result<Value, ApiError> {
    let keyword = query.q.as_deref().map(str::trim).unwrap_or_default();
    let limit = query.limit.unwrap_or(10).clamp(1, 20);
    let refresh = query.refresh.unwrap_or(false);
    if refresh && keyword.is_empty() {
        return Err(ApiError::bad_request("刷新巨潮公司目录需要提供关键词"));
    }
    let store = state.store_handle();
    let lookup = keyword.to_owned();
    let mut items = tokio::task::spawn_blocking(move || {
        store.list_cninfo_companies(
            (!lookup.is_empty()).then_some(lookup.as_str()),
            limit as usize,
        )
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    let mut source = "cache";
    if refresh || (items.is_empty() && !keyword.is_empty()) {
        if keyword.is_empty() {
            return Ok(json!({"source": "cache", "items": items}));
        }
        let client = state.cninfo().clone();
        let search = keyword.to_owned();
        let companies = tokio::task::spawn_blocking(move || {
            client.search_companies(
                &CninfoCompanyQuery::new()
                    .with_keyword(&search)
                    .with_limit(limit),
                &OperationOptions::default(),
            )
        })
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(cninfo_error)?;
        let rows: Vec<CninfoCompanyRow> = companies.iter().map(company_row_from_client).collect();
        let store = state.store_handle();
        let save = rows.clone();
        tokio::task::spawn_blocking(move || store.upsert_cninfo_companies(&save))
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?;
        let store = state.store_handle();
        let lookup = keyword.to_owned();
        let local = tokio::task::spawn_blocking(move || {
            store.list_cninfo_companies(Some(lookup.as_str()), limit as usize)
        })
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
        items = if local.is_empty() { rows } else { local };
        source = "remote";
    }
    Ok(json!({"source": source, "items": items}))
}

#[derive(Debug, Deserialize)]
struct AnnouncementsQuery {
    code: Option<String>,
    org_id: Option<String>,
    column: Option<String>,
    q: Option<String>,
    category: Option<String>,
    announcement_type: Option<String>,
    from: Option<String>,
    to: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
    source: Option<String>,
    refresh: Option<bool>,
}

async fn list_announcements(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<AnnouncementsQuery>,
) -> Response {
    match list_announcements_inner(&state, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn list_announcements_inner(
    state: &Arc<ConsoleState>,
    query: AnnouncementsQuery,
) -> Result<Value, ApiError> {
    let code = normalize_code(query.code.as_deref().unwrap_or_default());
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let page = parse_page(query.page)?;
    let page_size = parse_page_size(query.page_size)?;
    let range = crate::api_export::date_range(query.from.as_deref(), query.to.as_deref())?;
    let mode = if query.refresh.unwrap_or(false) {
        "remote"
    } else {
        match query.source.as_deref().unwrap_or("auto") {
            "cache" => "cache",
            "remote" => "remote",
            "auto" => "auto",
            other => {
                return Err(ApiError::bad_request(format!(
                    "不支持的 source={other}，可选 auto/cache/remote"
                )));
            }
        }
    };
    let keyword = query.q.as_deref();
    let category = query.category.as_deref();
    let announcement_type = query.announcement_type.as_deref();
    let filter = filter_for(
        &code,
        keyword,
        category,
        announcement_type,
        range.from.as_deref(),
        range.to.as_deref(),
        page,
        page_size,
    );
    let company = tokio::task::spawn_blocking({
        let store = state.store_handle();
        let lookup = code.clone();
        move || store.get_cninfo_company(&lookup)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    if mode == "cache" {
        let (items, total) = local_page(state, filter).await?;
        return Ok(json!({
            "source": "cache",
            "code": code,
            "company": company,
            "items": items,
            "total": total,
            "page": page,
            "page_size": page_size,
            "has_more": i64::from(page) * i64::from(page_size) < total,
        }));
    }
    if mode == "auto" {
        let (items, total) = local_page(state, filter.clone()).await?;
        if total > 0 {
            return Ok(json!({
                "source": "cache",
                "code": code,
                "company": company,
                "items": items,
                "total": total,
                "page": page,
                "page_size": page_size,
                "has_more": i64::from(page) * i64::from(page_size) < total,
            }));
        }
    }
    let mut resolved = match company {
        Some(company) => company,
        None => resolve_company(state, &code).await?,
    };
    if let Some(org_id) = query
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        resolved.org_id = org_id.to_owned();
    }
    if let Some(column) = query
        .column
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if matches!(column, "szse" | "sse" | "bj") {
            resolved.exchange = column.to_owned();
        }
    }
    let remote = fetch_remote_page(
        state,
        &resolved,
        range.from.as_deref(),
        range.to.as_deref(),
        category,
        keyword,
        page,
        page_size,
    )
    .await?;
    let (items, local_total) = local_page(state, filter).await?;
    let items = if items.is_empty() {
        remote
            .page
            .items
            .iter()
            .map(announcement_row_from_client)
            .collect()
    } else {
        items
    };
    let total = if local_total > remote.page.total {
        local_total
    } else {
        remote.page.total
    };
    Ok(json!({
        "source": "remote",
        "code": code,
        "company": resolved,
        "items": items,
        "total": total,
        "page": page,
        "page_size": page_size,
        "has_more": remote.page.has_more,
        "stats": remote.stats,
    }))
}

async fn get_announcement(
    State(state): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
) -> Response {
    let id = id.trim().to_owned();
    if id.is_empty() || id.chars().count() > 64 {
        return ApiError::bad_request("公告 ID 无效").into_response();
    }
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.get_cninfo_announcement(&id)).await {
        Ok(Ok(Some(row))) => Json(row).into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "cninfo_announcement_not_found",
            "本地没有这条巨潮公告，请先查询或同步",
        )
        .into_response(),
        Ok(Err(error)) => store_error(error).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

fn pdf_response(bytes: Vec<u8>, cache_status: &'static str, id: &str) -> Response {
    let length = bytes.len();
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pdf"),
    );
    if let Ok(value) = HeaderValue::from_str(&length.to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    let safe_id: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        .collect();
    let filename = if safe_id.is_empty() {
        "cninfo-announcement.pdf".to_owned()
    } else {
        format!("{safe_id}.pdf")
    };
    if let Ok(value) = HeaderValue::from_str(&format!("inline; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-cninfo-cache", HeaderValue::from_static(cache_status));
    response
}

async fn announcement_pdf(
    State(state): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
) -> Response {
    match announcement_pdf_inner(&state, &id).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    }
}

async fn announcement_pdf_inner(
    state: &Arc<ConsoleState>,
    raw_id: &str,
) -> Result<Response, ApiError> {
    let id = raw_id.trim().to_owned();
    if id.is_empty() || id.chars().count() > 64 {
        return Err(ApiError::bad_request("公告 ID 无效"));
    }
    let store = state.store_handle();
    let announcement = {
        let lookup = id.clone();
        tokio::task::spawn_blocking(move || store.get_cninfo_announcement(&lookup))
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "cninfo_announcement_not_found",
                    "本地没有这条巨潮公告，请先查询或同步",
                )
            })?
    };
    let store = state.store_handle();
    let lookup = id.clone();
    if let Some(entry) =
        tokio::task::spawn_blocking(move || store.get_cninfo_document_cache(&lookup))
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?
    {
        return Ok(pdf_response(entry.data, "hit", &id));
    }
    let _guard = state.cninfo_lock().lock().await;
    let store = state.store_handle();
    let lookup = id.clone();
    if let Some(entry) =
        tokio::task::spawn_blocking(move || store.get_cninfo_document_cache(&lookup))
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?
    {
        return Ok(pdf_response(entry.data, "hit", &id));
    }
    let url = announcement.pdf_url.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "cninfo_pdf_unavailable",
            "这条巨潮公告没有可用的 PDF 地址",
        )
    })?;
    let client = state.cninfo().clone();
    let fetch_url = url.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        client.fetch_pdf_url(&fetch_url, &OperationOptions::default())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(cninfo_error)?;
    let entry = CninfoDocumentCacheEntry {
        announcement_id: id.clone(),
        url,
        content_type: "application/pdf".to_owned(),
        byte_size: i64::try_from(bytes.len())
            .map_err(|_| ApiError::internal("PDF size exceeds i64"))?,
        data: bytes.clone(),
        fetched_at: String::new(),
    };
    let store = state.store_handle();
    tokio::task::spawn_blocking(move || store.put_cninfo_document_cache(&entry))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    Ok(pdf_response(bytes, "miss", &id))
}

#[derive(Debug, Deserialize)]
struct SyncRequest {
    code: String,
    org_id: Option<String>,
    column: Option<String>,
    from: Option<String>,
    to: Option<String>,
    category: Option<String>,
    keyword: Option<String>,
    page_size: Option<u32>,
    max_pages: Option<u32>,
}

async fn sync_announcements(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<SyncRequest>,
) -> Response {
    match sync_announcements_inner(&state, request).await {
        Ok(value) => {
            let actor = require_actor();
            audit(
                &state,
                &actor,
                "cninfo.sync",
                "cninfo_announcements",
                value.clone(),
                None,
            );
            Json(value).into_response()
        }
        Err(error) => error.into_response(),
    }
}

async fn sync_announcements_inner(
    state: &Arc<ConsoleState>,
    request: SyncRequest,
) -> Result<Value, ApiError> {
    let code = normalize_code(&request.code);
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let page_size = parse_page_size(request.page_size)?;
    let range = crate::api_export::date_range(request.from.as_deref(), request.to.as_deref())?;
    let configured_pages =
        crate::api_settings::effective_int(&state.store_handle(), "cninfo.max_pages_per_query", 5);
    let max_pages = request
        .max_pages
        .unwrap_or(configured_pages)
        .clamp(1, MAX_SYNC_PAGES);
    let mut company = resolve_company(state, &code).await?;
    if let Some(org_id) = request
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        company.org_id = org_id.to_owned();
    }
    if let Some(column) = request
        .column
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if matches!(column, "szse" | "sse" | "bj") {
            company.exchange = column.to_owned();
        }
    }
    let mut pages = 0_u32;
    let mut fetched = 0_usize;
    let mut stats = CninfoUpsertStats::default();
    for page in 1..=max_pages {
        let remote = fetch_remote_page(
            state,
            &company,
            range.from.as_deref(),
            range.to.as_deref(),
            request.category.as_deref(),
            request.keyword.as_deref(),
            page,
            page_size,
        )
        .await?;
        pages += 1;
        fetched += remote.page.items.len();
        stats.inserted += remote.stats.inserted;
        stats.updated += remote.stats.updated;
        stats.unchanged += remote.stats.unchanged;
        if !remote.page.has_more || remote.page.items.is_empty() {
            break;
        }
    }
    Ok(json!({
        "source": "remote",
        "company": company,
        "pages": pages,
        "fetched": fetched,
        "stats": stats,
    }))
}

pub(crate) fn irm_row_from_client(item: &CninfoIrmQuestion) -> CninfoIrmQuestionRow {
    CninfoIrmQuestionRow {
        question_id: item.question_id.clone(),
        code: item.code.clone(),
        sec_name: item.sec_name.clone(),
        question: item.question.clone(),
        answer: item.answer.clone(),
        answered: item.answered,
        asked_at: item.asked_at.clone(),
        answered_at: item.answered_at.clone(),
        asked_ms: item.asked_ms,
        answered_ms: item.answered_ms,
        source_url: item.source_url.clone(),
        first_seen_at: String::new(),
        last_seen_at: String::new(),
        run_id: None,
    }
}

pub(crate) fn profile_row_from_client(profile: &CninfoCompanyProfile) -> CninfoCompanyProfileRow {
    CninfoCompanyProfileRow {
        code: profile.code.clone(),
        name: profile.name.clone(),
        short_name: profile.short_name.clone(),
        full_name: profile.full_name.clone(),
        org_id: profile.org_id.clone(),
        stock_type: profile.stock_type.clone(),
        industry: profile.industry.clone(),
        market: profile.market.clone(),
        website: profile.website.clone(),
        email: profile.email.clone(),
        phone: profile.phone.clone(),
        address: profile.address.clone(),
        office_address: profile.office_address.clone(),
        business_scope: profile.business_scope.clone(),
        company_intro: profile.company_intro.clone(),
        main_business: profile.main_business.clone(),
        registered_capital: profile.registered_capital.clone(),
        founded_at: profile.founded_at.clone(),
        listed_at: profile.listed_at.clone(),
        legal_representative: profile.legal_representative.clone(),
        chairman: profile.chairman.clone(),
        controller: profile.controller.clone(),
        concepts: profile.concepts.clone(),
        region: profile.region.clone(),
        raw_introduction: profile.raw_introduction.to_string(),
        updated_at: String::new(),
    }
}

fn record_period(dataset: CninfoDataCenterDataset, record: &Value) -> String {
    let keys: &[&str] = match dataset {
        CninfoDataCenterDataset::HisDividend => &["f018D", "f020D", "f001V"],
        CninfoDataCenterDataset::MainIndicators => &["enddate"],
        CninfoDataCenterDataset::StockStructure => &["varydate"],
        CninfoDataCenterDataset::StockholderNum => &["enddate"],
        CninfoDataCenterDataset::TopTenStockholders
        | CninfoDataCenterDataset::TopTenCirculatingStockholders => &["f001D", "enddate"],
        CninfoDataCenterDataset::LiftBan => &["f003D", "enddate"],
        CninfoDataCenterDataset::EquityPledge => &["declaredate", "enddate"],
        CninfoDataCenterDataset::FinancingSituation
        | CninfoDataCenterDataset::IntegritySituation => &["declaredate", "enddate"],
        _ => &["enddate", "declaredate", "varydate"],
    };
    for key in keys {
        if let Some(value) = record.get(*key) {
            let text = match value {
                Value::String(text) => text.trim().to_owned(),
                Value::Number(number) => number.to_string(),
                _ => String::new(),
            };
            if !text.is_empty() {
                return text;
            }
        }
    }
    String::new()
}

pub(crate) fn data_center_rows_from_records(
    code: &str,
    dataset: CninfoDataCenterDataset,
    records: &[Value],
) -> Vec<CninfoDataCenterRecordRow> {
    let mut flattened = Vec::new();
    if dataset == CninfoDataCenterDataset::MainIndicators {
        for record in records {
            for section in ["year", "middle"] {
                if let Some(items) = record.get(section).and_then(Value::as_array) {
                    flattened.extend(items.iter().cloned());
                }
            }
        }
    } else {
        flattened.extend(records.iter().cloned());
    }
    flattened
        .into_iter()
        .enumerate()
        .map(|(index, payload)| {
            let period = record_period(dataset, &payload);
            CninfoDataCenterRecordRow {
                code: code.to_owned(),
                dataset: dataset.key().to_owned(),
                record_key: format!("{}:{index}", dataset.key()),
                period,
                payload_json: payload.to_string(),
                updated_at: String::new(),
            }
        })
        .collect()
}

fn data_center_items(rows: &[CninfoDataCenterRecordRow]) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            let payload = serde_json::from_str::<Value>(&row.payload_json)
                .unwrap_or(Value::String(row.payload_json.clone()));
            json!({
                "record_key": row.record_key,
                "period": row.period,
                "payload": payload,
                "updated_at": row.updated_at,
            })
        })
        .collect()
}

fn parse_data_center_dataset(value: Option<&str>) -> Result<CninfoDataCenterDataset, ApiError> {
    let key = value.unwrap_or("company_info").trim();
    CninfoDataCenterDataset::from_key(key)
        .ok_or_else(|| ApiError::bad_request(format!("不支持的巨潮数据集 dataset={key}")))
}

fn irm_filter_for(
    code: &str,
    keyword: Option<&str>,
    answered: Option<bool>,
    from: Option<&str>,
    to: Option<&str>,
    page: u32,
    page_size: u32,
) -> CninfoIrmQuestionFilter {
    CninfoIrmQuestionFilter {
        code: (!code.is_empty()).then(|| code.to_owned()),
        keyword: keyword
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        answered,
        from: from.map(str::to_owned),
        to: to.map(str::to_owned),
        limit: page_size as usize,
        offset: ((page.saturating_sub(1)) as usize).saturating_mul(page_size as usize),
    }
}

async fn local_irm_page(
    state: &Arc<ConsoleState>,
    filter: CninfoIrmQuestionFilter,
) -> Result<(Vec<CninfoIrmQuestionRow>, i64), ApiError> {
    let store = state.store_handle();
    let count_filter = filter.clone();
    let count =
        tokio::task::spawn_blocking(move || store.count_cninfo_irm_questions(&count_filter))
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?;
    let store = state.store_handle();
    let items = tokio::task::spawn_blocking(move || store.list_cninfo_irm_questions(&filter))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    Ok((items, count))
}

#[derive(Debug, Deserialize)]
struct IrmQuestionsQuery {
    code: Option<String>,
    q: Option<String>,
    answered: Option<bool>,
    from: Option<String>,
    to: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
    source: Option<String>,
    refresh: Option<bool>,
}

async fn list_irm_questions(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<IrmQuestionsQuery>,
) -> Response {
    match list_irm_questions_inner(&state, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn list_irm_questions_inner(
    state: &Arc<ConsoleState>,
    query: IrmQuestionsQuery,
) -> Result<Value, ApiError> {
    let code = normalize_code(query.code.as_deref().unwrap_or_default());
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let page = parse_page(query.page)?;
    let page_size = parse_page_size(query.page_size)?;
    let range = crate::api_export::date_range(query.from.as_deref(), query.to.as_deref())?;
    let mode = if query.refresh.unwrap_or(false) {
        "remote"
    } else {
        match query.source.as_deref().unwrap_or("auto") {
            "cache" => "cache",
            "remote" => "remote",
            "auto" => "auto",
            other => {
                return Err(ApiError::bad_request(format!(
                    "不支持的 source={other}，可选 auto/cache/remote"
                )));
            }
        }
    };
    let filter = irm_filter_for(
        &code,
        query.q.as_deref(),
        query.answered,
        range.from.as_deref(),
        range.to.as_deref(),
        page,
        page_size,
    );
    let company = tokio::task::spawn_blocking({
        let store = state.store_handle();
        let lookup = code.clone();
        move || store.get_cninfo_company(&lookup)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    if mode == "cache" {
        let (items, total) = local_irm_page(state, filter).await?;
        return Ok(json!({
            "source": "cache",
            "code": code,
            "company": company,
            "items": items,
            "total": total,
            "page": page,
            "page_size": page_size,
            "has_more": i64::from(page) * i64::from(page_size) < total,
        }));
    }
    if mode == "auto" {
        let (items, total) = local_irm_page(state, filter.clone()).await?;
        if total > 0 {
            return Ok(json!({
                "source": "cache",
                "code": code,
                "company": company,
                "items": items,
                "total": total,
                "page": page,
                "page_size": page_size,
                "has_more": i64::from(page) * i64::from(page_size) < total,
            }));
        }
    }
    let resolved = match company {
        Some(company) => company,
        None => resolve_company(state, &code).await?,
    };
    let mut query_remote =
        CninfoIrmQuestionQuery::new(resolved.code.clone(), resolved.org_id.clone())
            .with_page(page)
            .with_page_size(page_size);
    if let Some(from) = range.from.as_deref() {
        query_remote = query_remote.with_date_from(from);
    }
    if let Some(to) = range.to.as_deref() {
        query_remote = query_remote.with_date_to(to);
    }
    if let Some(keyword) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        query_remote = query_remote.with_keyword(keyword);
    }
    let client = state.cninfo().clone();
    let mut result = tokio::task::spawn_blocking(move || {
        client.query_irm_questions(&query_remote, &OperationOptions::default())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(cninfo_error)?;
    result.items.retain(|item| {
        date_within(&item.asked_at, range.from.as_deref(), range.to.as_deref())
            && query.answered.is_none_or(|wanted| item.answered == wanted)
    });
    let rows: Vec<CninfoIrmQuestionRow> = result.items.iter().map(irm_row_from_client).collect();
    let store = state.store_handle();
    let save = rows.clone();
    let stats = tokio::task::spawn_blocking(move || store.upsert_cninfo_irm_questions(&save))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    let (items, local_total) = local_irm_page(state, filter).await?;
    let items = if items.is_empty() { rows } else { items };
    let total = if local_total > result.total {
        local_total
    } else {
        result.total
    };
    Ok(json!({
        "source": "remote",
        "code": code,
        "company": resolved,
        "items": items,
        "total": total,
        "page": page,
        "page_size": page_size,
        "has_more": result.has_more,
        "stats": stats,
    }))
}

#[derive(Debug, Deserialize)]
struct IrmSyncRequest {
    code: String,
    org_id: Option<String>,
    from: Option<String>,
    to: Option<String>,
    keyword: Option<String>,
    page_size: Option<u32>,
    max_pages: Option<u32>,
}

async fn sync_irm(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<IrmSyncRequest>,
) -> Response {
    match sync_irm_inner(&state, request).await {
        Ok(value) => {
            let actor = require_actor();
            audit(
                &state,
                &actor,
                "cninfo.irm.sync",
                "cninfo_irm_questions",
                value.clone(),
                None,
            );
            Json(value).into_response()
        }
        Err(error) => error.into_response(),
    }
}

async fn sync_irm_inner(
    state: &Arc<ConsoleState>,
    request: IrmSyncRequest,
) -> Result<Value, ApiError> {
    let code = normalize_code(&request.code);
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let page_size = parse_page_size(request.page_size)?;
    let range = crate::api_export::date_range(request.from.as_deref(), request.to.as_deref())?;
    let configured_pages =
        crate::api_settings::effective_int(&state.store_handle(), "cninfo.max_pages_per_query", 5);
    let max_pages = request
        .max_pages
        .unwrap_or(configured_pages)
        .clamp(1, MAX_SYNC_PAGES);
    let mut company = resolve_company(state, &code).await?;
    if let Some(org_id) = request
        .org_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        company.org_id = org_id.to_owned();
    }
    let mut pages = 0_u32;
    let mut fetched = 0_usize;
    let mut stats = CninfoUpsertStats::default();
    for page in 1..=max_pages {
        let mut query = CninfoIrmQuestionQuery::new(company.code.clone(), company.org_id.clone())
            .with_page(page)
            .with_page_size(page_size);
        if let Some(from) = range.from.as_deref() {
            query = query.with_date_from(from);
        }
        if let Some(to) = range.to.as_deref() {
            query = query.with_date_to(to);
        }
        if let Some(keyword) = request
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            query = query.with_keyword(keyword);
        }
        let client = state.cninfo().clone();
        let mut result = tokio::task::spawn_blocking(move || {
            client.query_irm_questions(&query, &OperationOptions::default())
        })
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(cninfo_error)?;
        result
            .items
            .retain(|item| date_within(&item.asked_at, range.from.as_deref(), range.to.as_deref()));
        pages += 1;
        fetched += result.items.len();
        let rows: Vec<CninfoIrmQuestionRow> =
            result.items.iter().map(irm_row_from_client).collect();
        let store = state.store_handle();
        let page_stats =
            tokio::task::spawn_blocking(move || store.upsert_cninfo_irm_questions(&rows))
                .await
                .map_err(|error| ApiError::internal(error.to_string()))?
                .map_err(store_error)?;
        stats.inserted += page_stats.inserted;
        stats.updated += page_stats.updated;
        stats.unchanged += page_stats.unchanged;
        if !result.has_more || result.items.is_empty() {
            break;
        }
    }
    Ok(json!({
        "source": "remote",
        "company": company,
        "pages": pages,
        "fetched": fetched,
        "stats": stats,
    }))
}

#[derive(Debug, Deserialize)]
struct ProfileQuery {
    code: Option<String>,
    refresh: Option<bool>,
}

async fn get_profile(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ProfileQuery>,
) -> Response {
    match get_profile_inner(&state, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn get_profile_inner(
    state: &Arc<ConsoleState>,
    query: ProfileQuery,
) -> Result<Value, ApiError> {
    let code = normalize_code(query.code.as_deref().unwrap_or_default());
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let refresh = query.refresh.unwrap_or(false);
    let store = state.store_handle();
    let lookup = code.clone();
    let cached = tokio::task::spawn_blocking(move || store.get_cninfo_company_profile(&lookup))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    if !refresh {
        if let Some(profile) = cached {
            let company = tokio::task::spawn_blocking({
                let store = state.store_handle();
                let lookup = code.clone();
                move || store.get_cninfo_company(&lookup)
            })
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?;
            return Ok(json!({
                "source": "cache",
                "code": code,
                "company": company,
                "profile": profile,
            }));
        }
    }
    let company = resolve_company(state, &code).await?;
    let client = state.cninfo().clone();
    let profile_code = company.code.clone();
    let org_id = company.org_id.clone();
    let profile = tokio::task::spawn_blocking(move || {
        client.fetch_company_profile(&profile_code, &org_id, &OperationOptions::default())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(cninfo_error)?;
    let row = profile_row_from_client(&profile);
    let store = state.store_handle();
    let save = row.clone();
    tokio::task::spawn_blocking(move || store.upsert_cninfo_company_profile(&save))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(store_error)?;
    Ok(json!({
        "source": "remote",
        "code": code,
        "company": company,
        "profile": row,
    }))
}

#[derive(Debug, Deserialize)]
struct DataCenterQuery {
    code: Option<String>,
    dataset: Option<String>,
    refresh: Option<bool>,
}

async fn get_datacenter(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DataCenterQuery>,
) -> Response {
    match get_datacenter_inner(&state, query).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn get_datacenter_inner(
    state: &Arc<ConsoleState>,
    query: DataCenterQuery,
) -> Result<Value, ApiError> {
    let code = normalize_code(query.code.as_deref().unwrap_or_default());
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let dataset = parse_data_center_dataset(query.dataset.as_deref())?;
    let refresh = query.refresh.unwrap_or(false);
    let store = state.store_handle();
    let lookup_code = code.clone();
    let cached_sync = tokio::task::spawn_blocking(move || {
        store.get_cninfo_datacenter_sync(&lookup_code, dataset.key())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    if !refresh {
        if let Some(sync) = cached_sync {
            let store = state.store_handle();
            let lookup_code = code.clone();
            let rows = tokio::task::spawn_blocking(move || {
                store.list_cninfo_datacenter_records(&lookup_code, dataset.key())
            })
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .map_err(store_error)?;
            return Ok(json!({
                "source": "cache",
                "code": code,
                "dataset": dataset.key(),
                "label": dataset.label(),
                "items": data_center_items(&rows),
                "sync": sync,
            }));
        }
    }
    let client = state.cninfo().clone();
    let fetch_code = code.clone();
    let page = tokio::task::spawn_blocking(move || {
        client.fetch_data_center(&fetch_code, dataset, &OperationOptions::default())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(cninfo_error)?;
    let rows = data_center_rows_from_records(&code, dataset, &page.records);
    let store = state.store_handle();
    let save = rows.clone();
    let save_code = code.clone();
    tokio::task::spawn_blocking(move || {
        store.replace_cninfo_datacenter_records(&save_code, dataset.key(), &save)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    let store = state.store_handle();
    let sync_code = code.clone();
    let sync = tokio::task::spawn_blocking(move || {
        store.get_cninfo_datacenter_sync(&sync_code, dataset.key())
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    Ok(json!({
        "source": "remote",
        "code": code,
        "dataset": dataset.key(),
        "label": dataset.label(),
        "items": data_center_items(&rows),
        "total": page.total,
        "sync": sync,
    }))
}

#[derive(Debug, Deserialize)]
struct DataCenterSyncRequest {
    code: String,
    dataset: Option<String>,
}

async fn sync_datacenter(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<DataCenterSyncRequest>,
) -> Response {
    let dataset = match parse_data_center_dataset(request.dataset.as_deref()) {
        Ok(dataset) => dataset,
        Err(error) => return error.into_response(),
    };
    match get_datacenter_inner(
        &state,
        DataCenterQuery {
            code: Some(request.code),
            dataset: Some(dataset.key().to_owned()),
            refresh: Some(true),
        },
    )
    .await
    {
        Ok(value) => {
            let actor = require_actor();
            audit(
                &state,
                &actor,
                "cninfo.datacenter.sync",
                "cninfo_datacenter_records",
                value.clone(),
                None,
            );
            Json(value).into_response()
        }
        Err(error) => error.into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct ExportIrmQuery {
    code: Option<String>,
    q: Option<String>,
    answered: Option<bool>,
    from: Option<String>,
    to: Option<String>,
}

async fn export_irm(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ExportIrmQuery>,
) -> Response {
    let range = match crate::api_export::date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let code = normalize_code(query.code.as_deref().unwrap_or_default());
    let filter = CninfoIrmQuestionFilter {
        code: (!code.is_empty()).then_some(code),
        keyword: query.q.clone(),
        answered: query.answered,
        from: range.from.clone(),
        to: range.to.clone(),
        limit: 10_000,
        offset: 0,
    };
    let store = state.store_handle();
    let rows =
        match tokio::task::spawn_blocking(move || store.list_cninfo_irm_questions(&filter)).await {
            Ok(Ok(rows)) => rows,
            Ok(Err(error)) => return store_error(error).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        };
    let mut body = String::from(
        "问题ID,代码,名称,问题,回答,是否回复,提问时间,回复时间,来源地址,首次入库,最后更新\n",
    );
    for row in rows {
        let cells = [
            row.question_id,
            row.code,
            row.sec_name,
            row.question,
            row.answer,
            if row.answered {
                "是".to_owned()
            } else {
                "否".to_owned()
            },
            row.asked_at,
            row.answered_at,
            row.source_url,
            row.first_seen_at,
            row.last_seen_at,
        ];
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                body.push(',');
            }
            body.push_str(&csv_cell(cell));
        }
        body.push('\n');
    }
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"cninfo-irm.csv\""),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn status(State(state): State<Arc<ConsoleState>>) -> Response {
    let client = state.cninfo().clone();
    let diagnostics = tokio::task::spawn_blocking(move || client.diagnostics()).await;
    let diagnostics = match diagnostics {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return cninfo_error(error).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let store = state.store_handle();
    let stats = tokio::task::spawn_blocking(move || {
        let (cache_entries, cache_bytes) = store.cninfo_cache_stats()?;
        let company_count = store.cninfo_company_count()?;
        let announcement_count =
            store.count_cninfo_announcements(&CninfoAnnouncementFilter::default())?;
        let irm_question_count = store.cninfo_irm_question_count()?;
        let profile_count = store.cninfo_profile_count()?;
        let datacenter_record_count = store.cninfo_datacenter_record_count()?;
        Ok::<_, etdx_store::StoreError>((
            cache_entries,
            cache_bytes,
            company_count,
            announcement_count,
            irm_question_count,
            profile_count,
            datacenter_record_count,
        ))
    })
    .await;
    let (
        cache_entries,
        cache_bytes,
        company_count,
        announcement_count,
        irm_question_count,
        profile_count,
        datacenter_record_count,
    ) = match stats {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return store_error(error).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let store = state.store_handle();
    Json(json!({
        "min_interval_ms": diagnostics.min_interval_ms,
        "jitter_percent": diagnostics.jitter_percent,
        "max_retries": diagnostics.max_retries,
        "retry_base_delay_ms": diagnostics.retry_base_delay_ms,
        "cooldown_ms": diagnostics.cooldown_ms,
        "completed_requests": diagnostics.completed_requests,
        "retries": diagnostics.retries,
        "consecutive_failures": diagnostics.consecutive_failures,
        "cooldown_remaining_ms": diagnostics.cooldown_remaining_ms,
        "last_success_at": diagnostics.last_success_at,
        "last_error_at": diagnostics.last_error_at,
        "last_error": diagnostics.last_error,
        "pdf_timeout_ms": crate::api_settings::effective_int(&store, "cninfo.pdf_timeout_ms", 30_000),
        "daily_request_budget": crate::api_settings::effective_int(&store, "cninfo.daily_request_budget", 200),
        "max_pages_per_query": crate::api_settings::effective_int(&store, "cninfo.max_pages_per_query", 5),
        "cache_entries": cache_entries,
        "cache_bytes": cache_bytes,
        "company_count": company_count,
        "announcement_count": announcement_count,
        "irm_question_count": irm_question_count,
        "profile_count": profile_count,
        "datacenter_record_count": datacenter_record_count,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
    code: Option<String>,
    q: Option<String>,
    category: Option<String>,
    announcement_type: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

async fn export_announcements(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<ExportQuery>,
) -> Response {
    let range = match crate::api_export::date_range(query.from.as_deref(), query.to.as_deref()) {
        Ok(range) => range,
        Err(error) => return error.into_response(),
    };
    let code = normalize_code(query.code.as_deref().unwrap_or_default());
    let filter = CninfoAnnouncementFilter {
        code: (!code.is_empty()).then_some(code),
        keyword: query.q.clone(),
        category: query.category.clone(),
        announcement_type: query.announcement_type.clone(),
        from: range.from.clone(),
        to: range.to.clone(),
        limit: 10_000,
        offset: 0,
    };
    let store = state.store_handle();
    let rows =
        match tokio::task::spawn_blocking(move || store.list_cninfo_announcements(&filter)).await {
            Ok(Ok(rows)) => rows,
            Ok(Err(error)) => return store_error(error).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        };
    let mut body = String::from(
        "公告ID,代码,名称,标题,发布时间,分类,公告类型,PDF地址,详情地址,首次入库,最后更新\n",
    );
    for row in rows {
        let cells = [
            row.announcement_id,
            row.code,
            row.sec_name,
            row.title,
            row.published_at,
            row.category.unwrap_or_default(),
            row.announcement_type.unwrap_or_default(),
            row.pdf_url.unwrap_or_default(),
            row.detail_url,
            row.first_seen_at,
            row.last_seen_at,
        ];
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                body.push(',');
            }
            body.push_str(&csv_cell(cell));
        }
        body.push('\n');
    }
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"cninfo-announcements.csv\""),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Debug, Deserialize)]
struct CreateTaskRequest {
    code: String,
    #[serde(default = "default_cninfo_dataset")]
    dataset: String,
    datacenter_dataset: Option<String>,
    from: Option<String>,
    to: Option<String>,
    keyword: Option<String>,
    page_size: Option<u32>,
    #[serde(default = "default_cninfo_schedule_kind")]
    schedule_kind: String,
    schedule_expr: Option<String>,
    #[serde(default = "default_cninfo_enabled")]
    enabled: bool,
    max_pages: Option<i64>,
}

fn default_cninfo_dataset() -> String {
    "announcements".to_owned()
}

fn default_cninfo_schedule_kind() -> String {
    "daily".to_owned()
}

fn default_cninfo_enabled() -> bool {
    true
}

async fn create_task(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<CreateTaskRequest>,
) -> Response {
    match create_task_inner(&state, request).await {
        Ok((status, value)) => {
            let actor = require_actor();
            audit(
                &state,
                &actor,
                "cninfo.task.create",
                "collection_tasks",
                value.clone(),
                None,
            );
            (status, Json(value)).into_response()
        }
        Err(error) => error.into_response(),
    }
}

async fn create_task_inner(
    state: &Arc<ConsoleState>,
    request: CreateTaskRequest,
) -> Result<(StatusCode, Value), ApiError> {
    let code = normalize_code(&request.code);
    if code.is_empty() {
        return Err(ApiError::bad_request("缺少股票代码 code"));
    }
    let schedule_kind = request.schedule_kind.trim().to_owned();
    let schedule_expr = request
        .schedule_expr
        .clone()
        .or_else(|| (schedule_kind == "daily").then(|| "18:30".to_owned()));
    let schedule_expr = schedule_expr.as_deref();
    crate::schedule::Schedule::parse(&schedule_kind, schedule_expr)
        .map_err(|error| ApiError::bad_request(format!("schedule: {error}")))?;
    let range = crate::api_export::date_range(request.from.as_deref(), request.to.as_deref())?;
    let kind = request.dataset.trim().to_ascii_lowercase();
    let datacenter_dataset = if kind == "datacenter" || kind == "data" {
        Some(parse_data_center_dataset(
            request.datacenter_dataset.as_deref(),
        )?)
    } else {
        None
    };
    let (task_dataset, title_prefix, mode, datacenter_key) = match kind.as_str() {
        "announcements" | "announcement" => (
            "cninfo.announcements",
            "巨潮公告",
            CollectionMode::Incremental,
            None,
        ),
        "irm" | "interactive" => (
            "cninfo.irm",
            "巨潮互动易",
            CollectionMode::Incremental,
            None,
        ),
        "profile" | "company" => (
            "cninfo.profile",
            "巨潮公司资料",
            CollectionMode::Refresh,
            None,
        ),
        "datacenter" | "data" => (
            "cninfo.datacenter",
            "巨潮数据中心",
            CollectionMode::Refresh,
            datacenter_dataset.map(|dataset| dataset.key()),
        ),
        other => {
            return Err(ApiError::bad_request(format!(
                "不支持的巨潮任务 dataset={other}，可选 announcements/irm/profile/datacenter"
            )));
        }
    };
    let store = state.store_handle();
    let lookup_code = code.clone();
    let existing = tokio::task::spawn_blocking(move || {
        let tasks = store.list_tasks()?;
        Ok::<_, etdx_store::StoreError>(tasks.into_iter().find(|task| {
            task.dataset == task_dataset
                && task
                    .params
                    .get("code")
                    .and_then(Value::as_str)
                    .is_some_and(|value| normalize_code(value) == lookup_code)
                && match datacenter_key {
                    Some(key) => {
                        task.params
                            .get("datacenter_dataset")
                            .and_then(Value::as_str)
                            == Some(key)
                    }
                    None => true,
                }
        }))
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    if let Some(task) = existing {
        return Ok((
            StatusCode::OK,
            json!({
                "created": false,
                "id": task.id,
                "task": task,
                "message": "该股票已存在对应的巨潮同步任务",
            }),
        ));
    }
    let mut params = json!({
        "code": code,
        "from": range.from,
        "to": range.to,
        "keyword": request.keyword.as_deref().map(str::trim).filter(|value| !value.is_empty()),
        "page_size": request.page_size.unwrap_or(30).clamp(1, 30),
    });
    if let Some(map) = params.as_object_mut() {
        if map.get("from").is_some_and(Value::is_null) {
            map.remove("from");
        }
        if map.get("to").is_some_and(Value::is_null) {
            map.remove("to");
        }
        if map.get("keyword").is_some_and(Value::is_null) {
            map.remove("keyword");
        }
        if let Some(key) = datacenter_key {
            map.insert("datacenter_dataset".to_owned(), json!(key));
        }
    }
    let max_pages = request.max_pages.unwrap_or(5).clamp(1, 20);
    let title = match datacenter_key.and_then(CninfoDataCenterDataset::from_key) {
        Some(dataset) => format!("{title_prefix} {code} {}", dataset.label()),
        None => format!("{title_prefix} {code}"),
    };
    let mut task = NewTask::new(title, 443, task_dataset, task_dataset, params, mode);
    task.max_pages = Some(max_pages);
    task.schedule_kind = schedule_kind;
    task.schedule_expr = schedule_expr.map(str::to_owned);
    let store = state.store_handle();
    let enabled = request.enabled;
    let id = tokio::task::spawn_blocking(move || {
        let id = store.create_task(&task)?;
        if !enabled {
            store.set_task_enabled(id, false)?;
        }
        Ok::<_, etdx_store::StoreError>(id)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))?
    .map_err(store_error)?;
    Ok((
        StatusCode::CREATED,
        json!({
            "created": true,
            "id": id,
            "enabled": enabled,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use etdx::cninfo::CninfoClient;
    use etdx_store::Store;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;
    use tower::ServiceExt;

    fn mock_cninfo_server() -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            let responses = [
                (r#"[{"code":"000001","pinyin":"payh","category":"A股","orgId":"gssz0000001","zwjc":"平安银行"}]"#.to_owned(), "application/json"),
                (r#"{"totalAnnouncement":1,"totalpages":1,"hasMore":false,"announcements":[{"secCode":"000001","secName":"平安银行","orgId":"gssz0000001","announcementId":"1225724977","announcementTitle":"<em>平安银行</em>投资者关系活动记录表","announcementTime":1797264000000,"adjunctUrl":"finalpage/2026-12-15/1225724977.PDF","adjunctSize":216,"adjunctType":"PDF"}]}"#.to_owned(), "application/json"),
                ("%PDF-1.7\nmock pdf bytes".to_owned(), "application/pdf"),
            ];
            for (body, content_type) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|index| index + 4)
                    .unwrap_or(request.len());
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        (format!("http://{address}/"), server)
    }

    fn test_state() -> (Arc<ConsoleState>, thread::JoinHandle<Vec<String>>) {
        let (base_url, server) = mock_cninfo_server();
        let client = CninfoClient::builder()
            .with_base_url(base_url.clone())
            .with_static_base_url(base_url.clone())
            .with_irm_base_url(base_url)
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .with_pdf_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_cninfo(store, client);
        (state, server)
    }

    async fn response_json(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn searches_announcements_and_caches_pdf_on_demand() {
        let (state, server) = test_state();
        let app = crate::server::router(state);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/companies?q=000001")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "remote");
        assert_eq!(body["items"][0]["code"], "000001");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements?code=000001&source=remote")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "remote");
        assert_eq!(body["items"][0]["title"], "平安银行投资者关系活动记录表");
        assert_eq!(body["stats"]["inserted"], 1);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements/1225724977/pdf")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "application/pdf");
        assert_eq!(response.headers()["x-cninfo-cache"], "miss");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(bytes.starts_with(b"%PDF-"));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements/1225724977/pdf")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-cninfo-cache"], "hit");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements?code=000001&source=cache")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "cache");
        assert_eq!(body["items"][0]["announcement_id"], "1225724977");

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/cninfo/tasks")
                    .header("host", "127.0.0.1:8787")
                    .header("content-type", "application/json")
                    .header("origin", "http://127.0.0.1:8787")
                    .body(Body::from(
                        json!({"code":"000001","from":"2026-12-01","to":"2026-12-23"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["created"], true);

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].starts_with("POST /new/information/topSearch/query "));
        assert!(requests[1].starts_with("POST /new/hisAnnouncement/query "));
        assert!(requests[2].starts_with("GET /finalpage/2026-12-15/1225724977.PDF "));
    }

    fn mock_extended_server() -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let responses = [
            r#"[{"code":"000001","pinyin":"payh","category":"A股","orgId":"gssz0000001","zwjc":"平安银行"}]"#,
            r#"{"pageNo":1,"pageSize":20,"total":1,"totalPage":1,"rows":[{"indexId":"q1","stockCode":"000001","companyShortName":"平安银行","mainContent":"分红计划如何？","attachedContent":"请关注公告。","pubDate":1797469162000,"attachedPubDate":1797582543000}]}"#,
            r#"{"statusCode":200,"data":{"shortName":"平安银行","secName":"平安银行","fullname":"平安银行股份有限公司","stockType":"S","webAddress":"https://bank.example"}}"#,
            r#"{"statusCode":200,"data":{"records":[{"basicInformation":[{"orgname":"平安银行股份有限公司","asecname":"平安银行","f032V":"货币金融服务","market":"深交所主板","f017V":"公司简介"}]}]}}"#,
            r#"{"statusCode":200,"data":{"total":1,"records":[{"f002N":2}]}}"#,
            r#"{"statusCode":200,"data":{"total":1,"records":[{"year":[{"enddate":"2025-12-31","f004N":2.07}],"middle":[]}]}}"#,
        ];
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for body in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|index| index + 4)
                    .unwrap_or(request.len());
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        (format!("http://{address}/"), server)
    }

    #[tokio::test]
    async fn serves_irm_profile_and_datacenter() {
        let (base_url, server) = mock_extended_server();
        let client = CninfoClient::builder()
            .with_base_url(base_url.clone())
            .with_static_base_url(base_url.clone())
            .with_irm_base_url(base_url)
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_cninfo(store, client);
        let app = crate::server::router(state);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/irm/questions?code=000001&source=remote")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "remote");
        assert_eq!(body["items"][0]["question"], "分红计划如何？");
        assert_eq!(body["items"][0]["answered"], true);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/profile?code=000001")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "remote");
        assert_eq!(body["profile"]["full_name"], "平安银行股份有限公司");
        assert_eq!(body["profile"]["industry"], "货币金融服务");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/datacenter?code=000001&dataset=main_indicators")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "remote");
        assert_eq!(body["dataset"], "main_indicators");
        assert_eq!(body["items"][0]["period"], "2025-12-31");
        assert_eq!(body["items"][0]["payload"]["f004N"], 2.07);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/datacenter?code=000001&dataset=main_indicators")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "cache");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/cninfo/tasks")
                    .header("host", "127.0.0.1:8787")
                    .header("content-type", "application/json")
                    .header("origin", "http://127.0.0.1:8787")
                    .body(Body::from(
                        json!({"code":"000001","dataset":"irm"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["created"], true);

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 6);
        assert!(requests[0].starts_with("POST /new/information/topSearch/query "));
        assert!(requests[1].starts_with("POST /newircs/company/question?"));
        assert!(requests[2].starts_with("POST /newircs/company/company?"));
        assert!(requests[3].starts_with("POST /newircs/dataCenter/getCompanyIntroduction "));
        assert!(requests[4].starts_with("POST /newircs/dataCenter/getCompanyInfo "));
        assert!(requests[5].starts_with("POST /newircs/dataCenter/getMainIndicators "));
    }

    #[tokio::test]
    async fn company_lookup_requires_an_exact_code_match() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            let body = r#"[{"code":"000001","pinyin":"payh","category":"A股","orgId":"gssz0000001","zwjc":"平安银行"}]"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });
        let base_url = format!("http://{address}/");
        let client = CninfoClient::builder()
            .with_base_url(base_url.clone())
            .with_static_base_url(base_url.clone())
            .with_irm_base_url(base_url)
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_cninfo(Arc::clone(&store), client);
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements?code=000002&source=remote")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "cninfo_company_not_found");
        assert_eq!(store.cninfo_company_count().unwrap(), 0);
        server.join().unwrap();
    }

    #[tokio::test]
    async fn single_sided_date_range_is_forwarded_and_out_of_range_remote_rows_are_filtered() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            let responses = [
                r#"[{"code":"000001","pinyin":"payh","category":"A股","orgId":"gssz0000001","zwjc":"平安银行"}]"#.to_owned(),
                r#"{"totalAnnouncement":1,"totalpages":1,"hasMore":false,"announcements":[{"secCode":"000001","secName":"平安银行","orgId":"gssz0000001","announcementId":"old-1","announcementTitle":"旧公告","announcementTime":1797177600000,"adjunctUrl":"finalpage/2026-12-14/old-1.PDF","adjunctSize":12,"adjunctType":"PDF"}]}"#.to_owned(),
            ];
            for body in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|index| index + 4)
                    .unwrap_or(request.len());
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        let base_url = format!("http://{address}/");
        let client = CninfoClient::builder()
            .with_base_url(base_url.clone())
            .with_static_base_url(base_url.clone())
            .with_irm_base_url(base_url)
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let store = Arc::new(Store::open_in_memory().unwrap());
        let state = crate::server::test_console_state_with_cninfo(Arc::clone(&store), client);
        let app = crate::server::router(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements?code=000001&source=remote&from=2026-12-15")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), 0, "{body}");
        assert_eq!(
            store
                .count_cninfo_announcements(&Default::default())
                .unwrap(),
            0
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(
            requests[1].contains("seDate=2026-12-15%7E&"),
            "{}",
            requests[1]
        );
    }

    #[tokio::test]
    async fn validates_query_and_missing_announcement() {
        let (state, _server) = test_state();
        let app = crate::server::router(state);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/cninfo/announcements/missing/pdf")
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
