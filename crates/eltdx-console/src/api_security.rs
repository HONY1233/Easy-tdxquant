//! LAN access and the persistent token behind it.
//!
//! The token is only ever stored as a SHA-256 hash. It is returned once, when
//! it is created or rotated, and never read back — a token that can be read out
//! of the database is not a secret.

use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::server::{audit, require_actor, ApiError, ConsoleState};

/// Settings keys owned by this module.
const REMOTE: &str = "security.remote_bind";
const TOKEN_HASH: &str = "security.token_hash";

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/security", get(snapshot))
        .route("/api/security/remote", put(set_remote))
        .route("/api/security/token", post(rotate_token))
}

async fn snapshot(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let settings = tokio::task::spawn_blocking(move || {
        (
            crate::api_settings::effective_bool(&store, REMOTE),
            store.get_setting(TOKEN_HASH),
        )
    })
    .await;
    match settings {
        Ok((remote, hash)) => {
            let token_set = hash
                .ok()
                .flatten()
                .is_some_and(|value| !value.trim().is_empty());
            Json(json!({
                "remote": remote,
                "active_remote": state.remote_bind(),
                "token_set": token_set,
                "port": state.port(),
                "requires_restart": remote != state.remote_bind(),
            }))
            .into_response()
        }
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct RemoteRequest {
    remote: bool,
}

async fn set_remote(
    State(state): State<Arc<ConsoleState>>,
    Json(body): Json<RemoteRequest>,
) -> Response {
    if !body.remote {
        let store = state.store_handle();
        let written = tokio::task::spawn_blocking(move || store.set_setting(REMOTE, "false")).await;
        return match written {
            Ok(Ok(())) => {
                audit(
                    &state,
                    &require_actor(),
                    "security.remote",
                    "security",
                    json!({ "remote": false }),
                    None,
                );
                Json(json!({ "remote": false, "requires_restart": true })).into_response()
            }
            Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
            Err(error) => ApiError::internal(error.to_string()).into_response(),
        };
    }

    // Enabling always leaves a usable token behind: mint one when this is the
    // first time, otherwise reuse the stored hash and return no plaintext.
    let store = state.store_handle();
    let outcome =
        tokio::task::spawn_blocking(move || -> Result<Option<String>, eltdx_store::StoreError> {
            let existing = store.get_setting(TOKEN_HASH)?;
            let minted = match existing.filter(|value| !value.trim().is_empty()) {
                Some(_) => None,
                None => {
                    let token = crate::auth::random_token();
                    store.set_setting(TOKEN_HASH, &crate::auth::hash_token(&token))?;
                    Some(token)
                }
            };
            store.set_setting(REMOTE, "true")?;
            Ok(minted)
        })
        .await;

    match outcome {
        Ok(Ok(token)) => {
            audit(
                &state,
                &require_actor(),
                "security.remote",
                "security",
                json!({ "remote": true, "minted": token.is_some() }),
                None,
            );
            Json(json!({
                "remote": true,
                "token": token,
                "requires_restart": true,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn rotate_token(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let outcome =
        tokio::task::spawn_blocking(move || -> Result<String, eltdx_store::StoreError> {
            let token = crate::auth::random_token();
            store.set_setting(TOKEN_HASH, &crate::auth::hash_token(&token))?;
            Ok(token)
        })
        .await;
    match outcome {
        Ok(Ok(token)) => {
            audit(
                &state,
                &require_actor(),
                "security.token",
                "security",
                json!({ "rotated": true }),
                None,
            );
            Json(json!({ "token": token, "requires_restart": true })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}
