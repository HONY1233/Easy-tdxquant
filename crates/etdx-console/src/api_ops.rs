//! Operator endpoints added with the console rebuild.
//!
//! Three groups, all of them thin wrappers over storage that already existed:
//!
//! * news channel management — the store could already upsert and list
//!   channels and the collector already filters on `enabled`, only the HTTP
//!   surface was missing;
//! * the read-only SQL explorer — the console database is a single SQLite file,
//!   so ad-hoc verification queries are worth exposing, but never at the price
//!   of a second write path;
//! * nothing here can touch trading: this is a data console.

use std::collections::HashSet;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::extract::{Json, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use etdx_store::{CollectionMode, NewTask, Store, StoreError};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::news::{channel_scopes, home_scopes, scope_from_params, NewsScope};
use crate::news_search::NewsKeywordFilter;
use crate::server::{audit, require_actor, ApiError, ConsoleState};

/// Hard ceilings for the SQL explorer. They keep one careless query from
/// freezing the console or pulling the whole database into a JSON response.
const SQL_MAX_ROWS: usize = 500;
const SQL_MAX_CELL_BYTES: usize = 4096;
const SQL_TIMEOUT: Duration = Duration::from_secs(5);
const SCHEMA_CACHE_TTL: Duration = Duration::from_secs(60);

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route(
            "/api/news/channels",
            get(list_news_channels).post(upsert_news_channel),
        )
        .route(
            "/api/news/channels/{source}/{channel_id}/toggle",
            post(toggle_news_channel),
        )
        .route(
            "/api/news/channels/{source}/{channel_id}",
            axum::routing::delete(delete_news_channel),
        )
        .route("/api/sql", post(run_sql))
        .route("/api/sql/schema", get(sql_schema))
        .route("/api/news/categories", get(list_categories))
        .route("/api/news/classification", get(classification_stats))
        .route("/api/news/classify", post(classify_news))
        .route("/api/news/seed", post(seed_news_tasks))
        .route("/api/news/telegraph", get(telegraph))
        .route("/api/news/telegraph/status", get(telegraph_status))
        .route("/api/news/telegraph/history", get(telegraph_history))
        .route("/api/news/telegraph/{id}", get(telegraph_detail))
        .route("/api/news/sina", get(sina_live))
        .route("/api/news/sina/status", get(sina_status))
        .route("/api/decision/news", get(decision_news))
        .route("/api/backup", post(create_backup))
        .route("/api/backups", get(list_backups))
        .route("/api/restore", post(restore_backup))
}

// —— 新闻任务播种 ——

fn scope_json(scope: &NewsScope) -> Value {
    match scope {
        NewsScope::Home { tab } => json!({"kind": "home", "tab": tab}),
        NewsScope::Channel { channel_id } => json!({"kind": "channel", "channel": channel_id}),
        NewsScope::Company { code, kind } => {
            json!({"kind": "company", "code": code, "section": kind})
        }
        NewsScope::ClsTelegraph { category } => {
            json!({"kind": "telegraph", "category": category})
        }
        NewsScope::SinaLive => json!({"kind": "sina"}),
    }
}

#[derive(Debug, Deserialize)]
struct TelegraphQuery {
    category: Option<String>,
    last_time: Option<i64>,
    rn: Option<u32>,
}

async fn telegraph_status(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    match state
        .gateway()
        .call("news.cls_diagnostics", json!({}))
        .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => (error.status, Json(json!({"error": error.detail()}))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct SinaQuery {
    page: Option<u32>,
    rn: Option<u32>,
}

async fn sina_live(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<SinaQuery>,
) -> Response {
    let params = json!({
        "page": query.page.unwrap_or(1),
        "rn": query.rn.unwrap_or(20),
    });
    match state.gateway().call("news.sina_7x24", params).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => (error.status, Json(json!({"error": error.detail()}))).into_response(),
    }
}

async fn sina_status(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    match state
        .gateway()
        .call("news.sina_diagnostics", json!({}))
        .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => (error.status, Json(json!({"error": error.detail()}))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct TelegraphHistoryQuery {
    source: Option<String>,
    category: Option<String>,
    news_category: Option<String>,
    keyword: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn telegraph_category_from_scope(scope_key: &str) -> String {
    match scope_key.strip_prefix("news:cls:") {
        Some("all") | None => String::new(),
        Some(value) => value.to_owned(),
    }
}

fn stocks_from_json_column(raw: Option<String>) -> Value {
    raw.and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]))
}

fn readonly_db(path: &std::path::Path) -> Result<Connection, String> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| error.to_string())
}

async fn telegraph_history(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TelegraphHistoryQuery>,
) -> Response {
    let category = query
        .category
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !etdx::news::CLS_TELEGRAPH_CATEGORIES
        .iter()
        .any(|(value, _)| *value == category)
    {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_category",
            format!("unknown Cailianshe telegraph category: {category}"),
        )
        .into_response();
    }
    let from = query
        .from
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let to = query
        .to
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0).max(0);
    let source = query
        .source
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    if let Some(value) = source.as_deref() {
        if !matches!(value, "cls" | "sina") {
            return ApiError::bad_request(format!("unknown telegraph source: {value}"))
                .into_response();
        }
    }
    let scope_key = if category.is_empty() {
        None
    } else {
        Some(format!("news:cls:{category}"))
    };
    let keyword = NewsKeywordFilter::from_keyword(query.keyword.as_deref());
    let keyword_value = keyword.as_ref().map(|filter| filter.value().to_owned());
    let keyword_clause = keyword
        .as_ref()
        .map(|filter| filter.clause("a", "?4"))
        .unwrap_or_else(|| "0".to_owned());
    let category_pattern = query
        .news_category
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(|value| format!("{}%", escape_like(&value)));
    let path = state.store_handle().path().to_path_buf();
    let outcome = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let conn = readonly_db(&path)?;
        let where_sql = format!(
            "WHERE a.kind = 'telegraph' AND a.source IN ('cls', 'sina') \
             AND (?1 IS NULL OR a.scope_key = ?1) \
             AND (?2 IS NULL OR substr(a.published_at, 1, 10) >= ?2) \
             AND (?3 IS NULL OR substr(a.published_at, 1, 10) <= ?3) \
             AND (?4 IS NULL OR {keyword_clause}) \
             AND (?5 IS NULL OR a.category LIKE ?5 ESCAPE '\\') \
             AND (?6 IS NULL OR a.source = ?6)"
        );
        let body_join = "LEFT JOIN news_bodies b ON b.article_id = a.id \
             AND b.detail_type = CASE WHEN a.source = 'sina' THEN 'sina_content' ELSE 'cls_content' END";
        let total: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM news_articles a {body_join} {where_sql}"
                ),
                rusqlite::params![
                    &scope_key,
                    &from,
                    &to,
                    &keyword_value,
                    &category_pattern,
                    &source
                ],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let sql = format!(
            "SELECT a.id, a.rec_id, a.scope_key, a.title, a.published_at, a.summary, a.url, \
                    a.first_seen_at, a.last_seen_at, (b.content IS NOT NULL), \
                    a.category, a.importance, a.source, a.stocks_json \
             FROM news_articles a {body_join} {where_sql} \
             ORDER BY COALESCE(a.published_at, a.first_seen_at) DESC, a.id DESC \
             LIMIT ?7 OFFSET ?8"
        );
        let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(
                rusqlite::params![
                    &scope_key,
                    &from,
                    &to,
                    &keyword_value,
                    &category_pattern,
                    &source,
                    limit,
                    offset,
                ],
                |row| {
                    let id: i64 = row.get(0)?;
                    let rec_id: String = row.get(1)?;
                    let scope_key: String = row.get(2)?;
                    let title: String = row.get(3)?;
                    let published_at: Option<String> = row.get(4)?;
                    let summary: Option<String> = row.get(5)?;
                    let url: Option<String> = row.get(6)?;
                    let first_seen_at: String = row.get(7)?;
                    let last_seen_at: String = row.get(8)?;
                    let has_body: i64 = row.get(9)?;
                    let news_category: Option<String> = row.get(10)?;
                    let importance: i64 = row.get(11)?;
                    let source: String = row.get(12)?;
                    let stocks: Option<String> = row.get(13)?;
                    Ok(json!({
                        "id": id,
                        "rec_id": rec_id,
                        "source": source,
                        "category": telegraph_category_from_scope(&scope_key),
                        "news_category": news_category,
                        "importance": importance,
                        "title": title,
                        "published_at": published_at,
                        "summary": summary,
                        "url": url,
                        "first_seen_at": first_seen_at,
                        "last_seen_at": last_seen_at,
                        "has_body": has_body != 0,
                        "stocks": stocks_from_json_column(stocks),
                    }))
                },
            )
            .map_err(|error| error.to_string())?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|error| error.to_string())?);
        }
        Ok(json!({
            "items": items,
            "total": total,
            "limit": limit,
            "offset": offset,
        }))
    })
    .await;
    match outcome {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => ApiError::internal(error).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn telegraph_detail(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let article_id = match id.trim().parse::<i64>() {
        Ok(value) if value > 0 => value,
        _ => {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_article_id",
                "telegraph article id must be a positive integer",
            )
            .into_response();
        }
    };
    let path = state.store_handle().path().to_path_buf();
    let outcome = tokio::task::spawn_blocking(move || -> Result<Option<Value>, String> {
        let conn = readonly_db(&path)?;
        conn.query_row(
            "SELECT a.id, a.rec_id, a.scope_key, a.title, a.published_at, a.summary, a.url, \
                    a.first_seen_at, a.last_seen_at, b.content, b.fetched_at, \
                    a.category, a.importance, a.source, a.stocks_json \
             FROM news_articles a \
             LEFT JOIN news_bodies b ON b.article_id = a.id \
                  AND b.detail_type = CASE WHEN a.source = 'sina' THEN 'sina_content' ELSE 'cls_content' END \
             WHERE a.id = ?1 AND a.kind = 'telegraph' AND a.source IN ('cls', 'sina')",
            rusqlite::params![article_id],
            |row| {
                let id: i64 = row.get(0)?;
                let rec_id: String = row.get(1)?;
                let scope_key: String = row.get(2)?;
                let title: String = row.get(3)?;
                let published_at: Option<String> = row.get(4)?;
                let summary: Option<String> = row.get(5)?;
                let url: Option<String> = row.get(6)?;
                let first_seen_at: String = row.get(7)?;
                let last_seen_at: String = row.get(8)?;
                let content: Option<String> = row.get(9)?;
                let body_fetched_at: Option<String> = row.get(10)?;
                let news_category: Option<String> = row.get(11)?;
                let importance: i64 = row.get(12)?;
                let source: String = row.get(13)?;
                let stocks: Option<String> = row.get(14)?;
                Ok(json!({
                    "id": id,
                    "rec_id": rec_id,
                    "source": source,
                    "category": telegraph_category_from_scope(&scope_key),
                    "news_category": news_category,
                    "importance": importance,
                    "title": title,
                    "published_at": published_at,
                    "summary": summary,
                    "content": content,
                    "url": url,
                    "first_seen_at": first_seen_at,
                    "last_seen_at": last_seen_at,
                    "body_fetched_at": body_fetched_at,
                    "stocks": stocks_from_json_column(stocks),
                }))
            },
        )
        .optional()
        .map_err(|error| error.to_string())
    })
    .await;
    match outcome {
        Ok(Ok(Some(value))) => Json(value).into_response(),
        Ok(Ok(None)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "telegraph_not_found",
            format!("telegraph article {article_id} was not found"),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Read-only news/telegraph context for one decision trade date.
///
/// The decision rules never read this endpoint; it only links the operator
/// from the deterministic decision to news already stored locally. No external
/// model, no writes and no order path are involved.
#[derive(Debug, Deserialize)]
struct DecisionNewsQuery {
    date: Option<String>,
    limit: Option<i64>,
}

async fn decision_news(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<DecisionNewsQuery>,
) -> Response {
    let date = match query
        .date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match crate::api_decision::valid_date(raw) {
            Ok(value) => value,
            Err(error) => return error.into_response(),
        },
        None => crate::clock::shanghai_date(crate::clock::now_epoch()),
    };
    let limit = query.limit.unwrap_or(8).clamp(1, 30);
    let store = state.store_handle();
    let path = store.path().to_path_buf();
    if path == std::path::Path::new(":memory:") {
        let date_for_rows = date.clone();
        let rows = tokio::task::spawn_blocking(move || {
            store.list_news_page_range(
                None,
                None,
                Some(&date_for_rows),
                Some(&date_for_rows),
                limit,
                0,
            )
        })
        .await;
        return match rows {
            Ok(Ok(rows)) => {
                let items: Vec<Value> = rows
                    .into_iter()
                    .map(|row| {
                        json!({
                            "id": row.id,
                            "source": row.source,
                            "scope_key": row.scope_key,
                            "title": row.title,
                            "published_at": row.published_at,
                            "summary": row.summary,
                            "url": row.url,
                            "category": "",
                            "news_category": null,
                            "importance": 0,
                            "sentiment": null,
                            "kind": row.kind,
                            "has_body": false,
                        })
                    })
                    .collect();
                Json(json!({
                    "trade_date": date,
                    "items": items,
                    "total": items.len(),
                    "returned": items.len(),
                    "counts": { "by_category": [] },
                    "policy": {
                        "read_only": true,
                        "external_model": false,
                        "orders": false,
                        "note": "新闻/电报仅作为本地只读上下文展示，不参与规则计算、不改参数、不下单。",
                    },
                    "disclaimer": "新闻摘要来自本地已落库数据，仅作信息参考，不构成投资建议或交易指令。",
                }))
                .into_response()
            }
            Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
            Err(error) => ApiError::internal(error.to_string()).into_response(),
        };
    }
    let date_for_query = date.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let conn = readonly_db(&path)?;
        let day = "substr(COALESCE(a.published_at, a.first_seen_at), 1, 10)";
        let total: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM news_articles a WHERE {day} = ?1"),
                rusqlite::params![&date_for_query],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let sql = format!(
            "SELECT a.id, a.source, a.scope_key, a.title, a.published_at, a.summary, a.url, \
                    a.category, a.importance, a.sentiment, a.kind, \
                    EXISTS (SELECT 1 FROM news_bodies b WHERE b.article_id = a.id) \
             FROM news_articles a \
             WHERE {day} = ?1 \
             ORDER BY a.importance DESC, \
                      COALESCE(a.published_at, a.first_seen_at) DESC, a.id DESC \
             LIMIT ?2"
        );
        let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(rusqlite::params![&date_for_query, limit], |row| {
                let source: String = row.get(1)?;
                let scope_key: String = row.get(2)?;
                let category: Option<String> = row.get(7)?;
                let importance: i64 = row.get(8)?;
                let sentiment: Option<i64> = row.get(9)?;
                let has_body: i64 = row.get(11)?;
                let cls_category = if source == "cls" {
                    telegraph_category_from_scope(&scope_key)
                } else {
                    String::new()
                };
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "source": source,
                    "scope_key": scope_key,
                    "title": row.get::<_, String>(3)?,
                    "published_at": row.get::<_, Option<String>>(4)?,
                    "summary": row.get::<_, Option<String>>(5)?,
                    "url": row.get::<_, Option<String>>(6)?,
                    "category": cls_category,
                    "news_category": category,
                    "importance": importance,
                    "sentiment": sentiment,
                    "kind": row.get::<_, String>(10)?,
                    "has_body": has_body != 0,
                }))
            })
            .map_err(|error| error.to_string())?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|error| error.to_string())?);
        }
        let mut count_statement = conn
            .prepare(&format!(
                "SELECT COALESCE(a.category, '未分类'), COUNT(*) \
                 FROM news_articles a WHERE {day} = ?1 \
                 GROUP BY 1 ORDER BY 2 DESC, 1 ASC LIMIT 12"
            ))
            .map_err(|error| error.to_string())?;
        let counts = count_statement
            .query_map(rusqlite::params![&date_for_query], |row| {
                Ok(json!({
                    "category": row.get::<_, String>(0)?,
                    "count": row.get::<_, i64>(1)?,
                }))
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        Ok(json!({
            "trade_date": date_for_query,
            "items": items,
            "total": total,
            "returned": items.len(),
            "counts": { "by_category": counts },
            "policy": {
                "read_only": true,
                "external_model": false,
                "orders": false,
                "note": "新闻/电报仅作为本地只读上下文展示，不参与规则计算、不改参数、不下单。",
            },
            "disclaimer": "新闻摘要来自本地已落库数据，仅作信息参考，不构成投资建议或交易指令。",
        }))
    })
    .await;
    match outcome {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => ApiError::internal(error).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Live Cailianshe 7×24 telegraph page proxied through the embedded gateway.
async fn telegraph(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Query(query): Query<TelegraphQuery>,
) -> Response {
    let mut params = json!({
        "category": query.category.unwrap_or_default(),
        "rn": query.rn.unwrap_or(20),
    });
    if let Some(last_time) = query.last_time {
        if let Some(object) = params.as_object_mut() {
            object.insert("last_time".to_owned(), json!(last_time));
        }
    }
    match state.gateway().call("news.cls_telegraph", params).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => (error.status, Json(json!({"error": error.detail()}))).into_response(),
    }
}

/// Creates one disabled task per home tab and enabled news channel.
///
/// Explicit operator action rather than a startup side effect: seeding 8 home
/// tabs plus up to 84 channels would otherwise turn a first launch into a
/// large, unattended crawl. Existing scopes are skipped by `scope_key`.
async fn seed_news_tasks(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    let store = state.store_handle();
    let outcome = tokio::task::spawn_blocking(move || -> Result<Value, StoreError> {
        let channels = store.list_news_channels(true)?;
        let mut scopes = home_scopes();
        scopes.extend(channel_scopes(
            channels.iter().map(|channel| channel.channel_id),
        ));
        scopes.push(NewsScope::ClsTelegraph {
            category: String::new(),
        });
        scopes.push(NewsScope::SinaLive);
        let tasks = store.list_tasks()?;
        let existing: HashSet<String> = tasks
            .iter()
            .filter_map(|task| {
                scope_from_params(&task.dataset, &task.method, &task.params)
                    .ok()
                    .flatten()
                    .map(|scope| scope.scope_key())
            })
            .collect();
        let mut created = Vec::new();
        let mut skipped = Vec::new();
        for scope in scopes {
            let key = scope.scope_key();
            if existing.contains(&key) {
                skipped.push(key);
                continue;
            }
            let is_public_news =
                matches!(scope, NewsScope::ClsTelegraph { .. } | NewsScope::SinaLive);
            let port = if is_public_news { 443 } else { 7615 };
            let mut task = NewTask::new(
                format!("news {key}"),
                port,
                scope.dataset(),
                scope.method(),
                json!({"news_scope": scope_json(&scope)}),
                CollectionMode::Incremental,
            );
            if is_public_news {
                task.max_pages = Some(5);
                task.schedule_kind = "interval".to_owned();
                task.schedule_expr = Some("5m".to_owned());
            } else {
                task.max_pages = Some(20);
                task.schedule_kind = "manual".to_owned();
            }
            let id = store.create_task(&task)?;
            store.set_task_enabled(id, false)?;
            created.push(json!({"id": id, "scope_key": key}));
        }
        Ok(json!({
            "created": created,
            "skipped": skipped,
            "enabled_channels": channels.len(),
        }))
    })
    .await;
    match outcome {
        Ok(Ok(report)) => {
            let actor = require_actor();
            audit(
                &state,
                &actor,
                "news.seed",
                "collection_tasks",
                report.clone(),
                None,
            );
            Json(report).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

// —— 分类 ——

async fn list_categories(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let loaded = tokio::task::spawn_blocking(move || store.list_categories()).await;
    match loaded {
        Ok(Ok(categories)) => {
            let items: Vec<Value> = categories
                .into_iter()
                .map(|category| {
                    json!({
                        "code": category.code,
                        "parent": category.parent,
                        "name": category.name,
                        "level": category.level,
                        "applies_to": category.applies_to,
                    })
                })
                .collect();
            Json(json!({ "items": items })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn classification_stats(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let loaded = tokio::task::spawn_blocking(move || store.classification_stats()).await;
    match loaded {
        Ok(Ok(stats)) => {
            let unclassified = stats
                .iter()
                .find(|(bucket, _)| bucket == "<unclassified>")
                .map(|(_, count)| *count)
                .unwrap_or(0);
            let buckets: Vec<Value> = stats
                .into_iter()
                .map(|(category, count)| json!({ "category": category, "count": count }))
                .collect();
            Json(json!({ "buckets": buckets, "unclassified": unclassified })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct ClassifyRequest {
    limit: Option<i64>,
    /// Re-runs rows that already carry a category. Needed after a rule change;
    /// without it a version bump would only affect new articles.
    all: Option<bool>,
}

/// Classifies one batch and reports what is left.
///
/// Bounded on purpose: a first pass over a year of history is hundreds of
/// thousands of rows, and one request that runs for minutes will be killed by
/// the client long before it answers. Callers loop until `remaining` is zero.
async fn classify_news(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(request): Json<ClassifyRequest>,
) -> Response {
    let limit = request.limit.unwrap_or(1_000).clamp(1, 20_000);
    let all = request.all.unwrap_or(false);
    let store = state.store_handle();
    let run = tokio::task::spawn_blocking(move || -> Result<Value, etdx_store::StoreError> {
        // Shared with the post-collection hook: one implementation, so a rule
        // change reaches both paths.
        let summary = crate::classify::classify_pending(&store, limit, all)?;
        let mut payload = serde_json::to_value(&summary)?;
        if let Some(map) = payload.as_object_mut() {
            map.insert(
                "rule_version".to_owned(),
                json!(crate::classify::RULE_VERSION),
            );
        }
        Ok(payload)
    })
    .await;
    match run {
        Ok(Ok(payload)) => {
            let actor = crate::server::require_actor();
            audit(
                &state,
                &actor,
                "news.classify",
                "news_articles",
                payload.clone(),
                None,
            );
            Json(payload).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

// —— 新闻渠道 ——

async fn list_news_channels(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || store.list_news_channels(false)).await {
        Ok(Ok(channels)) => {
            // The channel table is keyed by (source, channel_id), so the JSON
            // keeps both and adds a stable `key` the UI can use for React lists.
            let items: Vec<Value> = channels
                .into_iter()
                .map(|channel| {
                    json!({
                        "key": format!("{}/{}", channel.source, channel.channel_id),
                        "source": channel.source,
                        "channel_id": channel.channel_id,
                        "name": channel.name,
                        "group_name": channel.group_name,
                        "enabled": channel.enabled,
                        "updated_at": channel.updated_at,
                    })
                })
                .collect();
            Json(json!({ "items": items })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct ChannelRequest {
    source: String,
    channel_id: i64,
    name: String,
    #[serde(default)]
    group_name: Option<String>,
    #[serde(default = "default_enabled")]
    enabled: bool,
}

fn default_enabled() -> bool {
    true
}

async fn upsert_news_channel(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<ChannelRequest>,
) -> Response {
    let source = body.source.trim().to_owned();
    let name = body.name.trim().to_owned();
    if source.is_empty() || name.is_empty() {
        return ApiError::bad_request("source 与 name 不能为空").into_response();
    }
    let store = state.store_handle();
    let group = body.group_name.clone();
    let channel_id = body.channel_id;
    let enabled = body.enabled;
    let created = tokio::task::spawn_blocking(move || {
        store.upsert_news_channel(&source, channel_id, &name, group.as_deref(), enabled)
    })
    .await;
    match created {
        Ok(Ok(())) => {
            audit(
                &state,
                &require_actor(),
                "news.channel.upsert",
                &format!("news_channels/{}/{}", body.source, body.channel_id),
                json!({ "source": body.source, "channel_id": body.channel_id, "enabled": enabled }),
                None,
            );
            Json(json!({
                "source": body.source,
                "channel_id": body.channel_id,
                "enabled": enabled,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::bad_request(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct ToggleChannelRequest {
    enabled: bool,
}

async fn toggle_news_channel(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path((source, channel_id)): Path<(String, i64)>,
    Json(body): Json<ToggleChannelRequest>,
) -> Response {
    let store = state.store_handle();
    let lookup = (source.clone(), channel_id);
    // The store only exposes an upsert, so read the row first and reuse its
    // name/group: toggling must never invent a channel that does not exist.
    let current = tokio::task::spawn_blocking(move || store.list_news_channels(false)).await;
    let existing = match current {
        Ok(Ok(channels)) => channels
            .into_iter()
            .find(|channel| channel.source == lookup.0 && channel.channel_id == lookup.1),
        Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let Some(channel) = existing else {
        return ApiError::new(
            StatusCode::NOT_FOUND,
            "channel_not_found",
            format!("news channel {source}/{channel_id} does not exist"),
        )
        .into_response();
    };
    let store = state.store_handle();
    let name = channel.name.clone();
    let group = channel.group_name.clone();
    let enabled = body.enabled;
    let source_for_write = source.clone();
    let written = tokio::task::spawn_blocking(move || {
        store.upsert_news_channel(
            &source_for_write,
            channel_id,
            &name,
            group.as_deref(),
            enabled,
        )
    })
    .await;
    match written {
        Ok(Ok(())) => {
            audit(
                &state,
                &require_actor(),
                "news.channel.toggle",
                &format!("news_channels/{source}/{channel_id}"),
                json!({ "enabled": enabled }),
                None,
            );
            Json(json!({ "source": source, "channel_id": channel_id, "enabled": enabled }))
                .into_response()
        }
        Ok(Err(error)) => ApiError::bad_request(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn delete_news_channel(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path((source, channel_id)): Path<(String, i64)>,
) -> Response {
    let store = state.store_handle();
    let source_for_write = source.clone();
    match tokio::task::spawn_blocking(move || {
        store.delete_news_channel(&source_for_write, channel_id)
    })
    .await
    {
        Ok(Ok(true)) => {
            audit(
                &state,
                &require_actor(),
                "news.channel.delete",
                &format!("news_channels/{source}/{channel_id}"),
                json!({}),
                None,
            );
            Json(json!({ "source": source, "channel_id": channel_id, "deleted": true }))
                .into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "channel_not_found",
            format!("news channel {source}/{channel_id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

// —— SQL 探索台 ——

#[derive(Debug, Deserialize)]
struct SqlRequest {
    sql: String,
}

#[derive(Debug, Deserialize)]
struct SchemaQuery {
    /// Bypass the 60s cache (used by the "刷新结构" button).
    #[serde(default)]
    refresh: bool,
}

async fn sql_schema(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<SchemaQuery>,
) -> Response {
    let path = state.store().path().to_path_buf();
    if !query.refresh {
        if let Some(cached) = cached_schema() {
            return Json(cached).into_response();
        }
    }
    match tokio::task::spawn_blocking(move || read_schema(&path)).await {
        Ok(Ok(tables)) => {
            let body = json!({ "tables": tables });
            store_schema(&body);
            Json(body).into_response()
        }
        Ok(Err(message)) => ApiError::internal(message).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn run_sql(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<SqlRequest>,
) -> Response {
    let statement = body.sql.trim().trim_end_matches(';').trim().to_owned();
    if statement.is_empty() {
        return ApiError::bad_request("SQL 不能为空").into_response();
    }
    if statement.contains(';') {
        return ApiError::bad_request("仅支持单条只读查询").into_response();
    }
    let lowered = statement.to_ascii_lowercase();
    let allowed = ["select", "with", "explain"]
        .iter()
        .any(|prefix| lowered.starts_with(prefix));
    if !allowed {
        return ApiError::bad_request("仅支持 SELECT / WITH / EXPLAIN 只读查询").into_response();
    }

    let path = state.store().path().to_path_buf();
    let audit_sql = statement.chars().take(500).collect::<String>();
    let result = tokio::task::spawn_blocking(move || execute_readonly(&path, &statement)).await;
    match result {
        Ok(Ok(outcome)) => {
            audit(
                &state,
                &require_actor(),
                "sql.query",
                "console.db",
                json!({ "sql": audit_sql, "rows": outcome.rows_returned }),
                None,
            );
            Json(json!({
                "columns": outcome.columns,
                "rows": outcome.rows,
                "rows_returned": outcome.rows_returned,
                "truncated": outcome.truncated,
                "elapsed_ms": outcome.elapsed_ms,
            }))
            .into_response()
        }
        Ok(Err(SqlError::Timeout)) => ApiError::new(
            StatusCode::REQUEST_TIMEOUT,
            "sql_timeout",
            "查询超过 5 秒已中断",
        )
        .with_hint("缩小时间范围或加 LIMIT 后重试")
        .into_response(),
        Ok(Err(SqlError::Rejected(message))) => ApiError::bad_request(message).into_response(),
        Ok(Err(SqlError::Sqlite(message))) => ApiError::bad_request(message).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

struct SqlOutcome {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    rows_returned: usize,
    truncated: bool,
    elapsed_ms: u64,
}

enum SqlError {
    Timeout,
    Rejected(String),
    Sqlite(String),
}

fn execute_readonly(path: &PathBuf, sql: &str) -> Result<SqlOutcome, SqlError> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| SqlError::Sqlite(error.to_string()))?;
    // The open flags already make writes impossible at the engine level; this
    // adds a wall-clock ceiling so a pathological query cannot hold the file.
    let interrupt = connection.get_interrupt_handle();
    let deadline = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = Arc::clone(&deadline);
    let watchdog = std::thread::spawn(move || {
        let started = Instant::now();
        while started.elapsed() < SQL_TIMEOUT {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        interrupt.interrupt();
    });

    let started = Instant::now();
    let outcome = (|| -> Result<SqlOutcome, SqlError> {
        let mut statement = connection
            .prepare(sql)
            .map_err(|error| SqlError::Sqlite(error.to_string()))?;
        let columns = statement
            .column_names()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut cursor = statement
            .query([])
            .map_err(|error| SqlError::Sqlite(error.to_string()))?;
        let mut rows = Vec::new();
        let mut truncated = false;
        loop {
            let row = match cursor.next() {
                Ok(Some(row)) => row,
                Ok(None) => break,
                Err(error) => return Err(SqlError::Sqlite(error.to_string())),
            };
            if rows.len() >= SQL_MAX_ROWS {
                truncated = true;
                break;
            }
            let mut cells = Vec::with_capacity(columns.len());
            for index in 0..columns.len() {
                let value = row
                    .get_ref(index)
                    .map_err(|error| SqlError::Sqlite(error.to_string()))?;
                cells.push(json_cell(value));
            }
            rows.push(cells);
        }
        Ok(SqlOutcome {
            rows_returned: rows.len(),
            columns,
            rows,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    })();

    deadline.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = watchdog.join();

    match outcome {
        Err(SqlError::Sqlite(message)) if message.contains("interrupted") => Err(SqlError::Timeout),
        Err(SqlError::Sqlite(message)) if message.contains("readonly") => Err(SqlError::Rejected(
            "数据库以只读方式打开，写语句被拒绝".to_owned(),
        )),
        other => other,
    }
}

fn json_cell(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(bytes) => {
            let text = String::from_utf8_lossy(bytes);
            if text.len() > SQL_MAX_CELL_BYTES {
                json!(format!(
                    "{}…",
                    &text[..truncate_boundary(&text, SQL_MAX_CELL_BYTES)]
                ))
            } else {
                json!(text.as_ref())
            }
        }
        ValueRef::Blob(bytes) => json!(format!("<blob {} bytes>", bytes.len())),
    }
}

/// Slice position that does not split a UTF-8 code point.
fn truncate_boundary(text: &str, limit: usize) -> usize {
    let mut end = limit.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn read_schema(path: &PathBuf) -> Result<Vec<Value>, String> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| error.to_string())?;
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .map_err(|error| error.to_string())?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;

    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        let mut info = connection
            .prepare("SELECT name, type FROM pragma_table_info(?1)")
            .map_err(|error| error.to_string())?;
        let columns = info
            .query_map([&name], |row| {
                Ok(json!({
                    "name": row.get::<_, String>(0)?,
                    "type": row.get::<_, String>(1)?,
                }))
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        tables.push(json!({ "name": name, "columns": columns }));
    }
    Ok(tables)
}

fn schema_cache() -> &'static std::sync::Mutex<Option<(Instant, Value)>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(Instant, Value)>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

fn cached_schema() -> Option<Value> {
    let guard = schema_cache().lock().ok()?;
    let (stamp, body) = guard.as_ref()?;
    (stamp.elapsed() < SCHEMA_CACHE_TTL).then(|| body.clone())
}

fn store_schema(body: &Value) {
    if let Ok(mut guard) = schema_cache().lock() {
        *guard = Some((Instant::now(), body.clone()));
    }
}

// —— 备份与恢复 ——

/// Backups sit next to the database, so a portable directory carries them
/// along. `Store::backup_to` creates the directory on demand; the read side
/// still has to tolerate it not existing yet.
pub(crate) fn backups_dir(db: &FsPath) -> PathBuf {
    db.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), FsPath::to_path_buf)
        .join("backups")
}

/// Restricts a backup to one plain file name inside the backup directory.
///
/// Both create and restore go through this: accepting a path would let a
/// request read or overwrite arbitrary files, which matters even for a
/// localhost console because the SQL explorer already proves requests are not
/// trusted input.
fn backup_file_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("备份文件名不能为空"));
    }
    if name.len() > 128
        || name.starts_with('.')
        || name.contains('/')
        || name.contains('\\')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApiError::bad_request(
            "备份文件名只能包含字母、数字、-、_、.，且不能是路径",
        ));
    }
    Ok(if name.ends_with(".db") {
        name.to_owned()
    } else {
        format!("{name}.db")
    })
}

#[derive(Debug, Deserialize)]
struct BackupRequest {
    /// Optional label; a timestamped `console-<epoch>.db` is used when absent.
    name: Option<String>,
}

async fn create_backup(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<BackupRequest>,
) -> Response {
    let fallback = format!("console-{}.db", crate::clock::now_epoch());
    let requested = request.name.as_deref().unwrap_or(fallback.as_str());
    let name = match backup_file_name(requested) {
        Ok(name) => name,
        Err(error) => return error.into_response(),
    };
    let target = backups_dir(state.store().path()).join(&name);
    let store = state.store_handle();
    let write_to = target.clone();
    let written = tokio::task::spawn_blocking(move || store.backup_to(&write_to)).await;
    match written {
        Ok(Ok(())) => {
            let bytes = std::fs::metadata(&target).map(|meta| meta.len()).ok();
            let body = json!({
                "name": name,
                "path": target.display().to_string(),
                "bytes": bytes,
            });
            audit(
                &state,
                &require_actor(),
                "db.backup",
                &target.display().to_string(),
                body.clone(),
                None,
            );
            Json(body).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn list_backups(State(state): State<Arc<ConsoleState>>) -> Response {
    let directory = backups_dir(state.store().path());
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        // An untouched install has no backup directory; that is an empty list,
        // not an error the UI has to explain away.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Json(json!({
                "directory": directory.display().to_string(),
                "backups": [],
            }))
            .into_response();
        }
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let mut backups: Vec<Value> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("db") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|stamp| stamp.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |delta| delta.as_secs() as i64);
        backups.push(json!({
            "name": entry.file_name().to_string_lossy(),
            "bytes": meta.len(),
            "modified": modified,
        }));
    }
    backups.sort_by(|left, right| right["modified"].as_i64().cmp(&left["modified"].as_i64()));
    Json(json!({
        "directory": directory.display().to_string(),
        "backups": backups,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct RestoreRequest {
    file: String,
}

/// Restores a named backup over the live database.
///
/// The pre-restore snapshot is unconditional: a restore is the one operation
/// that can destroy an afternoon of collection with a single click, and the
/// operator may pick the wrong file. Runs are refused while collection is
/// active because replacing the file under a writer would leave the engine
/// writing into a database nobody will read again.
async fn restore_backup(
    State(state): State<Arc<ConsoleState>>,
    Json(request): Json<RestoreRequest>,
) -> Response {
    let active = state.runs().active_tasks();
    if active > 0 {
        return ApiError::new(
            StatusCode::CONFLICT,
            "collection_active",
            format!("仍有 {active} 个采集任务在运行，请停止后再恢复"),
        )
        .with_hint("到「采集」页暂停套餐，或等当前运行结束后再恢复")
        .into_response();
    }
    let name = match backup_file_name(&request.file) {
        Ok(name) => name,
        Err(error) => return error.into_response(),
    };
    let directory = backups_dir(state.store().path());
    let source = directory.join(&name);
    if !source.is_file() {
        return ApiError::bad_request(format!("备份不存在：{name}")).into_response();
    }
    let safety = directory.join(format!(
        "console-before-restore-{}.db",
        crate::clock::now_epoch()
    ));
    let target = state.store().path().to_path_buf();
    let store = state.store_handle();
    let restore_from = source.clone();
    let snapshot = safety.clone();
    let restore_target = target.clone();
    let restored = tokio::task::spawn_blocking(move || -> Result<(), StoreError> {
        store.backup_to(&snapshot)?;
        Store::restore_database(&restore_from, &restore_target)?;
        Ok(())
    })
    .await;
    match restored {
        Ok(Ok(())) => {
            let body = json!({
                "restored": name,
                "safety": safety.display().to_string(),
                // Connections already in the pool keep their old pages until
                // reopened, so the operator should restart to see the restored
                // data everywhere.
                "restart_recommended": true,
            });
            audit(
                &state,
                &require_actor(),
                "db.restore",
                &target.display().to_string(),
                body.clone(),
                None,
            );
            Json(body).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn backup_names_stay_inside_the_backup_directory() {
        assert_eq!(backup_file_name("nightly").unwrap(), "nightly.db");
        assert_eq!(backup_file_name("console-1.db").unwrap(), "console-1.db");
        for bad in ["", "  ", "../etc/passwd", "a/b", "a\\b", ".hidden", "a b"] {
            assert!(backup_file_name(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn telegraph_history_and_detail_return_persisted_stocks() {
        use axum::body::{to_bytes, Body};
        use axum::http::Request;
        use etdx_store::model::NewsStock;
        use etdx_store::NewsArticleInput;
        use tower::ServiceExt;

        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "etdx-console-telegraph-stocks-{}-{nanos}.db",
            std::process::id()
        ));
        let store = Arc::new(Store::open(&path).unwrap());
        let mut article = NewsArticleInput::new(
            "news.market",
            "cls",
            "telegraph",
            "news:cls:all",
            "telegraph",
            "2569100",
            "2569100",
            "带个股标签的电报",
        );
        article.published_at = Some("2026-12-22 10:00:00".to_owned());
        article.summary = Some("摘要".to_owned());
        article.stocks = vec![
            NewsStock {
                code: "sh600519".to_owned(),
                name: "贵州茅台".to_owned(),
                change_percent: Some(1.25),
            },
            NewsStock {
                code: "tsla".to_owned(),
                name: "特斯拉".to_owned(),
                change_percent: None,
            },
        ];
        let id = store.upsert_news_article(&article).unwrap();

        let state = crate::server::test_console_state(Arc::clone(&store));
        let history = Request::builder()
            .method("GET")
            .uri("/api/news/telegraph/history?source=cls&limit=10")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(Arc::clone(&state))
            .oneshot(history)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["items"][0]["stocks"][0]["code"], "sh600519");
        assert_eq!(payload["items"][0]["stocks"][0]["name"], "贵州茅台");
        assert_eq!(payload["items"][0]["stocks"][0]["change_percent"], 1.25);
        assert_eq!(payload["items"][0]["stocks"][1]["code"], "tsla");
        assert_eq!(
            payload["items"][0]["stocks"][1]["change_percent"],
            Value::Null
        );

        let detail = Request::builder()
            .method("GET")
            .uri(format!("/api/news/telegraph/{id}"))
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(Arc::clone(&state))
            .oneshot(detail)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            payload["stocks"],
            serde_json::to_value(&article.stocks).unwrap()
        );

        drop(state);
        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[tokio::test]
    async fn decision_news_links_same_day_articles_read_only() {
        use axum::body::{to_bytes, Body};
        use axum::http::Request;
        use etdx_store::{Classification, NewsArticleInput};
        use tower::ServiceExt;

        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "etdx-console-decision-news-{}-{nanos}.db",
            std::process::id()
        ));
        let store = Arc::new(Store::open(&path).unwrap());
        let mut telegraph = NewsArticleInput::new(
            "news.market",
            "cls",
            "telegraph",
            "news:cls:red",
            "telegraph",
            "2569001",
            "2569001",
            "半导体产业链电报",
        );
        telegraph.published_at = Some("2026-12-22 10:00:00".to_owned());
        telegraph.summary = Some("摘要".to_owned());
        let first = store.upsert_news_article(&telegraph).unwrap();
        let mut tdx = NewsArticleInput::new(
            "news.home",
            "tdx",
            "home",
            "news:home:1",
            "news",
            "home-1",
            "home-1",
            "普通快讯",
        );
        tdx.published_at = Some("2026-12-22 09:00:00".to_owned());
        let second = store.upsert_news_article(&tdx).unwrap();
        store
            .apply_classification(
                &Classification {
                    article_id: first,
                    category: "news.macro.data".to_owned(),
                    importance: 2,
                    sentiment: None,
                    confidence: 0.9,
                    tags: vec![],
                },
                "rule:v1",
            )
            .unwrap();
        let state = crate::server::test_console_state(Arc::clone(&store));

        let request = Request::builder()
            .method("GET")
            .uri("/api/decision/news?date=2026-12-22&limit=8")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(state).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["trade_date"], "2026-12-22");
        assert_eq!(payload["total"], 2);
        assert_eq!(payload["items"][0]["id"], first);
        assert_eq!(payload["items"][0]["category"], "red");
        assert_eq!(payload["items"][0]["news_category"], "news.macro.data");
        assert_eq!(payload["items"][0]["importance"], 2);
        assert_eq!(payload["items"][1]["id"], second);
        assert_eq!(payload["policy"]["read_only"], true);
        assert_eq!(payload["policy"]["external_model"], false);
        assert_eq!(payload["policy"]["orders"], false);
        assert!(payload["counts"]["by_category"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["category"] == "news.macro.data" && item["count"] == 1));

        let bad = Request::builder()
            .method("GET")
            .uri("/api/decision/news?date=2026-02-30")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        let response = crate::server::router(crate::server::test_console_state(Arc::clone(&store)))
            .oneshot(bad)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
