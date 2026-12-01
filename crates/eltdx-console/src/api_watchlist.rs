//! Live-quote watch list: the codes the operator wants pushed, and the only
//! write path into `watch_codes`.
//!
//! Two things here are load-bearing rather than cosmetic.
//!
//! **Canonical codes.** Everything is stored as `{exchange}{code}` — the form
//! `trade_ticks.code` already uses. `prune_ticks_before` compares the two
//! columns to decide which history to keep longer, so a watch list written in
//! any other form would silently preserve nothing. Normalising through the
//! gateway's own parser also means a bare `000001` is accepted and stored as
//! `sz000001`, instead of becoming a second code format the rest of the system
//! has to learn.
//!
//! **Bounded by the live endpoint.** The gateway pins one socket per 100
//! securities for the life of a subscription, so the list cannot usefully
//! exceed `stream_conns * 100`. Adding past that is refused up front: accepting
//! it would leave a list that looks complete while the panel quietly drops
//! codes.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use eltdx_store::StoreError;
use eltdx_tools::rpc::securities;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{audit, require_actor, ApiError, ConsoleState};

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/watchlist", get(list).post(add))
        .route("/api/watchlist/{code}", axum::routing::delete(remove))
}

#[derive(Deserialize)]
struct AddRequest {
    code: String,
    #[serde(default)]
    note: Option<String>,
}

/// Normalises one operator-supplied code to the canonical storage form.
///
/// Delegating to the gateway parser rather than matching a pattern here keeps
/// a single definition of "what a code is": the exchange inference for bare
/// six-digit codes, the bond prefixes and the `sz`/`sh`/`bj` prefixes all stay
/// in one place, so the watch list and the collection path cannot drift.
fn canonical(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("证券代码不能为空"));
    }
    let ids = securities(&json!(trimmed)).map_err(|error| {
        ApiError::bad_request(format!("无法识别的证券代码 {trimmed}: {}", error.message()))
    })?;
    let id = ids
        .first()
        .ok_or_else(|| ApiError::bad_request("证券代码不能为空"))?;
    Ok(format!("{id}"))
}

async fn list(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let entries = tokio::task::spawn_blocking(move || store.watch_entries()).await;
    match entries {
        Ok(Ok(entries)) => {
            let codes: Vec<Value> = entries
                .into_iter()
                .map(|(code, note)| json!({ "code": code, "note": note }))
                .collect();
            // `mounted` is reported rather than inferred from `capacity` being
            // null: a client that renders a live panel on a console started
            // without `--stream-conns` would sit at "connecting" forever.
            let capacity = state.stream_capacity();
            Json(json!({
                "codes": codes,
                "capacity": capacity,
                "mounted": capacity.is_some(),
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

enum AddOutcome {
    Saved { created: bool },
    Full { capacity: usize, held: usize },
}

async fn add(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<AddRequest>,
) -> Response {
    let code = match canonical(&body.code) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let note = body
        .note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(str::to_owned);
    let capacity = state.stream_capacity();
    let store = state.store_handle();
    let target = code.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<AddOutcome, StoreError> {
        let existing = store.list_watch_codes()?;
        let present = existing.iter().any(|entry| entry == &target);
        // Re-adding an existing code only updates its note, so it must stay
        // possible at capacity; otherwise a full list could never be annotated.
        if !present {
            if let Some(capacity) = capacity {
                if existing.len() >= capacity {
                    return Ok(AddOutcome::Full {
                        capacity,
                        held: existing.len(),
                    });
                }
            }
        }
        store.add_watch_code(&target, note.as_deref())?;
        Ok(AddOutcome::Saved { created: !present })
    })
    .await;

    match outcome {
        Ok(Ok(AddOutcome::Saved { created })) => {
            audit(
                &state,
                &require_actor(),
                "watchlist.add",
                &format!("watch_codes/{code}"),
                json!({ "code": code, "created": created }),
                None,
            );
            Json(json!({ "code": code, "created": created })).into_response()
        }
        Ok(Ok(AddOutcome::Full { capacity, held })) => ApiError::new(
            StatusCode::CONFLICT,
            "watchlist_full",
            format!(
                "自选池已满：{held}/{capacity}。上限由实时行情连接数决定\
                 （每 100 只占一条连接），需要更多请用 --stream-conns 启动"
            ),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn remove(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(raw): Path<String>,
) -> Response {
    let code = match canonical(&raw) {
        Ok(code) => code,
        Err(error) => return error.into_response(),
    };
    let store = state.store_handle();
    let target = code.clone();
    match tokio::task::spawn_blocking(move || store.remove_watch_code(&target)).await {
        Ok(Ok(true)) => {
            audit(
                &state,
                &require_actor(),
                "watchlist.remove",
                &format!("watch_codes/{code}"),
                json!({ "code": code }),
                None,
            );
            Json(json!({ "code": code, "removed": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "watch_code_not_found",
            format!("{code} 不在自选池里"),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::canonical;

    /// `canonical` returns `Result`, but `unwrap`/`expect` are denied workspace
    /// wide; comparing `Option` keeps the assertions readable without them.
    fn accepted(raw: &str) -> Option<String> {
        canonical(raw).ok()
    }

    #[test]
    fn a_bare_code_keeps_its_exchange_inference() {
        // The whole point of delegating to the gateway parser: the console must
        // not grow a second idea of which exchange a six-digit code belongs to.
        assert_eq!(accepted("000001").as_deref(), Some("sz000001"));
        assert_eq!(accepted("600000").as_deref(), Some("sh600000"));
    }

    #[test]
    fn an_explicit_prefix_survives() {
        assert_eq!(accepted("sz000001").as_deref(), Some("sz000001"));
        assert_eq!(accepted("bj920000").as_deref(), Some("bj920000"));
    }

    #[test]
    fn surrounding_whitespace_is_dropped() {
        assert_eq!(accepted(" 600000 ").as_deref(), Some("sh600000"));
    }

    #[test]
    fn an_empty_code_is_rejected() {
        assert!(canonical("   ").is_err());
    }

    #[test]
    fn a_nonsense_code_is_rejected() {
        assert!(canonical("not-a-code").is_err());
    }
}
