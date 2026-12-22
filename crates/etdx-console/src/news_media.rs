//! On-demand cache for Cailianshe telegraph images.
//!
//! The live page references image URLs from `img.cls.cn`. Serving them through
//! this endpoint fetches each allowed image once, validates its raster magic
//! bytes, stores it in SQLite and serves the cached bytes on later requests.
//! Nothing is pre-downloaded: only images the operator actually displays are
//! fetched, with the dedicated media rate limiter in the core client.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use etdx::news::{normalize_cls_media_url, CLS_MEDIA_MAX_BYTES};
use etdx::OperationOptions;
use etdx_store::NewsMediaCacheEntry;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::server::{ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/news/media", get(media))
}

#[derive(Debug, Deserialize)]
struct MediaQuery {
    url: Option<String>,
}

fn cache_key(url: &str) -> String {
    format!("{:x}", Sha256::digest(url.as_bytes()))
}

fn detect_image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

fn media_response(content_type: &str, bytes: Vec<u8>, cache_status: &'static str) -> Response {
    let length = bytes.len();
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    } else {
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
    }
    if let Ok(value) = HeaderValue::from_str(&length.to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert("x-media-cache", HeaderValue::from_static(cache_status));
    response
}

async fn load_cached(
    store: &Arc<etdx_store::Store>,
    key: &str,
) -> Result<Option<NewsMediaCacheEntry>, String> {
    let store = Arc::clone(store);
    let key = key.to_owned();
    tokio::task::spawn_blocking(move || {
        store
            .get_news_media_cache(&key)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn media(
    State(state): State<Arc<ConsoleState>>,
    Query(query): Query<MediaQuery>,
) -> Response {
    let raw = query.url.unwrap_or_default();
    let url = match normalize_cls_media_url(raw.trim()) {
        Ok(url) => url,
        Err(error) => {
            return ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_media_url",
                error.to_string(),
            )
            .into_response();
        }
    };
    let store = state.store_handle();
    let key = cache_key(&url);
    match load_cached(&store, &key).await {
        Ok(Some(entry)) => return media_response(&entry.content_type, entry.data, "hit"),
        Ok(None) => {}
        Err(error) => return ApiError::internal(error).into_response(),
    }

    // Serialize cache misses so two cards referencing the same URL do not
    // fetch and store duplicate copies. Re-check the cache after acquiring.
    let _guard = state.news_media_lock().lock().await;
    match load_cached(&store, &key).await {
        Ok(Some(entry)) => return media_response(&entry.content_type, entry.data, "hit"),
        Ok(None) => {}
        Err(error) => return ApiError::internal(error).into_response(),
    }

    let client = state.news_cls().clone();
    let fetch_url = url.clone();
    let fetched = tokio::task::spawn_blocking(move || {
        client.fetch_media(&fetch_url, &OperationOptions::default())
    })
    .await;
    let bytes = match fetched {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => {
            return ApiError::new(
                StatusCode::BAD_GATEWAY,
                "media_fetch_failed",
                format!("图片拉取失败：{error}"),
            )
            .into_response();
        }
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    if bytes.len() > CLS_MEDIA_MAX_BYTES {
        return ApiError::new(
            StatusCode::BAD_GATEWAY,
            "media_too_large",
            "图片超过本地缓存大小上限",
        )
        .into_response();
    }
    let Some(content_type) = detect_image_type(&bytes) else {
        return ApiError::new(
            StatusCode::BAD_GATEWAY,
            "unsupported_media_type",
            "上游返回的内容不是受支持的图片格式",
        )
        .into_response();
    };
    let write_store = Arc::clone(&store);
    let write_key = key.clone();
    let write_url = url.clone();
    let write_bytes = bytes.clone();
    let written = tokio::task::spawn_blocking(move || {
        write_store.put_news_media_cache(&write_key, &write_url, content_type, &write_bytes)
    })
    .await;
    match written {
        Ok(Ok(())) => {}
        Ok(Err(error)) => eprintln!("etdx console: media cache write failed: {error}"),
        Err(error) => eprintln!("etdx console: media cache task failed: {error}"),
    }
    media_response(content_type, bytes, "miss")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use etdx_store::Store;
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn detects_raster_images_and_rejects_markup() {
        assert_eq!(detect_image_type(b"\xff\xd8\xffrest"), Some("image/jpeg"));
        assert_eq!(
            detect_image_type(b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(detect_image_type(b"GIF89arest"), Some("image/gif"));
        assert_eq!(detect_image_type(b"RIFF1234WEBPrest"), Some("image/webp"));
        assert_eq!(detect_image_type(b"BMrest"), Some("image/bmp"));
        assert_eq!(
            detect_image_type(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            None
        );
        assert_eq!(detect_image_type(b"<html>not an image</html>"), None);
        assert_eq!(detect_image_type(b""), None);
    }

    async fn get_media(
        state: &Arc<ConsoleState>,
        query: &str,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = crate::server::router(Arc::clone(state))
            .oneshot(
                Request::builder()
                    .uri(format!("/api/news/media?{query}"))
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("router response");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("response body");
        (status, headers, bytes.to_vec())
    }

    #[tokio::test]
    async fn serves_cached_image_bytes_without_network_and_rejects_bad_urls() {
        let store = Arc::new(Store::open_in_memory().expect("store"));
        let url = "https://img.cls.cn/a.png";
        let bytes = b"\x89PNG\r\n\x1a\nfixture";
        store
            .put_news_media_cache(&cache_key(url), url, "image/png", bytes)
            .expect("seed cache");
        let state = crate::server::test_console_state(store);

        let (status, headers, body) =
            get_media(&state, "url=https%3A%2F%2Fimg.cls.cn%2Fa.png").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers.get("content-type").unwrap(), "image/png");
        assert_eq!(headers.get("x-media-cache").unwrap(), "hit");
        assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
        assert_eq!(body, bytes);

        let (status, _, body) = get_media(&state, "url=http%3A%2F%2Fimg.cls.cn%2Fa.png").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let parsed: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(parsed["error"]["code"], "invalid_media_url");

        let (status, _, _) = get_media(&state, "url=https%3A%2F%2Fevil.example%2Fa.png").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _, _) = get_media(&state, "").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}
