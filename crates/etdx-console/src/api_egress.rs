//! Data-out switches: the settings surface behind the egress page.
//!
//! Each channel maps to one `egress.*` setting. The endpoint exists so the UI
//! never has to know key names, and so a toggle can rebalance the collection
//! gate in the same step — turning live quotes off returns its reserved
//! sockets instead of leaving collection slow for no reason.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/egress", get(snapshot))
        .route("/api/egress/{channel}", put(toggle))
}

fn channel_key(channel: &str) -> Option<&'static str> {
    match channel {
        "rest" => Some("egress.rest.enabled"),
        "csv" => Some("egress.csv.enabled"),
        "stream" => Some("egress.stream.enabled"),
        "quotes" => Some("egress.quotes.enabled"),
        "mcp" => Some("egress.mcp.enabled"),
        _ => None,
    }
}

async fn snapshot(State(state): State<Arc<ConsoleState>>) -> Response {
    let host = format!("127.0.0.1:{}", state.port());
    let egress = state.egress();
    let calls = state.stats().totals();
    Json(json!({
        "rest": {
            "enabled": egress.rest(),
            "base_url": format!("http://{host}"),
            "calls_7d": calls.rest,
        },
        "csv": {
            "enabled": egress.csv(),
            "base_url": format!("http://{host}"),
            "calls_7d": calls.csv,
        },
        "stream": {
            "enabled": egress.stream(),
            "url": format!("ws://{host}/api/data/stream"),
            "calls_7d": calls.stream,
        },
        "quotes": {
            "enabled": egress.quotes(),
            "url": format!("ws://{host}/api/stream"),
            "ticket_url": "/api/ws-ticket",
            "capacity": state.stream_capacity().unwrap_or(0),
            "reserved_connections": state.stream_conns(),
            "calls_7d": calls.quotes,
        },
        // MCP runs over stdio inside the app process; the console never sees
        // those calls, so it reports `null` instead of a misleading zero.
        "mcp": { "enabled": egress.mcp(), "calls_7d": Value::Null },
        // 每分钟每个 IP 的接出请求预算；0 表示不限（当前设置范围不接受 0）。
        "rate_limit": { "per_minute": state.rate_limit(), "scope": "per_ip" },
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ToggleRequest {
    enabled: bool,
}

async fn toggle(
    State(state): State<Arc<ConsoleState>>,
    Path(channel): Path<String>,
    Json(body): Json<ToggleRequest>,
) -> Response {
    let Some(key) = channel_key(&channel) else {
        return ApiError::bad_request(format!("未知的接出通道 {channel}")).into_response();
    };
    let store = state.store_handle();
    let value = body.enabled.to_string();
    let written = tokio::task::spawn_blocking(move || store.set_setting(key, &value)).await;
    match written {
        Ok(Ok(())) => {
            state.reload_egress();
            audit(
                &state,
                &require_actor(),
                "egress.update",
                &format!("egress/{channel}"),
                json!({ "enabled": body.enabled }),
                None,
            );
            Json(json!({
                "channel": channel,
                "enabled": body.enabled,
                "requires_restart": false,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}
