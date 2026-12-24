//! Runtime settings: the single write path for operator-tunable behaviour.
//!
//! The table below is the contract. A key that is not declared here is
//! rejected instead of stored: a typo that saves successfully is worse than an
//! error, because the console would then report a setting it never honours.
//!
//! Reads fall back to the declared default when a key has never been written,
//! so a fresh database needs no seed row for every option.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use etdx_store::Store;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::server::{audit, require_actor, ApiError, ConsoleState};

/// Port the console binds on the next start.
pub const CONSOLE_PORT: &str = "console.port";

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Int { min: i64, max: i64 },
    Enum(&'static [&'static str]),
    Text { max_len: usize },
}

struct Spec {
    key: &'static str,
    kind: Kind,
    default: &'static str,
    restart_required: bool,
}

/// Declared options. `restart_required` is not cosmetic: the UI uses it to say
/// "重启后生效" instead of implying an immediate effect that will not happen.
const SPECS: &[Spec] = &[
    Spec {
        key: CONSOLE_PORT,
        kind: Kind::Int {
            min: 1024,
            max: 65535,
        },
        default: "8787",
        restart_required: true,
    },
    Spec {
        key: "security.remote_bind",
        kind: Kind::Bool,
        default: "false",
        restart_required: true,
    },
    Spec {
        key: "egress.rest.enabled",
        kind: Kind::Bool,
        default: "true",
        restart_required: false,
    },
    Spec {
        key: "egress.csv.enabled",
        kind: Kind::Bool,
        default: "true",
        restart_required: false,
    },
    Spec {
        key: "egress.stream.enabled",
        kind: Kind::Bool,
        default: "true",
        restart_required: false,
    },
    Spec {
        key: "egress.quotes.enabled",
        kind: Kind::Bool,
        default: "true",
        restart_required: false,
    },
    Spec {
        key: "egress.mcp.enabled",
        kind: Kind::Bool,
        default: "true",
        restart_required: false,
    },
    Spec {
        key: "egress.rate_limit",
        kind: Kind::Int { min: 1, max: 600 },
        default: "60",
        restart_required: false,
    },
    Spec {
        key: "preset.market.speed",
        kind: Kind::Enum(&["steady", "fast", "safe"]),
        default: "steady",
        restart_required: false,
    },
    Spec {
        key: "preset.financial.speed",
        kind: Kind::Enum(&["steady", "fast", "safe"]),
        default: "steady",
        restart_required: false,
    },
    Spec {
        key: "preset.news.speed",
        kind: Kind::Enum(&["steady", "fast", "safe"]),
        default: "steady",
        restart_required: false,
    },
    Spec {
        key: "news.cls.min_interval_ms",
        kind: Kind::Int {
            min: 800,
            max: 60_000,
        },
        default: "1200",
        restart_required: true,
    },
    Spec {
        key: "news.cls.jitter_percent",
        kind: Kind::Int { min: 0, max: 50 },
        default: "15",
        restart_required: true,
    },
    Spec {
        key: "news.cls.max_retries",
        kind: Kind::Int { min: 0, max: 5 },
        default: "2",
        restart_required: true,
    },
    Spec {
        key: "news.cls.retry_base_delay_ms",
        kind: Kind::Int {
            min: 100,
            max: 60_000,
        },
        default: "2000",
        restart_required: true,
    },
    Spec {
        key: "news.cls.cooldown_seconds",
        kind: Kind::Int { min: 30, max: 7200 },
        default: "900",
        restart_required: true,
    },
    Spec {
        key: "news.cls.timeout_ms",
        kind: Kind::Int {
            min: 1_000,
            max: 60_000,
        },
        default: "8000",
        restart_required: true,
    },
    Spec {
        key: "news.cls.proxy",
        kind: Kind::Text { max_len: 512 },
        default: "",
        restart_required: true,
    },
    Spec {
        key: "news.sina.min_interval_ms",
        kind: Kind::Int {
            min: 800,
            max: 60_000,
        },
        default: "1200",
        restart_required: true,
    },
    Spec {
        key: "news.sina.jitter_percent",
        kind: Kind::Int { min: 0, max: 50 },
        default: "15",
        restart_required: true,
    },
    Spec {
        key: "news.sina.max_retries",
        kind: Kind::Int { min: 0, max: 5 },
        default: "2",
        restart_required: true,
    },
    Spec {
        key: "news.sina.retry_base_delay_ms",
        kind: Kind::Int {
            min: 100,
            max: 60_000,
        },
        default: "2000",
        restart_required: true,
    },
    Spec {
        key: "news.sina.cooldown_seconds",
        kind: Kind::Int { min: 30, max: 7200 },
        default: "900",
        restart_required: true,
    },
    Spec {
        key: "news.sina.timeout_ms",
        kind: Kind::Int {
            min: 1_000,
            max: 60_000,
        },
        default: "8000",
        restart_required: true,
    },
    Spec {
        key: "news.sina.proxy",
        kind: Kind::Text { max_len: 512 },
        default: "",
        restart_required: true,
    },
    Spec {
        key: "market.min_interval_ms",
        kind: Kind::Int {
            min: 800,
            max: 60_000,
        },
        default: "1200",
        restart_required: true,
    },
    Spec {
        key: "market.jitter_percent",
        kind: Kind::Int { min: 0, max: 50 },
        default: "15",
        restart_required: true,
    },
    Spec {
        key: "market.max_retries",
        kind: Kind::Int { min: 0, max: 5 },
        default: "2",
        restart_required: true,
    },
    Spec {
        key: "market.retry_base_delay_ms",
        kind: Kind::Int {
            min: 100,
            max: 60_000,
        },
        default: "2000",
        restart_required: true,
    },
    Spec {
        key: "market.cooldown_seconds",
        kind: Kind::Int { min: 30, max: 7200 },
        default: "900",
        restart_required: true,
    },
    Spec {
        key: "market.timeout_ms",
        kind: Kind::Int {
            min: 1_000,
            max: 60_000,
        },
        default: "8000",
        restart_required: true,
    },
    Spec {
        key: "market.proxy",
        kind: Kind::Text { max_len: 512 },
        default: "",
        restart_required: true,
    },
    Spec {
        key: "cninfo.min_interval_ms",
        kind: Kind::Int {
            min: 800,
            max: 60_000,
        },
        default: "5000",
        restart_required: true,
    },
    Spec {
        key: "cninfo.jitter_percent",
        kind: Kind::Int { min: 0, max: 50 },
        default: "20",
        restart_required: true,
    },
    Spec {
        key: "cninfo.max_retries",
        kind: Kind::Int { min: 0, max: 5 },
        default: "1",
        restart_required: true,
    },
    Spec {
        key: "cninfo.retry_base_delay_ms",
        kind: Kind::Int {
            min: 100,
            max: 60_000,
        },
        default: "5000",
        restart_required: true,
    },
    Spec {
        key: "cninfo.cooldown_seconds",
        kind: Kind::Int { min: 30, max: 7200 },
        default: "1800",
        restart_required: true,
    },
    Spec {
        key: "cninfo.timeout_ms",
        kind: Kind::Int {
            min: 1_000,
            max: 60_000,
        },
        default: "15000",
        restart_required: true,
    },
    Spec {
        key: "cninfo.pdf_timeout_ms",
        kind: Kind::Int {
            min: 1_000,
            max: 120_000,
        },
        default: "30000",
        restart_required: true,
    },
    Spec {
        key: "cninfo.proxy",
        kind: Kind::Text { max_len: 512 },
        default: "",
        restart_required: true,
    },
    Spec {
        key: "cninfo.daily_request_budget",
        kind: Kind::Int {
            min: 1,
            max: 10_000,
        },
        default: "200",
        restart_required: true,
    },
    Spec {
        key: "cninfo.max_pages_per_query",
        kind: Kind::Int { min: 1, max: 20 },
        default: "5",
        restart_required: true,
    },
    Spec {
        key: "sector.min_interval_ms",
        kind: Kind::Int {
            min: 5000,
            max: 60_000,
        },
        default: "5000",
        restart_required: true,
    },
    Spec {
        key: "sector.jitter_percent",
        kind: Kind::Int { min: 0, max: 50 },
        default: "20",
        restart_required: true,
    },
    Spec {
        key: "sector.max_retries",
        kind: Kind::Int { min: 0, max: 5 },
        default: "1",
        restart_required: true,
    },
    Spec {
        key: "sector.retry_base_delay_ms",
        kind: Kind::Int {
            min: 100,
            max: 60_000,
        },
        default: "2000",
        restart_required: true,
    },
    Spec {
        key: "sector.cooldown_seconds",
        kind: Kind::Int { min: 30, max: 7200 },
        default: "1800",
        restart_required: true,
    },
    Spec {
        key: "sector.timeout_ms",
        kind: Kind::Int {
            min: 1_000,
            max: 60_000,
        },
        default: "15000",
        restart_required: true,
    },
    Spec {
        key: "sector.operation_budget_ms",
        kind: Kind::Int {
            min: 10_000,
            max: 300_000,
        },
        default: "90000",
        restart_required: true,
    },
    Spec {
        key: "sector.max_sectors_per_run",
        kind: Kind::Int { min: 1, max: 200 },
        default: "20",
        restart_required: true,
    },
    Spec {
        key: "decision.llm.enabled",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.base_url",
        kind: Kind::Text { max_len: 512 },
        default: "",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.model",
        kind: Kind::Text { max_len: 128 },
        default: "",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.timeout_ms",
        kind: Kind::Int {
            min: 3_000,
            max: 120_000,
        },
        default: "120000",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.max_tokens",
        kind: Kind::Int {
            min: 128,
            max: 16_384,
        },
        default: "8192",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.min_interval_ms",
        kind: Kind::Int {
            min: 500,
            max: 60_000,
        },
        default: "1200",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.max_retries",
        kind: Kind::Int { min: 0, max: 3 },
        default: "1",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.proxy",
        kind: Kind::Text { max_len: 512 },
        default: "",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.daily_call_limit",
        kind: Kind::Int {
            min: 1,
            max: 10_000,
        },
        default: "100",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.daily_token_limit",
        kind: Kind::Int {
            min: 1_000,
            max: 100_000_000,
        },
        default: "1000000",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.cooldown_seconds",
        kind: Kind::Int { min: 5, max: 3_600 },
        default: "60",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.context_max_chars",
        kind: Kind::Int {
            min: 500,
            max: 20_000,
        },
        default: "6000",
        restart_required: false,
    },
    Spec {
        key: "decision.llm.news_max_items",
        kind: Kind::Int { min: 1, max: 30 },
        default: "8",
        restart_required: false,
    },
    Spec {
        key: "decision.brief.provider",
        kind: Kind::Text { max_len: 64 },
        default: "local_deterministic",
        restart_required: false,
    },
    Spec {
        key: "decision.brief.post_close_enabled",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
    Spec {
        key: "decision.brief.post_close_hour",
        kind: Kind::Int { min: 0, max: 23 },
        default: "16",
        restart_required: false,
    },
    Spec {
        key: "decision.brief.pre_open_enabled",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
    Spec {
        key: "decision.brief.pre_open_hour",
        kind: Kind::Int { min: 0, max: 23 },
        default: "8",
        restart_required: false,
    },
    Spec {
        key: "decision.fact.sync_enabled",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
    Spec {
        key: "decision.fact.sync_hour",
        kind: Kind::Int { min: 0, max: 23 },
        default: "16",
        restart_required: false,
    },
    Spec {
        key: "backup.enabled",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
    Spec {
        key: "backup.keep",
        kind: Kind::Int { min: 1, max: 30 },
        default: "5",
        restart_required: false,
    },
    Spec {
        key: "backup.hour",
        kind: Kind::Int { min: 0, max: 23 },
        default: "2",
        restart_required: false,
    },
    Spec {
        key: "ui.theme",
        kind: Kind::Enum(&["auto", "dark", "light"]),
        default: "auto",
        restart_required: false,
    },
    Spec {
        key: "ui.advanced_mode",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
    Spec {
        key: "ui.start_minimized",
        kind: Kind::Bool,
        default: "false",
        restart_required: false,
    },
];

fn spec(key: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|entry| entry.key == key)
}

fn type_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Bool => "bool",
        Kind::Int { .. } => "int",
        Kind::Enum(_) => "enum",
        Kind::Text { .. } => "string",
    }
}

/// Converts a JSON value to the canonical string stored in `settings`.
///
/// Strict on purpose: `"true"` is not a bool and `"8787"` is not a port. The
/// console's own UI sends typed values, and accepting loose forms here would
/// create rows that readers have to guess how to parse.
fn normalize(spec: &Spec, value: &Value) -> Result<String, String> {
    match spec.kind {
        Kind::Bool => value
            .as_bool()
            .map(|flag| flag.to_string())
            .ok_or_else(|| "需要 true 或 false".to_string()),
        Kind::Int { min, max } => {
            let number = value.as_i64().ok_or_else(|| "需要整数".to_string())?;
            if number < min || number > max {
                return Err(format!("需要在 {min}–{max} 之间"));
            }
            Ok(number.to_string())
        }
        Kind::Enum(choices) => {
            let text = value.as_str().ok_or_else(|| "需要字符串".to_string())?;
            if !choices.contains(&text) {
                return Err(format!("只能是 {}", choices.join(" / ")));
            }
            Ok(text.to_string())
        }
        Kind::Text { max_len } => {
            let text = value.as_str().ok_or_else(|| "需要字符串".to_string())?;
            let trimmed = text.trim();
            if trimmed.chars().count() > max_len {
                return Err(format!("长度不能超过 {max_len} 个字符"));
            }
            Ok(trimmed.to_owned())
        }
    }
}

fn typed(spec: &Spec, stored: &str) -> Value {
    match spec.kind {
        Kind::Bool => json!(stored == "true"),
        Kind::Int { .. } => stored.parse::<i64>().map_or(Value::Null, |n| json!(n)),
        Kind::Enum(_) => json!(stored),
        Kind::Text { .. } => json!(stored),
    }
}

/// Effective boolean value of a declared key.
///
/// Used by the router gates, which must answer on every request and therefore
/// cannot fail. A deleted or unreadable row falls back to the declared default
/// rather than disabling a surface silently.
pub fn effective_bool(store: &Store, key: &str) -> bool {
    let fallback = spec(key).is_some_and(|entry| entry.default == "true");
    store
        .get_setting(key)
        .ok()
        .flatten()
        .map_or(fallback, |value| value == "true")
}

/// Effective integer value of a declared key, clamped to its declared range.
///
/// Same contract as [`effective_bool`]: the gates that read this must answer on
/// every request and cannot fail, so an unreadable row falls back to the
/// declared default instead of turning a limit off by accident.
pub fn effective_int(store: &Store, key: &str, fallback: u32) -> u32 {
    let entry = spec(key);
    let declared = entry.and_then(|entry| match entry.kind {
        Kind::Int { .. } => entry.default.parse::<i64>().ok(),
        _ => None,
    });
    let stored = store
        .get_setting(key)
        .ok()
        .flatten()
        .and_then(|value| value.trim().parse::<i64>().ok());
    let resolved = stored.or(declared).unwrap_or(i64::from(fallback));
    let clamped = match entry.map(|entry| entry.kind) {
        Some(Kind::Int { min, max }) => resolved.clamp(min, max),
        _ => resolved,
    };
    u32::try_from(clamped).unwrap_or(fallback)
}

/// Reads the shared `sector.*` limiter settings, clamped to their declared
/// ranges. The 5s public-source floor lives in the SPECS minimum, so a stored
/// out-of-range row can never weaken the gate.
pub fn sector_rate_policy_from_store(store: &Store) -> etdx::sector::SectorRatePolicy {
    let int = |key: &str, fallback: u32| effective_int(store, key, fallback);
    etdx::sector::SectorRatePolicy {
        min_interval_ms: u64::from(int("sector.min_interval_ms", 5_000)),
        jitter_percent: u8::try_from(int("sector.jitter_percent", 20)).unwrap_or(20),
        max_retries: int("sector.max_retries", 1),
        retry_base_delay_ms: u64::from(int("sector.retry_base_delay_ms", 2_000)),
        cooldown_seconds: u64::from(int("sector.cooldown_seconds", 1_800)),
        timeout_ms: u64::from(int("sector.timeout_ms", 15_000)),
        operation_budget_ms: u64::from(int("sector.operation_budget_ms", 90_000)),
        max_sectors_per_run: int("sector.max_sectors_per_run", 20) as usize,
    }
    .clamped()
}

/// The value this process is actually running with, for keys where the stored
/// value can differ from the live one until a restart.
fn running_value(state: &ConsoleState, key: &str) -> Option<String> {
    match key {
        CONSOLE_PORT => Some(state.port().to_string()),
        _ => None,
    }
}

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/settings", get(list).put(update))
        .route("/api/console/restart", post(restart))
}

/// Stops the current listener; the supervisor loop re-reads the port and bind
/// address and starts again. Modes without a supervisor get 409 instead of a
/// request that silently does nothing.
async fn restart(State(state): State<Arc<ConsoleState>>) -> Response {
    match state.restart() {
        Some(control) => {
            // Tell the page where it will come back: a port change is the main
            // reason to restart, and the browser tab must follow it.
            let store = state.store_handle();
            let stored = tokio::task::spawn_blocking(move || store.get_setting(CONSOLE_PORT))
                .await
                .ok()
                .and_then(Result::ok)
                .flatten();
            let port = stored
                .and_then(|value| value.trim().parse::<u16>().ok())
                .filter(|port| *port >= 1024)
                .unwrap_or_else(|| state.port());
            control.request();
            (
                StatusCode::ACCEPTED,
                Json(json!({ "status": "restarting", "port": port })),
            )
                .into_response()
        }
        None => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": {
                    "code": "restart_unsupported",
                    "message": "当前模式不支持重启控制台"
                }
            })),
        )
            .into_response(),
    }
}

async fn list(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let rows = tokio::task::spawn_blocking(move || store.list_settings()).await;
    let rows = match rows {
        Ok(Ok(rows)) => rows,
        Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let stored: HashMap<String, String> = rows
        .into_iter()
        .map(|(key, value, _updated_at)| (key, value))
        .collect();

    let items: Vec<Value> = SPECS
        .iter()
        .map(|spec| {
            let value = stored
                .get(spec.key)
                .map(String::as_str)
                .unwrap_or(spec.default);
            json!({
                "key": spec.key,
                "value": typed(spec, value),
                "type": type_name(spec.kind),
                "restart_required": spec.restart_required,
            })
        })
        .collect();

    let restart_pending = SPECS
        .iter()
        .filter(|spec| spec.restart_required)
        .any(|spec| {
            let value = stored
                .get(spec.key)
                .map(String::as_str)
                .unwrap_or(spec.default);
            running_value(&state, spec.key).is_some_and(|live| live != value)
        });

    Json(json!({ "items": items, "restart_pending": restart_pending })).into_response()
}

#[derive(Deserialize)]
struct UpdateRequest {
    items: Map<String, Value>,
}

async fn update(
    State(state): State<Arc<ConsoleState>>,
    Json(body): Json<UpdateRequest>,
) -> Response {
    if body.items.is_empty() {
        return invalid_items(vec![("(空)".to_string(), "没有需要保存的设置".to_string())]);
    }

    let mut accepted: Vec<(String, String, bool)> = Vec::new();
    let mut errors: Vec<(String, String)> = Vec::new();
    for (key, value) in &body.items {
        match spec(key) {
            None => errors.push((key.clone(), "未知的设置项".to_string())),
            Some(entry) => match normalize(entry, value) {
                Ok(text) => {
                    if key.ends_with(".proxy") && !text.is_empty() {
                        if let Err(error) = etdx::f10::ProxyUrl::new(&text) {
                            errors.push((key.clone(), format!("代理地址无效：{error}")));
                            continue;
                        }
                    }
                    if key == "decision.llm.base_url" && !text.is_empty() {
                        if let Err(error) = etdx::f10::validate_http_url(&text) {
                            errors.push((key.clone(), format!("模型地址无效：{error}")));
                            continue;
                        }
                    }
                    if key == "decision.brief.provider"
                        && !matches!(text.as_str(), "local_deterministic" | "openai_compatible")
                    {
                        errors.push((
                            key.clone(),
                            "简报 provider 必须为 local_deterministic 或 openai_compatible"
                                .to_owned(),
                        ));
                        continue;
                    }
                    accepted.push((key.clone(), text, entry.restart_required));
                }
                Err(message) => errors.push((key.clone(), message)),
            },
        }
    }
    if !errors.is_empty() {
        return invalid_items(errors);
    }
    accepted.sort_by(|left, right| left.0.cmp(&right.0));

    // A remote bind without a token would start a server that cannot be
    // logged into; refuse the write instead of leaving a config that bricks
    // the next launch.
    let enabling_remote = accepted
        .iter()
        .any(|(key, value, _)| key.as_str() == "security.remote_bind" && value.as_str() == "true");
    if enabling_remote {
        let store = state.store_handle();
        let existing =
            tokio::task::spawn_blocking(move || store.get_setting("security.token_hash")).await;
        match existing {
            Ok(Ok(Some(hash))) if !hash.trim().is_empty() => {}
            Ok(Ok(_)) => {
                return invalid_items(vec![(
                    "security.remote_bind".to_owned(),
                    "先设置访问令牌，再开启局域网".to_owned(),
                )]);
            }
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        }
    }

    let store = state.store_handle();
    let writes = accepted.clone();
    let result = tokio::task::spawn_blocking(move || {
        for (key, value, _) in &writes {
            store.set_setting(key, value)?;
        }
        Ok::<_, etdx_store::StoreError>(())
    })
    .await;
    match result {
        Ok(Ok(())) => {
            let applied: Vec<&str> = accepted.iter().map(|(key, _, _)| key.as_str()).collect();
            let restart: Vec<&str> = accepted
                .iter()
                .filter(|(_, _, restart)| *restart)
                .map(|(key, _, _)| key.as_str())
                .collect();
            // `egress.*` keys are read by the router gates; re-read them here
            // so this endpoint and `/api/egress` cannot drift apart.
            state.reload_egress();
            audit(
                &state,
                &require_actor(),
                "settings.update",
                "settings",
                json!({ "keys": applied }),
                None,
            );
            Json(json!({ "applied": applied, "restart_required": restart })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

fn invalid_items(errors: Vec<(String, String)>) -> Response {
    let items: Vec<Value> = errors
        .into_iter()
        .map(|(key, message)| json!({ "key": key, "message": message }))
        .collect();
    (StatusCode::BAD_REQUEST, Json(json!({ "errors": items }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalized(key: &str, value: Value) -> Result<String, String> {
        match spec(key) {
            Some(entry) => normalize(entry, &value),
            None => Err(format!("{key} is not declared")),
        }
    }

    #[test]
    fn port_accepts_only_the_valid_range() {
        assert_eq!(
            normalized(CONSOLE_PORT, json!(8787)).ok().as_deref(),
            Some("8787")
        );
        assert!(normalized(CONSOLE_PORT, json!(80)).is_err());
        assert!(normalized(CONSOLE_PORT, json!(70000)).is_err());
        assert!(normalized(CONSOLE_PORT, json!("8787")).is_err());
    }

    #[test]
    fn bool_and_enum_are_strict() {
        assert_eq!(
            normalized("egress.rest.enabled", json!(true))
                .ok()
                .as_deref(),
            Some("true")
        );
        assert!(normalized("egress.rest.enabled", json!("true")).is_err());
        assert_eq!(
            normalized("ui.theme", json!("dark")).ok().as_deref(),
            Some("dark")
        );
        assert!(normalized("ui.theme", json!("blue")).is_err());
        for key in ["news.cls.proxy", "news.sina.proxy", "market.proxy"] {
            assert_eq!(
                normalized(key, json!("  http://127.0.0.1:7890  "))
                    .ok()
                    .as_deref(),
                Some("http://127.0.0.1:7890")
            );
            assert!(normalized(key, json!(7890)).is_err());
            assert!(normalized(key, json!("x".repeat(513))).is_err());
        }
        assert_eq!(
            normalized("news.sina.min_interval_ms", json!(900))
                .ok()
                .as_deref(),
            Some("900")
        );
        assert!(normalized("news.sina.min_interval_ms", json!(799)).is_err());
        assert!(normalized("news.sina.jitter_percent", json!(51)).is_err());
        assert!(normalized("news.sina.max_retries", json!(6)).is_err());
        assert_eq!(
            normalized("news.sina.retry_base_delay_ms", json!(4000))
                .ok()
                .as_deref(),
            Some("4000")
        );
        assert!(normalized("news.sina.retry_base_delay_ms", json!(99)).is_err());
        assert!(normalized("news.sina.cooldown_seconds", json!(29)).is_err());
        assert!(normalized("news.sina.timeout_ms", json!(999)).is_err());
    }

    #[test]
    fn every_declared_key_is_unique() {
        let mut keys: Vec<&str> = SPECS.iter().map(|spec| spec.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), SPECS.len());
    }

    #[test]
    fn rate_limit_falls_back_and_is_clamped_to_its_declared_range() {
        let store = match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("in-memory store: {error}"),
        };
        assert_eq!(effective_int(&store, "egress.rate_limit", 60), 60);
        if let Err(error) = store.set_setting("egress.rate_limit", "5") {
            panic!("write setting: {error}");
        }
        assert_eq!(effective_int(&store, "egress.rate_limit", 60), 5);
        // 越界行（例如手改数据库）仍按声明范围夹住，不能把限流关掉。
        if let Err(error) = store.set_setting("egress.rate_limit", "9999") {
            panic!("write setting: {error}");
        }
        assert_eq!(effective_int(&store, "egress.rate_limit", 60), 600);
        if let Err(error) = store.set_setting("egress.rate_limit", "-7") {
            panic!("write setting: {error}");
        }
        assert_eq!(effective_int(&store, "egress.rate_limit", 60), 1);
    }

    #[test]
    fn sector_settings_defaults_clamp_and_reject_out_of_range() {
        let store = match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("in-memory store: {error}"),
        };
        let policy = sector_rate_policy_from_store(&store);
        assert_eq!(policy.min_interval_ms, 5_000);
        assert_eq!(policy.jitter_percent, 20);
        assert_eq!(policy.max_retries, 1);
        assert_eq!(policy.retry_base_delay_ms, 2_000);
        assert_eq!(policy.cooldown_seconds, 1_800);
        assert_eq!(policy.timeout_ms, 15_000);
        assert_eq!(policy.operation_budget_ms, 90_000);
        assert_eq!(policy.max_sectors_per_run, 20);
        for key in [
            "sector.min_interval_ms",
            "sector.jitter_percent",
            "sector.max_retries",
            "sector.retry_base_delay_ms",
            "sector.cooldown_seconds",
            "sector.timeout_ms",
            "sector.operation_budget_ms",
            "sector.max_sectors_per_run",
        ] {
            let spec = spec(key).unwrap_or_else(|| panic!("missing spec {key}"));
            assert!(spec.restart_required, "{key} must require a restart");
        }
        assert!(normalized("sector.min_interval_ms", json!(4999)).is_err());
        assert!(normalized("sector.jitter_percent", json!(51)).is_err());
        assert!(normalized("sector.operation_budget_ms", json!(9_999)).is_err());
        assert!(normalized("sector.max_sectors_per_run", json!(201)).is_err());
        // Hand-edited rows are clamped/defaulted, never accepted raw.
        for (key, value) in [
            ("sector.min_interval_ms", "1"),
            ("sector.jitter_percent", "-1"),
            ("sector.max_retries", "99"),
            ("sector.retry_base_delay_ms", "abc"),
            ("sector.cooldown_seconds", ""),
            ("sector.timeout_ms", "999999"),
            ("sector.operation_budget_ms", "1"),
            ("sector.max_sectors_per_run", "0"),
        ] {
            if let Err(error) = store.set_setting(key, value) {
                panic!("write {key}: {error}");
            }
        }
        let clamped = sector_rate_policy_from_store(&store);
        assert_eq!(clamped.min_interval_ms, 5_000);
        assert_eq!(clamped.jitter_percent, 0);
        assert_eq!(clamped.max_retries, 5);
        assert_eq!(clamped.retry_base_delay_ms, 2_000);
        assert_eq!(clamped.cooldown_seconds, 1_800);
        assert_eq!(clamped.timeout_ms, 60_000);
        assert_eq!(clamped.operation_budget_ms, 10_000);
        assert_eq!(clamped.max_sectors_per_run, 1);
    }

    #[test]
    fn defaults_survive_a_normalize_round_trip() {
        for spec in SPECS {
            let parsed = match spec.kind {
                Kind::Bool => json!(spec.default == "true"),
                Kind::Int { .. } => match spec.default.parse::<i64>() {
                    Ok(number) => json!(number),
                    Err(_) => panic!("default for {} is not numeric", spec.key),
                },
                Kind::Enum(_) => json!(spec.default),
                Kind::Text { .. } => json!(spec.default),
            };
            assert_eq!(
                normalize(spec, &parsed).ok().as_deref(),
                Some(spec.default),
                "default for {} must round-trip",
                spec.key
            );
        }
    }
}
