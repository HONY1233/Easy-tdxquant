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
pub const COOKIE: &str = "etdx_token";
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

/// How the expected credential is held.
///
/// Browser mode keeps the plaintext for the life of the process (it has to put
/// it in the launch URL). LAN mode only ever stores a SHA-256 hash, so a leaked
/// database does not hand out the token.
#[derive(Clone, Debug)]
pub enum Token {
    Plain(String),
    Hashed(String),
}

impl Token {
    pub fn plain(value: String) -> Self {
        Self::Plain(value)
    }

    pub fn hashed(value: String) -> Self {
        Self::Hashed(value.trim().to_ascii_lowercase())
    }

    pub fn matches(&self, provided: &str) -> bool {
        match self {
            Self::Plain(expected) => {
                constant_time_eq(&digest(expected.as_bytes()), &digest(provided.as_bytes()))
            }
            Self::Hashed(expected) => constant_time_eq(
                expected.as_bytes(),
                hex_encode(&digest(provided.as_bytes())).as_bytes(),
            ),
        }
    }
}

/// SHA-256 of a token, lowercase hex. Used when persisting a LAN token.
pub fn hash_token(token: &str) -> String {
    hex_encode(&digest(token.as_bytes()))
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// Returns a response when the request must be short-circuited.
///
/// `None` means "continue to the route". Without a token the console is the
/// loopback-only desktop mode: it still rejects cross-site state changes and
/// non-loopback `Host` headers, because a browser page on the same machine can
/// reach `127.0.0.1` and a DNS-rebinding page can borrow its port.
pub fn check(state: &ConsoleState, request: &Request) -> Option<Response> {
    let path = request.uri().path();
    let is_ws = is_websocket(path);
    let state_changing =
        is_mutating(request.method()) || (is_ws && is_websocket_upgrade(request.headers()));
    if state_changing && !same_origin(request.headers()) {
        return Some(forbidden("跨站请求被拒绝"));
    }

    let Some(token) = state.token() else {
        return (!host_is_loopback(request.headers())).then(|| forbidden("非本机 Host 被拒绝"));
    };

    // WebSocket handshakes: a browser attaches the session cookie itself, so
    // the long-lived token never has to appear in the URL. Programmatic clients
    // use a one-time `?ticket=`, which the ticket gate validates after this
    // layer; `?token=` is deliberately not accepted on these paths.
    if is_ws && query_has(request.uri().query(), "ticket") {
        return None;
    }

    // Launch token: exchange it for a cookie on any GET. API callers may also
    // pass `?token=` directly and keep going without a redirect.
    if *request.method() == Method::GET && !is_ws {
        if let Some(provided) = query_token(request.uri().query()) {
            if !token.matches(&provided) {
                return Some(unauthorized());
            }
            if !path.starts_with("/api/") {
                return Some(redirect_with_cookie(request.uri(), &provided));
            }
            return None;
        }
    }

    if !path.starts_with("/api/") || path == "/api/health" {
        return None;
    }

    if let Some(provided) = bearer(request.headers()).or_else(|| cookie(request.headers())) {
        return (!token.matches(&provided)).then(unauthorized);
    }

    Some(unauthorized())
}

fn is_mutating(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// Tokenless mode only accepts loopback `Host` headers. A page under a
/// DNS-rebinding domain sends its own name here, so comparing `Origin` with
/// `Host` alone would let it through.
fn host_is_loopback(headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let host = host.trim();
    let name = match host.strip_prefix('[') {
        Some(bracketed) => bracketed.split_once(']').map_or("", |(inner, _)| inner),
        None => host.split_once(':').map_or(host, |(name, _)| name),
    };
    match name.parse::<std::net::IpAddr>() {
        Ok(address) => address.is_loopback(),
        Err(_) => name.eq_ignore_ascii_case("localhost"),
    }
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

fn query_has(query: Option<&str>, name: &str) -> bool {
    query.is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair.split_once('=').is_some_and(|(key, _)| key == name))
    })
}

/// Paths served as a WebSocket upgrade. Both end up behind a ticket gate.
fn is_websocket(path: &str) -> bool {
    path == crate::server::STREAM_PATH || path == "/api/data/stream"
}

/// Compares two byte strings without early-exit, so a mismatch position is not
/// observable through timing. Lengths are compared directly; for hashes these
/// are constants (32 or 64 bytes).
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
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
    fn plain_tokens_compare_by_value_not_prefix() {
        let token = Token::plain("abcd".to_owned());
        assert!(token.matches("abcd"));
        assert!(!token.matches("abce"));
        assert!(!token.matches("abc"));
        assert!(!token.matches(""));
    }

    #[test]
    fn tokenless_mode_only_trusts_loopback_hosts() {
        for host in [
            "127.0.0.1:8787",
            "127.0.0.1",
            "localhost:8787",
            "LOCALHOST",
            "[::1]:8787",
        ] {
            assert!(host_is_loopback(&headers(&[("host", host)])), "{host}");
        }
        for host in [
            "evil.example:8787",
            "127.0.0.1.evil.example",
            "192.168.1.8:8787",
            "0.0.0.0:8787",
        ] {
            assert!(!host_is_loopback(&headers(&[("host", host)])), "{host}");
        }
        assert!(!host_is_loopback(&headers(&[])));
    }

    #[test]
    fn websocket_upgrade_is_detected_case_insensitively() {
        assert!(is_websocket_upgrade(&headers(&[("upgrade", "WebSocket")])));
        assert!(!is_websocket_upgrade(&headers(&[("upgrade", "h2c")])));
        assert!(!is_websocket_upgrade(&headers(&[])));
    }

    #[test]
    fn hashed_tokens_match_only_the_preimage() {
        let token = Token::hashed(hash_token("deadbeef"));
        assert!(token.matches("deadbeef"));
        assert!(!token.matches("deadbeee"));
        assert!(!token.matches(""));
    }

    #[test]
    fn cookie_and_bearer_are_both_accepted() {
        let map = headers(&[("cookie", "a=1; etdx_token=deadbeef; b=2")]);
        assert_eq!(cookie(&map).as_deref(), Some("deadbeef"));
        let map = headers(&[("authorization", "Bearer deadbeef")]);
        assert_eq!(bearer(&map).as_deref(), Some("deadbeef"));
        let map = headers(&[("authorization", "Basic deadbeef")]);
        assert_eq!(bearer(&map), None);
    }

    #[test]
    fn websocket_paths_accept_tickets_but_not_query_tokens() {
        assert!(is_websocket("/api/stream"));
        assert!(is_websocket("/api/data/stream"));
        assert!(!is_websocket("/api/data/klines"));
        assert!(query_has(Some("channel=quotes&ticket=abc"), "ticket"));
        assert!(query_has(Some("ticket=abc"), "ticket"));
        assert!(!query_has(Some("xticket=abc"), "ticket"));
        assert!(!query_has(None, "ticket"));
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
