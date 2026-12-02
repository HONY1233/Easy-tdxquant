//! Page loop that turns paginated 7615 news responses into stored articles.

use std::collections::HashSet;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eltdx_store::{NewsArticleInput, Store, StoreError};
use serde_json::{json, Value};
use thiserror::Error;

use crate::news::{decide_page, parse_news_page, NewsScope, StopReason, NEWS_SOURCE};

/// Async RPC boundary so the page loop can be tested without a live gateway.
///
/// The console binary implements this for the gateway handle once it owns a
/// running data plane; tests use a deterministic mock.
pub trait NewsRpc {
    fn call(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send;
}

#[derive(Debug, Clone)]
pub struct NewsRunOptions {
    pub page_size: i64,
    pub max_pages: i64,
    pub start_page: i64,
    /// Explicit watermark; when absent the stored dataset watermark is used.
    pub watermark: Option<String>,
    pub run_id: Option<i64>,
    /// Write the highest published timestamp back to `dataset_state`.
    pub advance_watermark: bool,
    /// Persist per-page checkpoints so a paused/failed run can continue.
    pub save_checkpoints: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub pause: Option<Arc<AtomicBool>>,
    /// Fetch article bodies only when a confirmed detail type is configured.
    pub body: Option<NewsBodyOptions>,
}

#[derive(Debug, Clone)]
pub struct NewsBodyOptions {
    pub detail_type: String,
}

impl Default for NewsRunOptions {
    fn default() -> Self {
        Self {
            page_size: 50,
            max_pages: 20,
            start_page: 1,
            watermark: None,
            run_id: None,
            advance_watermark: true,
            save_checkpoints: false,
            cancel: None,
            pause: None,
            body: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsRunReport {
    pub scope_key: String,
    pub pages: i64,
    pub items: usize,
    pub skipped: usize,
    pub inserted: usize,
    pub refreshed: usize,
    pub bodies: usize,
    pub body_failures: usize,
    pub stop_reason: StopReason,
    pub watermark_after: Option<String>,
    pub watermark_advanced: bool,
}

#[derive(Debug, Error)]
pub enum NewsCollectError {
    #[error("news storage error: {0}")]
    Store(#[from] StoreError),
    #[error("news rpc error: {0}")]
    Rpc(String),
}

/// Fetch pages for one news scope until it is fully seen, empty, or reaches the
/// page cap. The watermark only advances when pagination finished naturally, so
/// a capped run can resume without skipping the remaining pages.
pub async fn collect_news_scope<R: NewsRpc + ?Sized>(
    store: &Store,
    rpc: &R,
    scope: &NewsScope,
    options: &NewsRunOptions,
) -> Result<NewsRunReport, NewsCollectError> {
    let scope_key = scope.scope_key();
    let watermark = if scope.watermarkable() {
        match &options.watermark {
            Some(value) => Some(value.clone()),
            None => store
                .get_dataset_state(scope.dataset(), &scope_key)?
                .and_then(|state| state.watermark),
        }
    } else {
        None
    };
    let mut existing_keys: HashSet<String> = store
        .list_news_keys(NEWS_SOURCE, &scope_key)?
        .into_iter()
        .collect();
    let max_pages = options.max_pages.max(1);
    let start_page = options.start_page.max(1);
    let mut page = start_page;
    let mut pages = 0_i64;
    let mut items = 0_usize;
    let mut skipped = 0_usize;
    let mut inserted = 0_usize;
    let mut refreshed = 0_usize;
    let mut bodies = 0_usize;
    let mut body_failures = 0_usize;
    let mut watermark_after = watermark.clone();
    let stop_reason;

    loop {
        if options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            stop_reason = StopReason::Cancelled;
            break;
        }
        if options
            .pause
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            stop_reason = StopReason::Paused;
            break;
        }
        let response = rpc
            .call(scope.method(), scope.params(page, options.page_size))
            .await
            .map_err(NewsCollectError::Rpc)?;
        let parsed = parse_news_page(scope, &response, options.run_id);
        let decision = decide_page(
            page,
            max_pages,
            &parsed.items,
            &existing_keys,
            watermark.as_deref(),
        );

        pages += 1;
        items += parsed.items.len();
        skipped += parsed.skipped;
        for article in &parsed.items {
            let is_new = !existing_keys.contains(&article.article_key);
            let article_id = store.upsert_news_article(article)?;
            if let Some(body) = options.body.as_ref() {
                if !body.detail_type.trim().is_empty()
                    && store
                        .get_news_body(article_id, &body.detail_type)?
                        .is_none()
                {
                    match fetch_body(rpc, &body.detail_type, &article.rec_id).await {
                        Ok(Some(content)) => {
                            store.upsert_news_body(
                                article_id,
                                &body.detail_type,
                                &content,
                                None,
                                options.run_id,
                            )?;
                            bodies += 1;
                        }
                        Ok(None) => body_failures += 1,
                        Err(_) => body_failures += 1,
                    }
                }
            }
            if is_new {
                inserted += 1;
                existing_keys.insert(article.article_key.clone());
            } else {
                refreshed += 1;
            }
            watermark_after = latest_published(watermark_after, article);
        }

        if options.save_checkpoints {
            if let Some(run_id) = options.run_id {
                store.save_checkpoint(
                    run_id,
                    &scope_key,
                    &json!({ "page": page }),
                    "running",
                    items as i64,
                )?;
            }
        }

        if decision.stop {
            stop_reason = if !scope.paginated() && decision.reason == StopReason::MaxPages {
                StopReason::SinglePage
            } else {
                decision.reason
            };
            break;
        }
        if !scope.paginated() {
            stop_reason = StopReason::SinglePage;
            break;
        }
        page += 1;
    }

    let mut watermark_advanced = false;
    if options.advance_watermark
        && scope.watermarkable()
        && !matches!(
            stop_reason,
            StopReason::MaxPages | StopReason::Cancelled | StopReason::Paused
        )
        && options.run_id.is_some()
        && watermark_after.as_deref() != watermark.as_deref()
    {
        if let (Some(run_id), Some(value)) = (options.run_id, watermark_after.as_deref()) {
            store.advance_watermark(scope.dataset(), &scope_key, value, run_id)?;
            watermark_advanced = true;
        }
    }

    if options.save_checkpoints {
        if let Some(run_id) = options.run_id {
            let status = match stop_reason {
                StopReason::Cancelled => "cancelled",
                StopReason::Paused => "paused",
                StopReason::MaxPages => "running",
                _ => "success",
            };
            store.save_checkpoint(
                run_id,
                &scope_key,
                &json!({ "page": page, "stop": format!("{stop_reason:?}") }),
                status,
                items as i64,
            )?;
        }
    }

    Ok(NewsRunReport {
        scope_key,
        pages,
        items,
        skipped,
        inserted,
        refreshed,
        bodies,
        body_failures,
        stop_reason,
        watermark_after,
        watermark_advanced,
    })
}

/// Reads one article body. `None` means the response had no visible text, not
/// that the request failed — the caller counts both, but they are different
/// enough to keep the types apart.
async fn fetch_body<R: NewsRpc + ?Sized>(
    rpc: &R,
    detail_type: &str,
    record_id: &str,
) -> Result<Option<String>, String> {
    let response = rpc
        .call("f10.detail", json!([detail_type, record_id]))
        .await?;
    Ok(detail_text(&response))
}

fn detail_text(response: &Value) -> Option<String> {
    let rows = response
        .get("result_sets")
        .and_then(Value::as_array)
        .and_then(|sets| sets.first())
        .and_then(|set| set.get("rows"))
        .and_then(Value::as_array)
        .or_else(|| response.get("rows").and_then(Value::as_array))?;
    let row = rows.first()?.as_object()?;
    ["Txt", "txt", "Content", "content"]
        .iter()
        .find_map(|key| row.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn latest_published(current: Option<String>, article: &NewsArticleInput) -> Option<String> {
    let Some(published) = article.published_at.as_deref() else {
        return current;
    };
    match current {
        Some(value) if value.as_str() >= published => Some(value),
        _ => Some(published.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use eltdx_store::{CollectionMode, NewTask, RunStart, Store};
    use serde_json::{json, Value};

    use super::*;

    struct MockRpc {
        pages: Vec<Value>,
        calls: Mutex<usize>,
    }

    impl MockRpc {
        fn new(pages: Vec<Value>) -> Self {
            Self {
                pages,
                calls: Mutex::new(0),
            }
        }

        fn call_count(&self) -> Result<usize, String> {
            self.calls
                .lock()
                .map(|calls| *calls)
                .map_err(|_| "mock lock poisoned".to_owned())
        }
    }

    impl NewsRpc for MockRpc {
        async fn call(&self, _method: &str, _params: Value) -> Result<Value, String> {
            let index = {
                let mut calls = self
                    .calls
                    .lock()
                    .map_err(|_| "mock lock poisoned".to_owned())?;
                let index = *calls;
                *calls += 1;
                index
            };
            self.pages
                .get(index)
                .cloned()
                .ok_or_else(|| "no more mock pages".to_owned())
        }
    }

    struct BodyMock {
        pages: Vec<Value>,
        calls: Mutex<usize>,
        body_calls: Mutex<usize>,
    }

    impl BodyMock {
        fn new(pages: Vec<Value>) -> Self {
            Self {
                pages,
                calls: Mutex::new(0),
                body_calls: Mutex::new(0),
            }
        }
    }

    impl NewsRpc for BodyMock {
        async fn call(&self, method: &str, _params: Value) -> Result<Value, String> {
            if method == "f10.detail" {
                *self
                    .body_calls
                    .lock()
                    .map_err(|_| "mock lock poisoned".to_owned())? += 1;
                return Ok(json!({"rows": [{"Title": "标题", "Txt": "正文"}]}));
            }
            let index = {
                let mut calls = self
                    .calls
                    .lock()
                    .map_err(|_| "mock lock poisoned".to_owned())?;
                let index = *calls;
                *calls += 1;
                index
            };
            self.pages
                .get(index)
                .cloned()
                .ok_or_else(|| "no more mock pages".to_owned())
        }
    }

    fn page(rows: Value) -> Value {
        json!({"result_sets": [{}, {"rows": rows}]})
    }

    fn first_page(rows: Value) -> Value {
        json!({"result_sets": [{"rows": rows}]})
    }

    fn row(rec_id: &str, title: &str, published: &str) -> Value {
        json!({
            "rec_id": rec_id,
            "Title": title,
            "Issue_date": published,
            "Summary": "摘要",
            "Info_Src": "通达信",
        })
    }

    #[tokio::test]
    async fn collects_until_all_seen_and_advances_watermark(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let store = Store::open_in_memory()?;
        let scope = NewsScope::Channel { channel_id: 201 };
        let rpc = MockRpc::new(vec![
            page(json!([row("a", "标题A", "2026-11-28 10:00:00")])),
            page(json!([
                row("a", "标题A", "2026-11-28 10:00:00"),
                row("b", "标题B", "2026-11-28 09:00:00")
            ])),
            page(json!([
                row("a", "标题A", "2026-11-28 10:00:00"),
                row("b", "标题B", "2026-11-28 09:00:00")
            ])),
        ]);
        let options = NewsRunOptions {
            run_id: Some(1),
            ..NewsRunOptions::default()
        };

        let report = collect_news_scope(&store, &rpc, &scope, &options).await?;

        assert_eq!(report.pages, 3);
        assert_eq!(report.items, 5);
        assert_eq!(report.inserted, 2);
        assert_eq!(report.refreshed, 3);
        assert_eq!(report.stop_reason, StopReason::AllSeen);
        assert!(report.watermark_advanced);
        assert_eq!(
            report.watermark_after.as_deref(),
            Some("2026-11-28 10:00:00")
        );
        assert_eq!(rpc.call_count()?, 3);
        assert_eq!(store.count_news_articles()?, 2);
        assert_eq!(
            store
                .get_dataset_state("news.market", "news:channel:201")?
                .and_then(|state| state.watermark)
                .as_deref(),
            Some("2026-11-28 10:00:00")
        );
        Ok(())
    }

    #[tokio::test]
    async fn capped_run_stops_and_keeps_watermark_for_resume(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let store = Store::open_in_memory()?;
        let scope = NewsScope::Channel { channel_id: 201 };
        let rpc = MockRpc::new(vec![
            page(json!([row("a", "标题A", "2026-11-28 10:00:00")])),
            page(json!([row("b", "标题B", "2026-11-28 09:00:00")])),
        ]);
        let options = NewsRunOptions {
            max_pages: 2,
            run_id: Some(1),
            ..NewsRunOptions::default()
        };

        let report = collect_news_scope(&store, &rpc, &scope, &options).await?;

        assert_eq!(report.pages, 2);
        assert_eq!(report.inserted, 2);
        assert_eq!(report.stop_reason, StopReason::MaxPages);
        assert!(!report.watermark_advanced);
        assert_eq!(rpc.call_count()?, 2);
        assert!(store
            .get_dataset_state("news.market", "news:channel:201")?
            .is_none());
        Ok(())
    }

    #[tokio::test]
    async fn digest_feed_keeps_raw_date_without_watermark() -> Result<(), Box<dyn std::error::Error>>
    {
        let store = Store::open_in_memory()?;
        let scope = NewsScope::Company {
            code: "000034".to_owned(),
            kind: "digest".to_owned(),
        };
        let rpc = MockRpc::new(vec![first_page(json!([{
            "rec_id": "22364122",
            "rq": "11-27",
            "Title": "公司新闻标题"
        }]))]);

        let report = collect_news_scope(
            &store,
            &rpc,
            &scope,
            &NewsRunOptions {
                run_id: Some(1),
                ..NewsRunOptions::default()
            },
        )
        .await?;

        assert_eq!(report.stop_reason, StopReason::SinglePage);
        assert_eq!(report.watermark_after.as_deref(), Some("11-27"));
        assert!(!report.watermark_advanced);
        assert!(store
            .get_dataset_state("news.company", "news:code:000034:digest")?
            .is_none());
        Ok(())
    }

    #[tokio::test]
    async fn single_page_company_feed_stops_after_one_request(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let store = Store::open_in_memory()?;
        let scope = NewsScope::Company {
            code: "000034".to_owned(),
            kind: "gg".to_owned(),
        };
        let rpc = MockRpc::new(vec![first_page(json!([{
            "rec_id": "1225329064",
            "title": "公告标题",
            "issue_date": "2026-05-26 00:00:00"
        }]))]);
        let options = NewsRunOptions {
            run_id: Some(1),
            ..NewsRunOptions::default()
        };

        let report = collect_news_scope(&store, &rpc, &scope, &options).await?;

        assert_eq!(report.pages, 1);
        assert_eq!(report.stop_reason, StopReason::SinglePage);
        assert!(report.watermark_advanced);
        assert_eq!(rpc.call_count()?, 1);
        assert_eq!(store.count_news_articles()?, 1);
        Ok(())
    }

    #[tokio::test]
    async fn confirmed_detail_type_fetches_and_stores_the_body(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let store = Store::open_in_memory()?;
        let scope = NewsScope::Channel { channel_id: 201 };
        let rpc = BodyMock::new(vec![
            page(json!([row("a", "标题A", "2026-11-28 10:00:00")])),
            page(json!([])),
        ]);
        let options = NewsRunOptions {
            run_id: Some(1),
            body: Some(NewsBodyOptions {
                detail_type: "sjqd".to_owned(),
            }),
            ..NewsRunOptions::default()
        };

        let report = collect_news_scope(&store, &rpc, &scope, &options).await?;

        assert_eq!(report.bodies, 1);
        assert_eq!(report.body_failures, 0);
        assert_eq!(
            *rpc.body_calls
                .lock()
                .map_err(|_| "mock lock poisoned".to_owned())?,
            1
        );
        let article = store
            .get_news_article_by_key(NEWS_SOURCE, "news:channel:201", "a")?
            .ok_or("article must exist")?;
        let body = store
            .get_news_body(article.id, "sjqd")?
            .ok_or("body must exist")?;
        assert_eq!(body.content, "正文");
        Ok(())
    }

    #[tokio::test]
    async fn an_empty_detail_type_is_not_sent_to_the_gateway(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let store = Store::open_in_memory()?;
        let scope = NewsScope::Channel { channel_id: 201 };
        let rpc = BodyMock::new(vec![
            page(json!([row("a", "标题A", "2026-11-28 10:00:00")])),
            page(json!([])),
        ]);
        let options = NewsRunOptions {
            run_id: Some(1),
            body: Some(NewsBodyOptions {
                detail_type: " ".to_owned(),
            }),
            ..NewsRunOptions::default()
        };

        let report = collect_news_scope(&store, &rpc, &scope, &options).await?;

        assert_eq!(report.bodies, 0);
        assert_eq!(
            *rpc.body_calls
                .lock()
                .map_err(|_| "mock lock poisoned".to_owned())?,
            0,
            "an unconfirmed detail type must not be guessed"
        );
        Ok(())
    }

    #[tokio::test]
    async fn checkpoints_record_the_page_and_cancel_stops_before_any_call(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let store = Store::open_in_memory()?;
        let task = NewTask::new(
            "checkpoint",
            7615,
            "news.market",
            "f10.channel_news",
            json!({}),
            CollectionMode::Incremental,
        );
        let task_id = store.create_task(&task)?;
        let run_id = store.start_run(&RunStart {
            task_id,
            trigger: "test",
            mode: CollectionMode::Incremental,
            range_start: None,
            range_end: None,
            watermark_before: None,
            resumed_from: None,
        })?;
        let scope = NewsScope::Channel { channel_id: 201 };
        let rpc = MockRpc::new(vec![
            page(json!([row("a", "标题A", "2026-11-28 10:00:00")])),
            page(json!([row("b", "标题B", "2026-11-28 09:00:00")])),
        ]);
        let report = collect_news_scope(
            &store,
            &rpc,
            &scope,
            &NewsRunOptions {
                max_pages: 2,
                run_id: Some(run_id),
                save_checkpoints: true,
                ..NewsRunOptions::default()
            },
        )
        .await?;
        assert_eq!(report.stop_reason, StopReason::MaxPages);
        let checkpoints = store.list_checkpoints(run_id)?;
        assert_eq!(checkpoints.len(), 1);
        assert_eq!(checkpoints[0].status, "running");
        assert_eq!(checkpoints[0].cursor["page"], 2);

        let cancel = Arc::new(AtomicBool::new(true));
        let cancelled = collect_news_scope(
            &store,
            &MockRpc::new(vec![]),
            &scope,
            &NewsRunOptions {
                cancel: Some(cancel),
                ..NewsRunOptions::default()
            },
        )
        .await?;
        assert_eq!(cancelled.stop_reason, StopReason::Cancelled);
        assert_eq!(cancelled.pages, 0);
        Ok(())
    }
}
