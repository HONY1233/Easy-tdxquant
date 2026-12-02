//! Server-push of the local change log over WebSocket.
//!
//! `/api/data/changes` is a cursor over `change_log`; this endpoint keeps the
//! same cursor but pushes new rows instead of waiting for a poll. It is
//! deliberately independent of the live-quote stream (`/api/stream`), which is
//! opt-in and consumes gateway sockets: reading local SQLite must not.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Value};

use crate::server::ConsoleState;

const MIN_POLL: Duration = Duration::from_millis(250);
const MAX_POLL: Duration = Duration::from_secs(60);
const BATCH: i64 = 200;
/// Rows pushed before yielding back to the socket, so a large backlog cannot
/// starve a client that wants to disconnect.
const MAX_BATCHES_PER_TICK: usize = 10;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new().route("/api/data/stream", get(upgrade))
}

async fn upgrade(State(state): State<Arc<ConsoleState>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| session(socket, state))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Subscribe {
    since_seq: i64,
    dataset: Option<String>,
    poll: Duration,
}

impl Default for Subscribe {
    fn default() -> Self {
        Self {
            since_seq: 0,
            dataset: None,
            poll: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Command {
    Subscribe(Subscribe),
    Ping,
}

fn parse_command(text: &str) -> Result<Command, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let kind = value["type"]
        .as_str()
        .ok_or_else(|| "type must be a string".to_owned())?;
    match kind {
        "ping" => Ok(Command::Ping),
        "subscribe" => {
            let mut subscribe = Subscribe::default();
            match value.get("since_seq") {
                None | Some(Value::Null) => {}
                Some(Value::Number(_)) => {
                    subscribe.since_seq = value["since_seq"]
                        .as_i64()
                        .filter(|seq| *seq >= 0)
                        .ok_or_else(|| "since_seq must be a non-negative integer".to_owned())?;
                }
                Some(_) => return Err("since_seq must be a non-negative integer".to_owned()),
            }
            match value.get("dataset") {
                None | Some(Value::Null) => {}
                Some(Value::String(dataset)) if !dataset.trim().is_empty() => {
                    subscribe.dataset = Some(dataset.trim().to_owned());
                }
                Some(_) => return Err("dataset must be a non-empty string".to_owned()),
            }
            match value.get("poll_ms") {
                None | Some(Value::Null) => {}
                Some(value) => {
                    let poll = value
                        .as_u64()
                        .ok_or_else(|| "poll_ms must be a positive integer".to_owned())?;
                    subscribe.poll = Duration::from_millis(poll).clamp(MIN_POLL, MAX_POLL);
                }
            }
            Ok(Command::Subscribe(subscribe))
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn text(value: &Value) -> Message {
    Message::Text(value.to_string().into())
}

async fn send(socket: &mut WebSocket, value: &Value) -> bool {
    socket.send(text(value)).await.is_ok()
}

async fn session(mut socket: WebSocket, state: Arc<ConsoleState>) {
    let store = state.store_handle();
    let latest = {
        let store = Arc::clone(&store);
        tokio::task::spawn_blocking(move || store.latest_change_seq())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0)
    };
    if !send(
        &mut socket,
        &json!({
            "type": "hello",
            "latest_seq": latest,
            "endpoint": "/api/data/stream",
            "commands": ["subscribe", "ping"],
        }),
    )
    .await
    {
        return;
    }

    let mut subscription: Option<Subscribe> = None;
    let mut cursor = 0i64;
    loop {
        let wait = subscription
            .as_ref()
            .map_or(Duration::from_secs(60), |subscribe| subscribe.poll);
        let slept = tokio::time::sleep(wait);
        tokio::select! {
            message = socket.recv() => {
                match message {
                    Some(Ok(Message::Text(raw))) => match parse_command(&raw) {
                        Ok(Command::Ping) => {
                            if !send(&mut socket, &json!({"type": "pong"})).await {
                                return;
                            }
                        }
                        Ok(Command::Subscribe(subscribe)) => {
                            cursor = subscribe.since_seq;
                            let latest = {
                                let store = Arc::clone(&store);
                                tokio::task::spawn_blocking(move || store.latest_change_seq())
                                    .await
                                    .ok()
                                    .and_then(Result::ok)
                                    .unwrap_or(cursor)
                            };
                            let reply = json!({
                                "type": "subscribed",
                                "since_seq": subscribe.since_seq,
                                "dataset": subscribe.dataset,
                                "poll_ms": subscribe.poll.as_millis(),
                                "latest_seq": latest,
                            });
                            subscription = Some(subscribe);
                            if !send(&mut socket, &reply).await {
                                return;
                            }
                        }
                        Err(error) => {
                            if !send(&mut socket, &json!({"type": "error", "message": error})).await {
                                return;
                            }
                        }
                    },
                    Some(Ok(Message::Close(_))) | None => return,
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => {}
                    Some(Err(_)) => return,
                }
            }
            _ = slept => {
                let Some(subscribe) = subscription.as_ref() else {
                    continue;
                };
                for _ in 0..MAX_BATCHES_PER_TICK {
                    let store = Arc::clone(&store);
                    let dataset = subscribe.dataset.clone();
                    let since = cursor;
                    let batch = tokio::task::spawn_blocking(move || {
                        store.changes_since(since, dataset.as_deref(), BATCH)
                    })
                    .await;
                    let changes = match batch {
                        Ok(Ok(changes)) => changes,
                        Ok(Err(error)) => {
                            if !send(&mut socket, &json!({
                                "type": "error",
                                "message": error.to_string(),
                            }))
                            .await
                            {
                                return;
                            }
                            break;
                        }
                        Err(error) => {
                            if !send(&mut socket, &json!({
                                "type": "error",
                                "message": error.to_string(),
                            }))
                            .await
                            {
                                return;
                            }
                            break;
                        }
                    };
                    if changes.is_empty() {
                        break;
                    }
                    let full = changes.len() as i64 == BATCH;
                    let next_seq = changes.last().map_or(cursor, |change| change.seq);
                    let event = json!({
                        "type": "data.change",
                        "since_seq": cursor,
                        "next_seq": next_seq,
                        "changes": changes,
                    });
                    cursor = next_seq;
                    if !send(&mut socket, &event).await {
                        return;
                    }
                    if !full {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn subscribe_defaults_to_an_unbounded_cursor() {
        let command = parse_command(r#"{"type":"subscribe"}"#).unwrap();
        assert_eq!(command, Command::Subscribe(Subscribe::default()));
    }

    #[test]
    fn subscribe_reads_cursor_dataset_and_poll() {
        let command = parse_command(
            r#"{"type":"subscribe","since_seq":42,"dataset":"klines","poll_ms":500}"#,
        )
        .unwrap();
        assert_eq!(
            command,
            Command::Subscribe(Subscribe {
                since_seq: 42,
                dataset: Some("klines".to_owned()),
                poll: Duration::from_millis(500),
            })
        );
    }

    #[test]
    fn poll_is_clamped_and_bad_input_is_rejected() {
        let Command::Subscribe(subscribe) =
            parse_command(r#"{"type":"subscribe","poll_ms":1}"#).unwrap()
        else {
            panic!("expected subscribe");
        };
        assert_eq!(subscribe.poll, MIN_POLL);

        assert!(parse_command(r#"{"type":"subscribe","since_seq":-1}"#).is_err());
        assert!(parse_command(r#"{"type":"subscribe","dataset":""}"#).is_err());
        assert!(parse_command(r#"{"type":"subscribe","poll_ms":"fast"}"#).is_err());
        assert!(parse_command(r#"{"type":"nope"}"#).is_err());
        assert!(parse_command("not json").is_err());
        assert_eq!(parse_command(r#"{"type":"ping"}"#).unwrap(), Command::Ping);
    }
}
