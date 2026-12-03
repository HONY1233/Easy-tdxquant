//! Access control for browser mode.
//!
//! The desktop window is trusted because only this process can open it. A
//! browser is not: any local page can point at `127.0.0.1`, so when a token is
//! configured every `/api/*` call must carry it, and mutating methods must come
//! from the same origin. Static assets stay public — they contain no data and
//! the shell has to load before the token exchange can happen.
//!
//! The token lives in memory for the life of the process. A persistent token
//! for LAN access is a separate setting; this module only decides whether the
//! request in front of it is allowed.

use axum::extract::Request;
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::server::ConsoleState;

/// Cookie carrying the token after the `?token=` exchange.
pub const COOKIE: &str = "eltdx_token";
const QUERY: &str = "token";

/// 32 hex characters from the OS random source.
pub fn random_token() -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    let mut token = String::with_capacity(32);
    for _ in 0..32 {
        let digit = rng.random_range(0..16u32);
        token.push(std::char::from_digit(digit, 16).unwrap_or('0'));
    }
    token
}

/// Returns a response when the request must be short-circuited.
///
/// `None` means "continue to the route". When no token is configured the
/// console behaves exactly as before (desktop, loopback only).
pub fn check(state: &ConsoleState, request: &Request) -> Option<Response> {
    let token = state.token()?;

    if is_mutating(request.method()) && !same_origin(request.headers()) {
        return Some(forbidden("跨站请求被拒绝"));
    }

    let path = request.uri().path();

    // Launch token: exchange it for a cookie on any GET. API callers may also
    // pass `?token=` directly and keep going without a redirect.
    if *request.method() == Method::GET {
        if let Some(provided) = query_token(request.uri().query()) {
            if !token_matches(token, &provided) {
                return Some(unauthorized());
            }
            if !path.starts_with("/api/") {
                return Some(redirect_with_cookie(request.uri(), token));
            }
            return None;
        }
    }

    if !path.starts_with("/api/") || path == "/api/health" {
        return None;
    }

    if let Some(provided) = bearer(request.headers()).or_else(|| cookie(request.headers())) {
        return (!token_matches(token, &provided)).then(unauthorized);
    }

    Some(unauthorized())
}

fn is_mutating(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn same_origin(headers: &HeaderMap) -> bool {
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        == Some("cross-site")
    {
        return false;
    }
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        // Non-browser clients (curl, the desktop WebView) omit Origin. They
        // still need a valid token, so this is not a bypass.
        return true;
    };
    if origin == "null" {
        return false;
    }
    let Some((_, rest)) = origin.split_once("://") else {
        return false;
    };
    let origin_host = rest.split('/').next().unwrap_or_default();
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    origin_host.eq_ignore_ascii_case(host)
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim().to_owned())
}

fn cookie(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == COOKIE).then(|| value.to_owned())
    })
}

fn query_token(query: Option<&str>) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == QUERY).then(|| value.to_owned())
    })
}

/// Hashes both sides before comparing so the comparison does not leak the
/// token length, and returns a single branch regardless of where they differ.
fn token_matches(expected: &str, provided: &str) -> bool {
    let left = Sha256::digest(expected.as_bytes());
    let right = Sha256::digest(provided.as_bytes());
    left.iter()
        .zip(right.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn path_without_token(uri: &Uri) -> String {
    let path = if uri.path().is_empty() {
        "/"
    } else {
        uri.path()
    };
    let Some(query) = uri.query() else {
        return path.to_owned();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && !pair.starts_with("token="))
        .collect();
    if kept.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

fn redirect_with_cookie(uri: &Uri, token: &str) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    if let Ok(location) = HeaderValue::from_str(&path_without_token(uri)) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict");
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": { "code": "unauthenticated", "message": "需要访问令牌" } })),
    )
        .into_response()
}

fn forbidden(message: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": { "code": "origin_rejected", "message": message } })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            if let Ok(value) = HeaderValue::from_str(value) {
                map.insert(*name, value);
            }
        }
        map
    }

    #[test]
    fn tokens_compare_by_value_not_prefix() {
        assert!(token_matches("abcd", "abcd"));
        assert!(!token_matches("abcd", "abce"));
        assert!(!token_matches("abcd", "abc"));
        assert!(!token_matches("abcd", ""));
    }

    #[test]
    fn cookie_and_bearer_are_both_accepted() {
        let map = headers(&[("cookie", "a=1; eltdx_token=deadbeef; b=2")]);
        assert_eq!(cookie(&map).as_deref(), Some("deadbeef"));
        let map = headers(&[("authorization", "Bearer deadbeef")]);
        assert_eq!(bearer(&map).as_deref(), Some("deadbeef"));
        let map = headers(&[("authorization", "Basic deadbeef")]);
        assert_eq!(bearer(&map), None);
    }

    #[test]
    fn query_token_is_exact() {
        assert_eq!(query_token(Some("a=1&token=abc")).as_deref(), Some("abc"));
        assert_eq!(query_token(Some("token=abc&x=1")).as_deref(), Some("abc"));
        assert_eq!(query_token(Some("xtoken=abc")), None);
        assert_eq!(query_token(None), None);
    }

    #[test]
    fn origins_must_match_the_host_header() {
        let map = headers(&[
            ("origin", "http://127.0.0.1:8787"),
            ("host", "127.0.0.1:8787"),
        ]);
        assert!(same_origin(&map));
        let map = headers(&[
            ("origin", "http://evil.example"),
            ("host", "127.0.0.1:8787"),
        ]);
        assert!(!same_origin(&map));
        let map = headers(&[("sec-fetch-site", "cross-site"), ("host", "127.0.0.1:8787")]);
        assert!(!same_origin(&map));
        // No Origin at all (curl) is not cross-site.
        let map = headers(&[("host", "127.0.0.1:8787")]);
        assert!(same_origin(&map));
    }

    #[test]
    fn redirect_drops_only_the_token_parameter() {
        let uri: Uri = match "/?token=abc&tab=1".parse() {
            Ok(uri) => uri,
            Err(_) => panic!("uri"),
        };
        assert_eq!(path_without_token(&uri), "/?tab=1");
        let uri: Uri = match "/?token=abc".parse() {
            Ok(uri) => uri,
            Err(_) => panic!("uri"),
        };
        assert_eq!(path_without_token(&uri), "/");
    }
}
