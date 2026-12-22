//! Android JNI bridge for the etdx Rust SDK.
//!
//! The bridge exposes a small JSON-in/JSON-out API so Kotlin does not need to
//! understand Rust DTO layouts. Each native client owns one `TdxClient` and one
//! `CollectionCache`; calls are synchronous and must run off the Android main
//! thread.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use etdx::f10::{F10Client, ResolverPolicy, TlsPolicy};
use etdx::{OperationOptions, TdxClient};
use etdx_tools::rpc::{self, CollectionCache, RpcError};
use jni::objects::{JClass, JString};
use jni::sys::{jlong, jstring};
use jni::JNIEnv;
use serde::Deserialize;
use serde_json::{json, Value};

const DEFAULT_TIMEOUT_MS: u64 = 8_000;
const DEFAULT_POOL_SIZE: usize = 2;
const DEFAULT_CLOSE_TIMEOUT_MS: u64 = 1_000;
const DEFAULT_CLEANUP_TIMEOUT_MS: u64 = 1_000;
const DEFAULT_HEARTBEAT_INTERVAL_MS: u64 = 30_000;
const MAX_POOL_SIZE: usize = 8;
const MAX_CA_CERTIFICATES: usize = 256;
const MAX_CA_CERTIFICATE_BYTES: usize = 64 * 1024;
const MAX_CA_CERTIFICATE_TOTAL_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenConfig {
    #[serde(default)]
    endpoints: Vec<String>,
    #[serde(default = "default_timeout_ms")]
    timeout_ms: u64,
    #[serde(default = "default_pool_size")]
    pool_size: usize,
    #[serde(default = "default_close_timeout_ms")]
    close_timeout_ms: u64,
    #[serde(default = "default_cleanup_timeout_ms")]
    cleanup_timeout_ms: u64,
    #[serde(default = "default_heartbeat_interval_ms")]
    heartbeat_interval_ms: Option<u64>,
    #[serde(default = "default_connect")]
    connect: bool,
    /// DNS resolvers for the F10 HTTP client. Android has no `/etc/resolv.conf`
    /// that hickory can read, so the app passes `ConnectivityManager` DNS IPs.
    #[serde(default)]
    dns_servers: Vec<String>,
    /// Hex-encoded DER roots from Android's system CA store. When non-empty,
    /// F10 TLS uses `TlsPolicy::CustomRoots` instead of native system loading.
    #[serde(default)]
    ca_certificates: Vec<String>,
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

fn default_pool_size() -> usize {
    DEFAULT_POOL_SIZE
}

fn default_close_timeout_ms() -> u64 {
    DEFAULT_CLOSE_TIMEOUT_MS
}

fn default_cleanup_timeout_ms() -> u64 {
    DEFAULT_CLEANUP_TIMEOUT_MS
}

fn default_heartbeat_interval_ms() -> Option<u64> {
    Some(DEFAULT_HEARTBEAT_INTERVAL_MS)
}

fn default_connect() -> bool {
    true
}

impl Default for OpenConfig {
    fn default() -> Self {
        Self {
            endpoints: Vec::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            pool_size: DEFAULT_POOL_SIZE,
            close_timeout_ms: DEFAULT_CLOSE_TIMEOUT_MS,
            cleanup_timeout_ms: DEFAULT_CLEANUP_TIMEOUT_MS,
            heartbeat_interval_ms: Some(DEFAULT_HEARTBEAT_INTERVAL_MS),
            connect: true,
            dns_servers: Vec::new(),
            ca_certificates: Vec::new(),
        }
    }
}

struct ClientEntry {
    client: TdxClient,
    collections: CollectionCache,
}

type ClientRegistry = Mutex<HashMap<i64, Arc<ClientEntry>>>;

fn registry() -> &'static ClientRegistry {
    static CLIENTS: OnceLock<ClientRegistry> = OnceLock::new();
    CLIENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_handle() -> i64 {
    static NEXT: OnceLock<AtomicI64> = OnceLock::new();
    NEXT.get_or_init(|| AtomicI64::new(1))
        .fetch_add(1, Ordering::Relaxed)
}

fn parse_config(raw: &str) -> Result<OpenConfig, String> {
    let config: OpenConfig = serde_json::from_str(raw)
        .map_err(|error| format!("invalid Android bridge config: {error}"))?;
    if config.timeout_ms == 0 {
        return Err("timeoutMs must be greater than zero".to_owned());
    }
    if config.pool_size == 0 || config.pool_size > MAX_POOL_SIZE {
        return Err(format!("poolSize must be between 1 and {MAX_POOL_SIZE}"));
    }
    if config.close_timeout_ms == 0 {
        return Err("closeTimeoutMs must be greater than zero".to_owned());
    }
    if config.cleanup_timeout_ms == 0 {
        return Err("cleanupTimeoutMs must be greater than zero".to_owned());
    }
    Ok(config)
}

fn resolve_endpoints(raw: &[String]) -> Result<Vec<std::net::SocketAddr>, String> {
    let mut endpoints = Vec::new();
    for candidate in raw {
        let candidate = candidate.trim();
        if candidate.is_empty() {
            continue;
        }
        let resolved = candidate
            .to_socket_addrs()
            .map_err(|error| format!("invalid endpoint {candidate:?}: {error}"))?;
        let mut found = false;
        for address in resolved {
            found = true;
            if !endpoints.contains(&address) {
                endpoints.push(address);
            }
        }
        if !found {
            return Err(format!("endpoint {candidate:?} did not resolve"));
        }
    }
    if !raw.iter().all(|candidate| candidate.trim().is_empty()) && endpoints.is_empty() {
        return Err("endpoints must contain at least one host:port".to_owned());
    }
    Ok(endpoints)
}

fn parse_dns_servers(raw: &[String]) -> Result<Vec<SocketAddr>, String> {
    let mut servers: Vec<SocketAddr> = Vec::new();
    for candidate in raw {
        let candidate = candidate.trim();
        if candidate.is_empty() {
            continue;
        }
        let address = match candidate.parse::<SocketAddr>() {
            Ok(address) => address,
            Err(_) => {
                let ip: IpAddr = candidate
                    .parse()
                    .map_err(|error| format!("invalid dnsServers entry {candidate:?}: {error}"))?;
                SocketAddr::new(ip, 53)
            }
        };
        if address.port() == 0 {
            return Err(format!(
                "invalid dnsServers entry {candidate:?}: port must be nonzero"
            ));
        }
        if !servers.contains(&address) {
            if servers.len() >= 8 {
                return Err("dnsServers supports at most 8 unique resolvers".to_owned());
            }
            servers.push(address);
        }
    }
    Ok(servers)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_ca_certificates(raw: &[String]) -> Result<Vec<Vec<u8>>, String> {
    if raw.len() > MAX_CA_CERTIFICATES {
        return Err(format!(
            "caCertificates supports at most {MAX_CA_CERTIFICATES} certificates"
        ));
    }
    let mut certificates = Vec::new();
    let mut total_bytes = 0_usize;
    for (index, candidate) in raw.iter().enumerate() {
        let text = candidate.trim();
        if text.is_empty() {
            continue;
        }
        if text.len() % 2 != 0 {
            return Err(format!(
                "invalid caCertificates entry {index}: hex length must be even"
            ));
        }
        let mut der = Vec::with_capacity(text.len() / 2);
        for (pair_index, pair) in text.as_bytes().chunks_exact(2).enumerate() {
            let high = hex_digit(pair[0]).ok_or_else(|| {
                format!("invalid caCertificates entry {index}: non-hex byte at {pair_index}")
            })?;
            let low = hex_digit(pair[1]).ok_or_else(|| {
                format!("invalid caCertificates entry {index}: non-hex byte at {pair_index}")
            })?;
            der.push((high << 4) | low);
        }
        if der.is_empty() {
            return Err(format!("invalid caCertificates entry {index}: empty DER"));
        }
        if der.len() > MAX_CA_CERTIFICATE_BYTES {
            return Err(format!(
                "caCertificates entry {index} exceeds {MAX_CA_CERTIFICATE_BYTES} bytes"
            ));
        }
        if certificates.iter().any(|existing| existing == &der) {
            continue;
        }
        total_bytes = total_bytes
            .checked_add(der.len())
            .ok_or_else(|| "caCertificates total size overflows usize".to_owned())?;
        if total_bytes > MAX_CA_CERTIFICATE_TOTAL_BYTES {
            return Err(format!(
                "caCertificates total size exceeds {MAX_CA_CERTIFICATE_TOTAL_BYTES} bytes"
            ));
        }
        certificates.push(der);
    }
    Ok(certificates)
}

fn build_client(config: &OpenConfig) -> Result<TdxClient, String> {
    let timeout = Duration::from_millis(config.timeout_ms);
    let close_timeout = Duration::from_millis(config.close_timeout_ms);
    let cleanup_timeout = Duration::from_millis(config.cleanup_timeout_ms);
    let dns_servers = parse_dns_servers(&config.dns_servers)?;
    let ca_certificates = parse_ca_certificates(&config.ca_certificates)?;
    let mut f10 = F10Client::builder()
        .with_timeout(timeout)
        .with_close_timeout(close_timeout)
        .with_cleanup_timeout(cleanup_timeout);
    if !dns_servers.is_empty() {
        f10 = f10.with_resolver(ResolverPolicy::Nameservers(dns_servers));
    }
    if !ca_certificates.is_empty() {
        f10 = f10.with_tls(TlsPolicy::CustomRoots(ca_certificates));
    }
    let mut builder = TdxClient::builder()
        .request_timeout(timeout)
        .close_timeout(close_timeout)
        .cleanup_timeout(cleanup_timeout)
        .pool_size(config.pool_size)
        .heartbeat_interval(
            config
                .heartbeat_interval_ms
                .filter(|millis| *millis > 0)
                .map(Duration::from_millis),
        )
        .f10(f10);
    let endpoints = resolve_endpoints(&config.endpoints)?;
    if !endpoints.is_empty() {
        builder = builder.endpoints(endpoints);
    }
    let client = builder
        .build()
        .map_err(|error| format!("build client failed: {error}"))?;
    if config.connect {
        let options = OperationOptions::default().with_timeout(timeout);
        client
            .connect(&options)
            .map_err(|error| format!("connect failed: {error}"))?;
    }
    Ok(client)
}

fn error_envelope(kind: &str, message: &str) -> Value {
    json!({
        "ok": false,
        "error": {
            "type": kind,
            "message": message,
        }
    })
}

fn json_string(value: Value) -> String {
    match serde_json::to_string(&value) {
        Ok(text) => text,
        Err(_) => "{\"ok\":false,\"error\":{\"type\":\"BridgeError\",\"message\":\"unable to encode response\"}}".to_owned(),
    }
}

fn rpc_error_envelope(error: &RpcError) -> Value {
    let detail = error.detail();
    let kind = detail
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("EtdxError");
    error_envelope(kind, error.message())
}

fn blocked_method(method: &str) -> Option<&'static str> {
    match method {
        "resources.read"
        | "resources.block_meta"
        | "resources.download_file"
        | "resources.read_stats" => {
            Some("local file resource methods are disabled in the Android bridge")
        }
        "quotes.subscribe" | "quotes.subscribe_hq" | "quotes.poll_push" | "quotes.drain_pushes" => {
            Some("push and subscription methods are not exposed by the Android bridge")
        }
        _ => None,
    }
}

fn open_bridge(config_json: &str) -> Result<i64, String> {
    let config = parse_config(config_json)?;
    let client = build_client(&config)?;
    let handle = next_handle();
    let entry = Arc::new(ClientEntry {
        client,
        collections: CollectionCache::default(),
    });
    let mut clients = registry()
        .lock()
        .map_err(|_| "client registry is unavailable".to_owned())?;
    clients.insert(handle, entry);
    Ok(handle)
}

fn call_bridge(handle: i64, method: &str, params_json: &str) -> String {
    let method = method.trim();
    if method.is_empty() {
        return json_string(error_envelope(
            "GatewayRequestError",
            "method must be a non-empty string",
        ));
    }
    if let Some(message) = blocked_method(method) {
        return json_string(error_envelope("GatewayMethodError", message));
    }
    let params: Value = match params_json.trim() {
        "" => json!({}),
        raw => match serde_json::from_str(raw) {
            Ok(value) => value,
            Err(error) => {
                return json_string(error_envelope(
                    "GatewayRequestError",
                    &format!("params must be valid JSON: {error}"),
                ))
            }
        },
    };
    let entry = {
        let clients = match registry().lock() {
            Ok(clients) => clients,
            Err(_) => {
                return json_string(error_envelope(
                    "RuntimeError",
                    "client registry is unavailable",
                ))
            }
        };
        match clients.get(&handle) {
            Some(entry) => Arc::clone(entry),
            None => {
                return json_string(error_envelope(
                    "TransportError",
                    "unknown or closed client handle",
                ))
            }
        }
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        rpc::call_with_cache(&entry.client, &entry.collections, method, params)
    }));
    match result {
        Ok(Ok(value)) => json_string(json!({"ok": true, "result": value})),
        Ok(Err(error)) => json_string(rpc_error_envelope(&error)),
        Err(_) => json_string(error_envelope(
            "RuntimeError",
            "native panic while executing method",
        )),
    }
}

fn close_bridge(handle: i64) -> Result<(), String> {
    let entry = {
        let mut clients = registry()
            .lock()
            .map_err(|_| "client registry is unavailable".to_owned())?;
        clients.remove(&handle)
    };
    let entry = entry.ok_or_else(|| "unknown or closed client handle".to_owned())?;
    entry
        .client
        .close()
        .map_err(|error| format!("close failed: {error}"))
}

fn jstring_to_rust(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Result<String, String> {
    env.get_string(value)
        .map(Into::into)
        .map_err(|error| format!("invalid JNI string: {error}"))
}

fn make_jstring(env: &JNIEnv<'_>, value: String) -> jstring {
    match env.new_string(value) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn panic_response() -> String {
    json_string(error_envelope(
        "RuntimeError",
        "native panic at JNI boundary",
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_hony_easytdx_NativeBridge_nativeVersion<'local>(
    env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jstring {
    make_jstring(&env, env!("CARGO_PKG_VERSION").to_owned())
}

#[no_mangle]
pub extern "system" fn Java_com_hony_easytdx_NativeBridge_nativeOpen<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    config: JString<'local>,
) -> jstring {
    let response = catch_unwind(AssertUnwindSafe(|| {
        let config = match jstring_to_rust(&mut env, &config) {
            Ok(config) => config,
            Err(error) => return json_string(error_envelope("BridgeError", &error)),
        };
        match open_bridge(&config) {
            Ok(handle) => json_string(json!({"ok": true, "result": {"handle": handle}})),
            Err(error) => json_string(error_envelope("BridgeError", &error)),
        }
    }));
    let response = match response {
        Ok(response) => response,
        Err(_) => panic_response(),
    };
    make_jstring(&env, response)
}

#[no_mangle]
pub extern "system" fn Java_com_hony_easytdx_NativeBridge_nativeCall<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    method: JString<'local>,
    params: JString<'local>,
) -> jstring {
    let response = catch_unwind(AssertUnwindSafe(|| {
        let method = match jstring_to_rust(&mut env, &method) {
            Ok(method) => method,
            Err(error) => return json_string(error_envelope("BridgeError", &error)),
        };
        let params = match jstring_to_rust(&mut env, &params) {
            Ok(params) => params,
            Err(error) => return json_string(error_envelope("BridgeError", &error)),
        };
        call_bridge(handle, &method, &params)
    }));
    let response = match response {
        Ok(response) => response,
        Err(_) => panic_response(),
    };
    make_jstring(&env, response)
}

#[no_mangle]
pub extern "system" fn Java_com_hony_easytdx_NativeBridge_nativeClose<'local>(
    env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jstring {
    let response = catch_unwind(AssertUnwindSafe(|| match close_bridge(handle) {
        Ok(()) => json_string(json!({"ok": true, "result": null})),
        Err(error) => json_string(error_envelope("TransportError", &error)),
    }));
    let response = match response {
        Ok(response) => response,
        Err(_) => panic_response(),
    };
    make_jstring(&env, response)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn parses_defaults_and_rejects_invalid_limits() {
        let config = parse_config("{}").unwrap();
        assert_eq!(config.timeout_ms, DEFAULT_TIMEOUT_MS);
        assert_eq!(config.pool_size, DEFAULT_POOL_SIZE);
        assert!(config.connect);
        assert!(config.dns_servers.is_empty());
        assert!(config.ca_certificates.is_empty());
        assert!(parse_config(r#"{"timeoutMs":0}"#).is_err());
        assert!(parse_config(r#"{"poolSize":0}"#).is_err());
        assert!(parse_config(r#"{"poolSize":9}"#).is_err());
        assert!(parse_config(r#"{"closeTimeoutMs":0}"#).is_err());
        assert!(parse_config("not json").is_err());
    }

    #[test]
    fn parses_android_dns_servers() {
        let servers = parse_dns_servers(&[
            "10.0.2.3".to_owned(),
            "10.0.2.3".to_owned(),
            "1.1.1.1:5353".to_owned(),
            "::1".to_owned(),
        ])
        .unwrap();
        assert_eq!(servers.len(), 3);
        assert_eq!(servers[0].to_string(), "10.0.2.3:53");
        assert_eq!(servers[1].to_string(), "1.1.1.1:5353");
        assert_eq!(servers[2].to_string(), "[::1]:53");
        assert!(parse_dns_servers(&["not-an-ip".to_owned()]).is_err());
        assert!(parse_dns_servers(&["1.1.1.1:0".to_owned()]).is_err());
        assert!(
            parse_dns_servers(&(0..9).map(|i| format!("10.0.0.{i}")).collect::<Vec<_>>()).is_err()
        );
    }

    #[test]
    fn parses_android_ca_certificates_as_hex_der() {
        let config = parse_config(
            r#"{"connect":false,"poolSize":1,"caCertificates":["300102ff","300102FF",""]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_ca_certificates(&config.ca_certificates).unwrap(),
            vec![vec![0x30, 0x01, 0x02, 0xff]]
        );
        assert!(parse_ca_certificates(&["0".to_owned()]).is_err());
        assert!(parse_ca_certificates(&["zz".to_owned()]).is_err());
        let oversized = vec!["00".repeat(MAX_CA_CERTIFICATE_BYTES + 1)];
        assert!(parse_ca_certificates(&oversized).is_err());
        let too_many = vec!["00".to_owned(); MAX_CA_CERTIFICATES + 1];
        assert!(parse_ca_certificates(&too_many).is_err());
    }

    #[test]
    fn builds_offline_client_with_custom_roots() {
        let config =
            parse_config(r#"{"connect":false,"poolSize":1,"caCertificates":["300102ff"]}"#)
                .unwrap();
        let client = build_client(&config).unwrap();
        drop(client);
    }

    #[test]
    fn blocks_local_file_and_subscription_methods() {
        for method in [
            "resources.read",
            "resources.block_meta",
            "resources.download_file",
            "resources.read_stats",
            "quotes.subscribe",
            "quotes.subscribe_hq",
            "quotes.poll_push",
            "quotes.drain_pushes",
        ] {
            assert!(blocked_method(method).is_some(), "{method}");
        }
        assert!(blocked_method("quotes.get_snapshots").is_none());
        assert!(blocked_method("f10.company_profile").is_none());
    }

    #[test]
    fn open_call_close_lifecycle_without_network() {
        let handle = open_bridge(r#"{"connect":false,"poolSize":1}"#).unwrap();
        let response: Value =
            serde_json::from_str(&call_bridge(handle, "clear_cache", "{}")).unwrap();
        assert_eq!(response["ok"], true);

        let unknown: Value =
            serde_json::from_str(&call_bridge(handle, "not.a_method", "{}")).unwrap();
        assert_eq!(unknown["ok"], false);
        assert_eq!(unknown["error"]["type"], "GatewayMethodError");

        let blocked: Value = serde_json::from_str(&call_bridge(
            handle,
            "resources.read",
            r#"{"path":"/etc/passwd"}"#,
        ))
        .unwrap();
        assert_eq!(blocked["ok"], false);
        assert_eq!(blocked["error"]["type"], "GatewayMethodError");

        let invalid_json: Value =
            serde_json::from_str(&call_bridge(handle, "clear_cache", "{")).unwrap();
        assert_eq!(invalid_json["ok"], false);
        assert_eq!(invalid_json["error"]["type"], "GatewayRequestError");

        close_bridge(handle).unwrap();
        let after_close: Value =
            serde_json::from_str(&call_bridge(handle, "clear_cache", "{}")).unwrap();
        assert_eq!(after_close["ok"], false);
        assert_eq!(after_close["error"]["type"], "TransportError");
        assert!(close_bridge(handle).is_err());
    }
}
