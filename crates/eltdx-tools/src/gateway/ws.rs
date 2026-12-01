use std::collections::{hash_map::RandomState, HashMap, VecDeque};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use eltdx::{
    CancellationToken, ErrorKind, OperationOptions, PushEvent, RawPolicy, SecurityId, Subscription,
    SubscriptionOptions, TdxClient,
};
use futures_util::sink::SinkExt;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::rpc::{quote, securities, Result, RpcError};
use super::{dispatch, App};

const MAX_EVENTS: usize = 256;
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default)]
pub(super) struct Subscriptions(Arc<Mutex<HashMap<String, Registration>>>, Arc<AtomicUsize>);

impl Subscriptions {
    /// Atomically takes `groups` connection slots, or refuses.
    ///
    /// Check-then-insert cannot work here: establishing a subscription awaits a
    /// blocking task, so two callers can both observe "one slot free" and both
    /// proceed. A counter makes the decision and the reservation one step.
    fn try_reserve(&self, groups: usize, limit: usize) -> bool {
        let mut current = self.1.load(Ordering::Acquire);
        loop {
            // `checked_add` because the standalone gateway runs with
            // `usize::MAX` as its limit, where the sum can overflow rather than
            // exceed.
            let Some(next) = current.checked_add(groups) else {
                return false;
            };
            if next > limit {
                return false;
            }
            match self
                .1
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    fn release(&self, groups: usize) {
        // Saturating rather than `fetch_sub`: a double release would wrap the
        // counter to `usize::MAX` and quietly disable the limit forever.
        let _ = self
            .1
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                Some(current.saturating_sub(groups))
            });
    }
}

struct Registration {
    peer: u64,
    token: CancellationToken,
    /// Slots this registration holds, so releasing it gives back exactly what it
    /// took rather than assuming one.
    groups: usize,
}

pub(super) struct Peer {
    id: u64,
    subscriptions: Subscriptions,
    events: Arc<Events>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Ok(mut registrations) = self.subscriptions.0.lock() {
            registrations.retain(|_, registration| {
                if registration.peer == self.id {
                    registration.token.cancel();
                    self.subscriptions.release(registration.groups);
                    false
                } else {
                    true
                }
            });
        }
    }
}

#[derive(Default)]
struct Events {
    queue: Mutex<VecDeque<Value>>,
    ready: Notify,
}

impl Events {
    fn push(&self, value: Value) {
        if let Ok(mut queue) = self.queue.lock() {
            if queue.len() == MAX_EVENTS {
                queue.pop_front();
            }
            queue.push_back(value);
            self.ready.notify_one();
        }
    }

    async fn next(&self) -> Option<Value> {
        loop {
            if let Some(event) = self.queue.lock().ok()?.pop_front() {
                return Some(event);
            }
            self.ready.notified().await;
        }
    }
}

pub(super) async fn upgrade(State(app): State<App>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| session(socket, app))
}

/// How often the server pings an otherwise idle peer.
///
/// Browsers cannot send ping frames from JavaScript, so the server has to
/// originate them. A live tab answers a ping automatically, which turns silence
/// into evidence instead of ambiguity.
const HEARTBEAT: Duration = Duration::from_secs(30);

/// No frame of any kind for this long means the connection is gone.
///
/// Without this a half-open socket — laptop suspended, network dropped — never
/// returns its subscription slots. The console has no way to notice, so the
/// live endpoint stays starved until the process is restarted, and the only
/// symptom is "no live-quote connection left" on the next client.
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

/// Overridable only so the timeout can be exercised in seconds instead of
/// minutes; the constants above are what production should use. The same
/// escape hatch the scheduler uses for its tick interval.
fn seconds_from_env(key: &str, fallback: Duration) -> Duration {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| Duration::from_secs(seconds.clamp(1, 3600)))
        .unwrap_or(fallback)
}

fn as_text(value: Value) -> Message {
    Message::Text(value.to_string().into())
}

async fn session(mut socket: WebSocket, app: App) {
    let peer = Peer {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        subscriptions: app.subscriptions.clone(),
        events: Arc::new(Events::default()),
    };
    let mut shutdown = app.shutdown.clone();
    let idle_timeout = seconds_from_env("ELTDX_WS_IDLE_SECONDS", IDLE_TIMEOUT);
    let mut heartbeat =
        tokio::time::interval(seconds_from_env("ELTDX_WS_HEARTBEAT_SECONDS", HEARTBEAT));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // `interval` completes its first tick immediately; consuming it here keeps
    // the first ping a full period away instead of firing during the handshake.
    heartbeat.tick().await;
    let mut last_seen = Instant::now();
    loop {
        if *shutdown.borrow() {
            break;
        }
        // Heartbeat is polled before `events` on purpose: an active
        // subscription keeps `events` permanently ready, and with `biased` a
        // later branch would then never be reached.
        let outgoing = tokio::select! {
            biased;
            _ = shutdown.changed() => break,
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    last_seen = Instant::now();
                    match serde_json::from_str(text.as_str()) {
                        Ok(body) => tokio::select! {
                            _ = shutdown.changed() => break,
                            (_, response) = dispatch(app.clone(), body, Some(&peer)) => as_text(response),
                        },
                        Err(error) => as_text(RpcError::value(format!("{error}")).envelope(Value::Null)),
                    }
                }
                Some(Ok(Message::Binary(_))) => as_text(RpcError::internal("WebSocket JSON messages must be text").envelope(Value::Null)),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                    last_seen = Instant::now();
                    continue;
                }
                _ => break,
            },
            _ = heartbeat.tick() => {
                if last_seen.elapsed() >= idle_timeout {
                    break;
                }
                Message::Ping(Vec::new().into())
            }
            event = peer.events.next() => match event {
                Some(event) => as_text(event),
                None => break,
            }
        };
        if !matches!(
            tokio::select! {
                _ = shutdown.changed() => break,
                sent = socket.send(outgoing) => sent,
            },
            Ok(())
        ) {
            break;
        }
    }
    // Leaving the loop only drops the socket, and a dropped socket sends no
    // close frame — the peer then reports 1006 (abnormal) even when the client
    // unsubscribed and closed on purpose. Client reconnect logic reads 1006 as
    // a network fault, so an orderly end has to be stated explicitly.
    // This has to be the sink's `close`, not `send(Message::Close)`: once the
    // peer's Close has been read, tungstenite refuses further sends.
    let _ = socket.close().await;
}

/// A subscription plus the accounting needed when part of a batch was dropped.
struct Attempt {
    pair: (Value, Subscription),
    subscribed: Vec<SecurityId>,
    skipped: Vec<(String, String)>,
    /// The error the whole batch produced, kept so the caller can explain *why*
    /// some codes are missing instead of only listing which ones.
    partial_error: Option<String>,
}

/// Opens the depth snapshot, then the live subscription.
///
/// Order matters: the snapshot is what a client renders before the first push
/// arrives, so a subscription without it would show an empty panel.
fn open_subscription(
    client: &TdxClient,
    ids: &[SecurityId],
    options: &OperationOptions,
) -> Result<(Value, Subscription)> {
    let initial = quote::refresh_page(&client.quotes().depth(ids, options)?);
    let subscription = client
        .quotes()
        .subscribe(ids, &SubscriptionOptions::default(), options)?;
    Ok((initial, subscription))
}

/// Halving search over a batch predicate.
///
/// Linear probing would cost one round trip per code — 100 on a full batch.
/// Halving costs `O(k log n)` where `k` is the number of rejected codes, and
/// rejected codes are normally rare. Both are bounded by the 100-code cap on a
/// subscribe request.
///
/// The predicate is injected rather than called directly so the search itself
/// is testable without a gateway.
fn partition_by<F>(
    ids: &[SecurityId],
    probe: &mut F,
    good: &mut Vec<SecurityId>,
    bad: &mut Vec<(String, String)>,
) where
    F: FnMut(&[SecurityId]) -> std::result::Result<(), String>,
{
    if ids.is_empty() {
        return;
    }
    match probe(ids) {
        Ok(()) => good.extend_from_slice(ids),
        Err(error) if ids.len() == 1 => bad.push((format!("{}", ids[0]), error)),
        Err(_) => {
            let (left, right) = ids.split_at(ids.len() / 2);
            partition_by(left, probe, good, bad);
            partition_by(right, probe, good, bad);
        }
    }
}

/// Splits `ids` until the codes the gateway rejects are isolated.
///
/// `quotes.subscribe` is the only honest probe: it needs per-security price
/// precision, while `depth` answers for codes that `subscribe` refuses — so
/// probing with the snapshot would report codes as usable that still break the
/// batch.
fn partition_subscribable(
    client: &TdxClient,
    ids: &[SecurityId],
    good: &mut Vec<SecurityId>,
    bad: &mut Vec<(String, String)>,
) {
    let options = OperationOptions::default().with_raw(RawPolicy::RetainPayload);
    let mut probe = |batch: &[SecurityId]| -> std::result::Result<(), String> {
        match client
            .quotes()
            .subscribe(batch, &SubscriptionOptions::default(), &options)
        {
            // The probe only answers "can this batch be subscribed"; the
            // connection it holds is not the one the caller ends up using.
            Ok(mut subscription) => {
                let _ = subscription.close();
                Ok(())
            }
            Err(error) => Err(error.message().to_owned()),
        }
    };
    partition_by(ids, &mut probe, good, bad);
}

pub(super) async fn subscribe(app: &App, peer: &Peer, params: Value) -> Result<Value> {
    let params = params
        .as_object()
        .ok_or_else(|| RpcError::request("quotes.subscribe params must be an object"))?;
    let values = params
        .get("codes")
        .filter(|value| value.is_string() || value.is_array())
        .ok_or_else(|| RpcError::request("quotes.subscribe requires a codes array"))?;
    if let Some(values) = values.as_array() {
        if values.is_empty() {
            return Err(RpcError::request("codes must not be empty"));
        }
        if values.len() > 100 {
            return Err(RpcError::request("codes accepts at most 100 securities"));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let ids = securities(values)
        .map_err(|error| RpcError::request(error.message()))?
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect::<Vec<_>>();
    // One connection group per 100 securities, pinned for the life of the
    // subscription. The per-request cap above already forces one group, but the
    // *cumulative* count is what starves an embedder sharing the pool, so the
    // reservation is what gets checked.
    let groups = ids.len().div_ceil(100);
    if !app
        .subscriptions
        .try_reserve(groups, app.max_subscription_groups)
    {
        return Err(RpcError::request(format!(
            "no live-quote connection left: {groups} group(s) needed, {} already reserved for live quotes in total",
            app.max_subscription_groups
        )));
    }
    let client = app.client.clone();
    let probe = ids.clone();
    let built = tokio::task::spawn_blocking(move || -> Result<Attempt> {
        let options = OperationOptions::default().with_raw(RawPolicy::RetainPayload);
        match open_subscription(&client, &probe, &options) {
            Ok(pair) => Ok(Attempt {
                subscribed: probe,
                skipped: Vec::new(),
                partial_error: None,
                pair,
            }),
            // A subscribe call is atomic on the wire: one security the gateway
            // cannot price fails the whole batch and says nothing about which
            // one it was. Split until the unsubscribable codes are isolated and
            // keep the rest, so a single bad code cannot take down a watchlist.
            Err(error) if probe.len() > 1 => {
                let mut good = Vec::new();
                let mut bad = Vec::new();
                partition_subscribable(&client, &probe, &mut good, &mut bad);
                if good.is_empty() {
                    return Err(RpcError::request(format!(
                        "none of the {} securities can be subscribed (first error: {})",
                        probe.len(),
                        error.message()
                    )));
                }
                let pair = open_subscription(&client, &good, &options)?;
                Ok(Attempt {
                    subscribed: good,
                    skipped: bad,
                    partial_error: Some(error.message().to_owned()),
                    pair,
                })
            }
            Err(error) => Err(error),
        }
    })
    .await;
    let attempt = match built {
        Ok(Ok(attempt)) => attempt,
        // Every failure past the reservation has to hand the slots back, or a
        // failing subscriber would permanently shrink the pool.
        Ok(Err(error)) => {
            app.subscriptions.release(groups);
            return Err(error);
        }
        Err(error) => {
            app.subscriptions.release(groups);
            return Err(RpcError::internal(format!("{error}")));
        }
    };
    let (initial, mut subscription) = attempt.pair;
    let codes = attempt
        .subscribed
        .iter()
        .map(|id| format!("{id}"))
        .collect::<Vec<_>>();
    let skipped = attempt.skipped;
    let partial_error = attempt.partial_error;
    // Hand back the groups the dropped codes no longer need, and record what is
    // actually held: releasing on unsubscribe uses this number.
    let groups = attempt.subscribed.len().div_ceil(100);
    let reserved = ids.len().div_ceil(100);
    if reserved > groups {
        app.subscriptions.release(reserved - groups);
    }

    let serial = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let high = (RandomState::new().hash_one(serial) & !0xf000) | 0x4000;
    let low = (RandomState::new().hash_one(serial) & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    let id = format!("{high:016x}{low:016x}");
    let token = CancellationToken::default();
    let registered = app
        .subscriptions
        .0
        .lock()
        .map_err(|_| RpcError::internal("subscription registry unavailable"))
        .map(|mut registry| {
            registry.insert(
                id.clone(),
                Registration {
                    peer: peer.id,
                    token: token.clone(),
                    groups,
                },
            );
        });
    if let Err(error) = registered {
        // The reservation was already taken above; a registry that cannot record
        // it must not keep the slots.
        app.subscriptions.release(groups);
        let _ = subscription.close();
        return Err(error);
    }
    let events = Arc::clone(&peer.events);
    let subscription_id = id.clone();
    tokio::task::spawn_blocking(move || {
        let options = OperationOptions::default()
            .with_timeout(Duration::from_millis(500))
            .with_cancellation(token.clone());
        while !token.is_cancelled() {
            let event = match subscription.next_event(&options) {
                Ok(Some(PushEvent::Update(record))) => json!({
                    "event": "quote", "subscription_id": subscription_id, "data": quote::update(&record)
                }),
                Ok(Some(PushEvent::Gap(gap))) => json!({
                    "event": "error", "subscription_id": subscription_id,
                    "error": {"type": "PushOverflowError", "message": format!("lost {} push events ({:?})", gap.dropped(), gap.reason())}
                }),
                Ok(None) => break,
                Ok(Some(_)) => continue,
                Err(error) if error.kind() == ErrorKind::Timeout => continue,
                Err(_) if token.is_cancelled() => break,
                Err(error) => {
                    events.push(json!({"event": "error", "subscription_id": subscription_id, "error": RpcError::from(error).detail()}));
                    break;
                }
            };
            if !token.is_cancelled() {
                events.push(event);
            }
        }
        let _ = subscription.close();
    });
    Ok(json!({
        "subscription_id": id,
        "codes": codes,
        "initial": initial,
        // Codes the gateway refused. Reported rather than silently dropped: a
        // watchlist that quietly lost three names looks identical to one that
        // never had them, and the user has no way to notice.
        "skipped": skipped
            .iter()
            .map(|(code, error)| json!({"code": code, "error": error}))
            .collect::<Vec<_>>(),
        "skipped_reason": partial_error,
    }))
}

pub(super) fn unsubscribe(app: &App, params: Value) -> Result<Value> {
    let params = params
        .as_object()
        .ok_or_else(|| RpcError::request("quotes.unsubscribe params must be an object"))?;
    let id = params
        .get("subscription_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RpcError::request("quotes.unsubscribe requires a subscription_id string"))?;
    let removed = app
        .subscriptions
        .0
        .lock()
        .map_err(|_| RpcError::internal("subscription registry unavailable"))?
        .remove(id);
    if let Some(registration) = &removed {
        registration.token.cancel();
        // Explicit unsubscribe must free the slots just like a dropped peer does,
        // otherwise a client that re-subscribes slowly runs the counter up.
        app.subscriptions.release(registration.groups);
    }
    Ok(json!({"subscription_id": id, "removed": removed.is_some()}))
}

#[cfg(test)]
mod tests {
    use super::{partition_by, securities, SecurityId, Subscriptions};

    fn ids(codes: &[&str]) -> Vec<SecurityId> {
        let value = serde_json::json!(codes);
        match securities(&value) {
            Ok(ids) => ids,
            Err(error) => panic!("codes: {}", error.message()),
        }
    }

    fn code(id: &SecurityId) -> String {
        format!("{id}")
    }

    #[test]
    fn a_single_bad_code_does_not_take_down_the_batch() {
        // 32 codes with one rejection: this is the size where halving actually
        // pays. Linear probing would need up to 32 calls; halving needs about
        // two per level.
        let codes: Vec<String> = (1..=32).map(|i| format!("sz{i:06}")).collect();
        let code_refs: Vec<&str> = codes.iter().map(String::as_str).collect();
        let all = ids(&code_refs);
        let rejected = code(&all[10]);
        let mut good = Vec::new();
        let mut bad = Vec::new();
        let mut probes = 0_usize;
        let mut probe = |batch: &[SecurityId]| {
            probes += 1;
            if batch.iter().any(|id| code(id) == rejected) {
                Err("no price precision for this security".to_owned())
            } else {
                Ok(())
            }
        };
        partition_by(&all, &mut probe, &mut good, &mut bad);

        assert_eq!(
            bad,
            vec![(rejected, "no price precision for this security".to_owned())]
        );
        assert_eq!(good.len(), 31);
        assert!(
            probes < 20,
            "expected a halving search over 32 codes, used {probes} probes"
        );
    }

    #[test]
    fn a_clean_batch_costs_exactly_one_probe() {
        let all = ids(&["sz000001", "sz000002", "sz000003"]);
        let mut good = Vec::new();
        let mut bad = Vec::new();
        let mut probes = 0_usize;
        let mut probe = |_: &[SecurityId]| {
            probes += 1;
            Ok(())
        };
        partition_by(&all, &mut probe, &mut good, &mut bad);
        assert_eq!(probes, 1);
        assert_eq!(good.len(), 3);
        assert!(bad.is_empty());
    }

    #[test]
    fn a_fully_rejected_batch_reports_every_code() {
        let all = ids(&["sz000001", "sz000002", "sz000003"]);
        let mut good = Vec::new();
        let mut bad = Vec::new();
        let mut probe = |_: &[SecurityId]| Err("unsubscribable".to_owned());
        partition_by(&all, &mut probe, &mut good, &mut bad);
        assert!(good.is_empty());
        assert_eq!(bad.len(), 3);
        // Every code is named, so the caller can tell the user which ones.
        let mut named: Vec<String> = bad.into_iter().map(|(code, _)| code).collect();
        named.sort();
        let mut expected: Vec<String> = all.iter().map(code).collect();
        expected.sort();
        assert_eq!(named, expected);
    }

    #[test]
    fn reservations_stop_at_the_limit() {
        let slots = Subscriptions::default();
        assert!(slots.try_reserve(1, 2));
        assert!(slots.try_reserve(1, 2));
        // The third subscriber is the one that used to starve collection.
        assert!(!slots.try_reserve(1, 2));
    }

    #[test]
    fn releasing_frees_exactly_what_was_taken() {
        let slots = Subscriptions::default();
        assert!(slots.try_reserve(2, 2));
        assert!(!slots.try_reserve(1, 2));
        slots.release(1);
        assert!(slots.try_reserve(1, 2));
        // And not more than was released.
        assert!(!slots.try_reserve(1, 2));
    }

    #[test]
    fn releasing_twice_does_not_wrap_the_counter() {
        // `fetch_sub` would wrap to `usize::MAX` here, which reads as "unlimited"
        // and silently turns the limit off for the rest of the process.
        let slots = Subscriptions::default();
        assert!(slots.try_reserve(1, 1));
        slots.release(1);
        slots.release(1);
        assert!(slots.try_reserve(1, 1));
        assert!(!slots.try_reserve(1, 1));
    }

    #[test]
    fn an_unlimited_host_is_not_restricted() {
        // The standalone gateway keeps the old behaviour: only the pool bounds it.
        let slots = Subscriptions::default();
        assert!(slots.try_reserve(4, usize::MAX));
    }
}
