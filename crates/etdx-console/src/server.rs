//! HTTP surface of the local console: pipeline APIs and an embedded
//! data-plane proxy. No authentication layer: the CLI only accepts loopback
//! bind addresses, so the console is unreachable from other hosts.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Json, Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use etdx::TdxClient;
use etdx_store::{CollectionMode, CollectionTask, NewTask, RunSummary, Store, StoreError};
use etdx_tools::gateway::{methods_payload, GatewayHandle};
use serde::Deserialize;
use serde_json::{json, Value};
use thiserror::Error;

use crate::clock::{format_iso_utc, now_epoch, parse_iso_utc};
use crate::collect::{
    build_shards, execute_run_controlled_with_context, start_run, CollectError, Rpc, RunOptions,
    SectorDirectClients, SectorExecutionContext, SectorRpc,
};
use crate::news::scope_from_params;
use crate::retention::{prune, RetentionPolicy, RetentionReport};
use crate::rpc::ThrottledRpc;
use crate::runs::RunRegistry;
use crate::schedule::{next_due, Schedule};

const SERVICE: &str = "etdx-console";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Every state-changing action is attributed to this actor in the audit log.
const LOCAL_ACTOR: &str = "local";

#[derive(Debug, Error)]
pub enum ConsoleError {
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("client: {0}")]
    Client(#[from] etdx::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("config: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone)]
pub struct ConsoleConfig {
    pub bind: IpAddr,
    pub port: u16,
    pub db_path: PathBuf,
    /// Gateway wire connections.
    ///
    /// A single `TdxClient` holds one connection and serialises every request
    /// on it, so collection throughput is bounded by this number, not by
    /// `concurrency`. Measured on 800 symbols in eight shards: `concurrency = 8`
    /// with one connection failed 6 of 8 shards (`operation deadline elapsed`),
    /// while `pool_size = 8` finished the same work in 6.4 s versus 49.2 s at
    /// concurrency 1 — a linear 7.7x. Keep it at or above the highest
    /// `concurrency` any task uses.
    pub pool_size: usize,
    /// Wire connections handed to the live-quote WebSocket, carved out of
    /// `pool_size`.
    ///
    /// Zero (the default) means the endpoint is not mounted at all. That
    /// default is deliberate: a subscription pins one socket per 100 securities
    /// for as long as it lives, and nothing in the console can see when it ends,
    /// so the only safe accounting is a static reservation. Collection is then
    /// limited to `pool_size - stream_conns` requests in flight, which is what
    /// `ThrottledRpc` is told to allow.
    pub stream_conns: usize,
    /// When set, `/api/*` requires this token and mutating calls must be
    /// same-origin. Browser mode sets a per-process plaintext token; LAN mode
    /// sets a hash read from settings.
    pub token: Option<crate::auth::Token>,
    /// Whether `POST /api/console/restart` may stop and rebind this process.
    /// Only the browser entry point owns a supervisor loop; the desktop window
    /// and the standalone binary leave it off.
    pub restartable: bool,
}

/// Why `run` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Served {
    /// Shutdown requested (Ctrl+C or process end).
    Stopped,
    /// A restart was requested; the caller should start a new instance, which
    /// re-reads the port and bind address from settings.
    Restarted,
}

/// Lets a handler ask the caller to stop and start again.
#[derive(Clone)]
pub struct RestartControl {
    requested: Arc<AtomicBool>,
    sender: tokio::sync::watch::Sender<()>,
}

impl RestartControl {
    fn new() -> (Self, tokio::sync::watch::Receiver<()>) {
        let (sender, receiver) = tokio::sync::watch::channel(());
        (
            Self {
                requested: Arc::new(AtomicBool::new(false)),
                sender,
            },
            receiver,
        )
    }

    pub fn request(&self) {
        self.requested.store(true, Ordering::SeqCst);
        let _ = self.sender.send(());
    }

    fn was_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }
}

/// Default gateway pool. Matches the per-task concurrency ceiling, so a task
/// running at its maximum does not queue behind itself.
pub const DEFAULT_POOL_SIZE: usize = 8;

/// Live-quote endpoint. Mounted only when sockets are reserved for it.
pub const STREAM_PATH: &str = "/api/stream";

/// Securities one reserved socket carries.
///
/// Mirrors the gateway's grouping (`ids.len().div_ceil(100)`); the same 100 is
/// the cap on a single `quotes.subscribe` call.
pub const STREAM_CODES_PER_SOCKET: usize = 100;

/// Hard cap: each connection costs a login and a heartbeat. Measured stable at
/// 8; beyond that the win is small and the upstream starts looking like abuse.
pub const MAX_POOL_SIZE: usize = 32;

/// Which data-out surfaces answer right now.
///
/// Atomic rather than a router rebuild: axum routers are immutable once built,
/// so a toggle writes a flag here and the gates below turn it into 404. That
/// also keeps the endpoint list stable for the UI — no "route disappeared".
pub struct Egress {
    rest: AtomicBool,
    csv: AtomicBool,
    stream: AtomicBool,
    quotes: AtomicBool,
    mcp: AtomicBool,
}

impl Egress {
    fn from_store(store: &Store) -> Self {
        let read = |key: &str| AtomicBool::new(crate::api_settings::effective_bool(store, key));
        Self {
            rest: read("egress.rest.enabled"),
            csv: read("egress.csv.enabled"),
            stream: read("egress.stream.enabled"),
            quotes: read("egress.quotes.enabled"),
            mcp: read("egress.mcp.enabled"),
        }
    }

    pub fn rest(&self) -> bool {
        self.rest.load(Ordering::Relaxed)
    }

    pub fn csv(&self) -> bool {
        self.csv.load(Ordering::Relaxed)
    }

    pub fn stream(&self) -> bool {
        self.stream.load(Ordering::Relaxed)
    }

    pub fn quotes(&self) -> bool {
        self.quotes.load(Ordering::Relaxed)
    }

    pub fn mcp(&self) -> bool {
        self.mcp.load(Ordering::Relaxed)
    }
}

/// Runtime facts the state has to report and enforce, kept separate from the
/// data plane so the constructor does not grow one parameter per feature.
pub struct RuntimeInfo {
    pub pool_size: usize,
    pub stream_conns: usize,
    pub port: u16,
    pub remote_bind: bool,
    pub token: Option<crate::auth::Token>,
    pub restart: Option<RestartControl>,
}

pub struct ConsoleState {
    store: Arc<Store>,
    gateway: GatewayHandle,
    rpc: ThrottledRpc,
    runs: RunRegistry,
    started: Instant,
    counts: Mutex<CountCache>,
    /// Sockets reserved for the live-quote endpoint; zero means it is not
    /// mounted and collection owns the whole pool.
    stream_conns: usize,
    /// Gateway connections this process owns.
    pool_size: usize,
    /// Data-out switches, read by the router gates on every request.
    egress: Egress,
    /// Port this process actually bound, so the settings API can tell a saved
    /// port apart from the one still in effect.
    port: u16,
    /// True when the listener is bound beyond loopback. Read by the security
    /// snapshot so a saved setting and the live posture can be told apart.
    remote_bind: bool,
    /// Access token for browser/LAN mode; `None` keeps the historical loopback
    /// behaviour where the port is the only boundary.
    token: Option<crate::auth::Token>,
    /// Present only when the caller can restart the process.
    restart: Option<RestartControl>,
    /// Per-IP request budget for the data-out plane, mirrored from settings so
    /// the gate does not hit SQLite on every request.
    rate_limit: AtomicU32,
    limiter: crate::rate_limit::RateLimiter,
    /// Prevents overlapping scheduled T1 fact syncs.
    fact_sync_in_flight: AtomicBool,
    /// One-time tickets for WebSocket handshakes.
    tickets: crate::ws_ticket::TicketStore,
    /// Seven-day call counters shown on the egress page.
    stats: crate::call_stats::CallStats,
    /// Code → name index and market completeness cache for the data page.
    stock_index: crate::api_stocks::StockIndex,
    coverage: crate::api_stocks::CoverageCache,
    /// Industry / concept boards from the gateway's resource files.
    boards: crate::api_boards::BoardService,
    /// Cailianshe client clone used to fetch telegraph images on demand.
    news_cls: etdx::news::ClsClient,
    /// Serializes media cache misses so concurrent cards share one fetch.
    news_media_lock: tokio::sync::Mutex<()>,
    /// CNINFO public-disclosure client.
    cninfo: etdx::cninfo::CninfoClient,
    /// Serializes CNINFO PDF cache misses and manual syncs.
    cninfo_lock: tokio::sync::Mutex<()>,
    /// Short-lived cache for public market-radar API responses.
    market_cache: crate::api_market::MarketCache,
    /// Shared runtime for optional external model calls (pacing, budget, log).
    llm: crate::llm::LlmService,
    /// Process-wide Sector Center public-source pacer.
    sector_gate: Arc<etdx::sector::SectorRateGate>,
    /// Independent F10 history limiter (serial, >=300ms, daily cap).
    sector_f10_limiter: Arc<etdx::sector::F10HistoryLimiter>,
    /// Single-flight TTL cache for explicit sector refreshes.
    sector_cache: crate::api_market::MarketCache,
    /// Direct market client for sector range endpoints; shares the gate pacer.
    sector_market: Option<etdx::market::MarketClient>,
    /// Optional structured RPC override used by tests/mocks.
    sector_rpc: Option<Arc<dyn SectorRpc>>,
}

/// Table counters are full scans; the console polls the overview every 15 s.
/// Recompute at most once per [`COUNTS_TTL`] and always report the time the
/// numbers were measured, so a cached figure is never read as realtime.
const COUNTS_TTL: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct Counts {
    articles: i64,
    bodies: i64,
    payloads: i64,
    klines: i64,
    quotes: i64,
    minutes: i64,
    ticks: i64,
    f10: i64,
    financials: i64,
    capital_changes: i64,
    financial_reports: i64,
    counted_at: String,
}

#[derive(Default)]
struct CountCache {
    entry: Option<(Instant, Counts)>,
}

impl CountCache {
    /// Fresh copy of the last measurement, or `None` once it is older than the
    /// TTL (or never taken).
    fn fresh(&self) -> Option<Counts> {
        self.entry
            .as_ref()
            .filter(|(taken_at, _)| taken_at.elapsed() < COUNTS_TTL)
            .map(|(_, counts)| counts.clone())
    }

    fn store(&mut self, counts: Counts) {
        self.entry = Some((Instant::now(), counts));
    }
}

impl ConsoleState {
    pub fn new(
        store: Arc<Store>,
        gateway: GatewayHandle,
        egress: Egress,
        info: RuntimeInfo,
        news_cls: etdx::news::ClsClient,
        cninfo: etdx::cninfo::CninfoClient,
    ) -> Self {
        let policy = crate::api_settings::sector_rate_policy_from_store(&store);
        let gate = Arc::new(etdx::sector::SectorRateGate::new(policy));
        Self::new_with_sector_gate(store, gateway, egress, info, news_cls, cninfo, gate)
    }

    /// Build the state with the caller's single process-wide gate. `server::run`
    /// constructs the gate before any sector client so the pacer installed on
    /// the sector-dedicated Market/F10/Tdx clients and the one stored here are
    /// the same `Arc`. Regular market-radar and F10 clients do not use this gate.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_sector_gate(
        store: Arc<Store>,
        gateway: GatewayHandle,
        egress: Egress,
        info: RuntimeInfo,
        news_cls: etdx::news::ClsClient,
        cninfo: etdx::cninfo::CninfoClient,
        sector_gate: Arc<etdx::sector::SectorRateGate>,
    ) -> Self {
        // A subscription pins its sockets for its whole lifetime and never
        // passes through the gate, so the budget collection is allowed to use
        // has to exclude them up front. Passing the full pool here is what
        // produced `operation deadline elapsed` on 6 of 8 shards before the gate
        // existed. When live quotes are switched off those sockets are free and
        // collection gets the whole pool back.
        let collect_conns = if egress.quotes() {
            info.pool_size.saturating_sub(info.stream_conns)
        } else {
            info.pool_size
        };
        let rpc = ThrottledRpc::new(gateway.clone(), collect_conns);
        let rate_limit = crate::api_settings::effective_int(&store, "egress.rate_limit", 60);
        Self {
            store,
            gateway,
            rpc,
            runs: RunRegistry::default(),
            started: Instant::now(),
            counts: Mutex::new(CountCache::default()),
            stream_conns: info.stream_conns,
            pool_size: info.pool_size,
            egress,
            port: info.port,
            remote_bind: info.remote_bind,
            token: info.token,
            restart: info.restart,
            rate_limit: AtomicU32::new(rate_limit),
            limiter: crate::rate_limit::RateLimiter::new(),
            fact_sync_in_flight: AtomicBool::new(false),
            tickets: crate::ws_ticket::TicketStore::new(),
            stats: crate::call_stats::CallStats::new(),
            stock_index: crate::api_stocks::StockIndex::new(),
            coverage: crate::api_stocks::CoverageCache::new(),
            boards: crate::api_boards::BoardService::new(),
            news_cls,
            news_media_lock: tokio::sync::Mutex::new(()),
            cninfo,
            cninfo_lock: tokio::sync::Mutex::new(()),
            market_cache: crate::api_market::MarketCache::new(),
            llm: crate::llm::LlmService::new(),
            sector_gate,
            sector_f10_limiter: Arc::new(etdx::sector::F10HistoryLimiter::new(
                etdx::sector::F10_HISTORY_DEFAULT_DAILY_CALL_LIMIT,
            )),
            sector_cache: crate::api_market::MarketCache::new(),
            sector_market: None,
            sector_rpc: None,
        }
    }

    /// Install the direct market client used by sector range endpoints.
    pub fn with_sector_market_client(mut self, client: etdx::market::MarketClient) -> Self {
        self.sector_market = Some(client);
        self
    }

    /// Replace the structured sector RPC boundary (tests/mocks).
    pub fn with_sector_rpc(mut self, rpc: Arc<dyn SectorRpc>) -> Self {
        self.sector_rpc = Some(rpc);
        self
    }

    pub fn sector_gate(&self) -> Arc<etdx::sector::SectorRateGate> {
        Arc::clone(&self.sector_gate)
    }

    pub fn sector_cache(&self) -> &crate::api_market::MarketCache {
        &self.sector_cache
    }

    pub fn sector_f10_limiter(&self) -> Arc<etdx::sector::F10HistoryLimiter> {
        Arc::clone(&self.sector_f10_limiter)
    }

    /// True when sector refreshes may send upstream requests: either a paced
    /// direct market client or a structured RPC override is installed.
    pub(crate) fn sector_refresh_covered(&self) -> bool {
        self.sector_market.is_some() || self.sector_rpc.is_some()
    }

    /// Execution context for `sector.*` runs and explicit refreshes.
    pub fn sector_context(&self) -> SectorExecutionContext {
        let rpc: Arc<dyn SectorRpc> = match &self.sector_rpc {
            Some(rpc) => Arc::clone(rpc),
            None => Arc::new(self.gateway.clone()),
        };
        let mut context = SectorExecutionContext::new(rpc, Arc::clone(&self.sector_gate))
            .with_f10_limiter(Arc::clone(&self.sector_f10_limiter))
            .with_cninfo(self.cninfo().clone());
        if let Some(market) = &self.sector_market {
            context = context.with_direct(SectorDirectClients::new().with_market(market.clone()));
        }
        context
    }

    /// Port this process actually bound.
    pub fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn try_claim_fact_sync(&self) -> bool {
        self.fact_sync_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(crate) fn finish_fact_sync(&self) {
        self.fact_sync_in_flight.store(false, Ordering::Release);
    }

    /// Restart handle, or `None` when this mode cannot restart itself.
    pub fn restart(&self) -> Option<&RestartControl> {
        self.restart.as_ref()
    }

    /// Whether the listener is reachable from other hosts.
    pub fn remote_bind(&self) -> bool {
        self.remote_bind
    }

    /// Access token, when this instance requires one.
    pub fn token(&self) -> Option<&crate::auth::Token> {
        self.token.as_ref()
    }

    /// Requests per minute allowed for one client IP on the data-out plane.
    pub fn rate_limit(&self) -> u32 {
        self.rate_limit.load(Ordering::Relaxed)
    }

    /// Shared per-IP budget state.
    pub fn limiter(&self) -> &crate::rate_limit::RateLimiter {
        &self.limiter
    }

    /// One-time WebSocket ticket store.
    pub fn tickets(&self) -> &crate::ws_ticket::TicketStore {
        &self.tickets
    }

    /// Seven-day call counters for the egress page.
    pub fn stats(&self) -> &crate::call_stats::CallStats {
        &self.stats
    }

    /// Cached code → name index for the data page.
    pub fn stock_index(&self) -> &crate::api_stocks::StockIndex {
        &self.stock_index
    }

    /// Cached market completeness bars.
    pub fn coverage(&self) -> &crate::api_stocks::CoverageCache {
        &self.coverage
    }

    /// Cached industry / concept boards.
    pub fn boards(&self) -> &crate::api_boards::BoardService {
        &self.boards
    }

    /// Data-out switches, read on every request by the router gates.
    pub fn egress(&self) -> &Egress {
        &self.egress
    }

    /// Re-reads the switches from `settings` and rebalances the collection
    /// gate. Called after any settings write so `PUT /api/settings` and
    /// `/api/egress` cannot disagree about what is enabled.
    pub fn reload_egress(&self) {
        let read = |key: &str| crate::api_settings::effective_bool(&self.store, key);
        self.egress
            .rest
            .store(read("egress.rest.enabled"), Ordering::Relaxed);
        self.egress
            .csv
            .store(read("egress.csv.enabled"), Ordering::Relaxed);
        self.egress
            .stream
            .store(read("egress.stream.enabled"), Ordering::Relaxed);
        self.egress
            .quotes
            .store(read("egress.quotes.enabled"), Ordering::Relaxed);
        self.egress
            .mcp
            .store(read("egress.mcp.enabled"), Ordering::Relaxed);
        self.rate_limit.store(
            crate::api_settings::effective_int(&self.store, "egress.rate_limit", 60),
            Ordering::Relaxed,
        );
        self.rpc.set_capacity(self.collection_capacity());
    }

    /// Connections collection may use right now. Reserved quote sockets only
    /// count against it while the quote endpoint is actually enabled.
    fn collection_capacity(&self) -> usize {
        if self.egress.quotes() {
            self.pool_size.saturating_sub(self.stream_conns)
        } else {
            self.pool_size
        }
    }

    pub(crate) fn stream_conns(&self) -> usize {
        self.stream_conns
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Cloneable handle so background collection shares the data plane.
    ///
    /// This bypasses the concurrency gate on purpose: it serves `/api/rpc`,
    /// which is interactive and already bounded by the client's own pool.
    pub fn gateway(&self) -> GatewayHandle {
        self.gateway.clone()
    }

    pub(crate) fn news_cls(&self) -> &etdx::news::ClsClient {
        &self.news_cls
    }

    pub(crate) fn news_media_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.news_media_lock
    }

    pub(crate) fn cninfo(&self) -> &etdx::cninfo::CninfoClient {
        &self.cninfo
    }

    pub(crate) fn cninfo_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.cninfo_lock
    }

    pub(crate) fn market_cache(&self) -> &crate::api_market::MarketCache {
        &self.market_cache
    }

    pub(crate) fn llm(&self) -> &crate::llm::LlmService {
        &self.llm
    }

    /// Live-quote router, or `None` when no sockets were reserved for it.
    ///
    /// Absent by default: enabling push changes what the process does with the
    /// gateway on an ongoing basis, so it is opt-in rather than something an
    /// upgrade silently turns on.
    pub fn stream_router(&self) -> Option<Router> {
        (self.stream_conns > 0).then(|| self.gateway.ws_router(STREAM_PATH))
    }

    /// Gated handle for collection runs. Every run — manual or scheduled —
    /// must use this one so the process never asks the gateway for more
    /// concurrent requests than it has connections.
    pub fn rpc(&self) -> ThrottledRpc {
        self.rpc.clone()
    }

    /// `(available, capacity)` of the collection gate.
    pub fn gate(&self) -> (usize, usize) {
        (self.rpc.available(), self.rpc.capacity())
    }

    pub fn store_handle(&self) -> Arc<Store> {
        Arc::clone(&self.store)
    }

    /// Securities the live-quote endpoint can hold at once, or `None` when it
    /// is not mounted.
    ///
    /// This is the real ceiling on one watch list: the gateway pins a socket
    /// per [`STREAM_CODES_PER_SOCKET`] securities for the life of a
    /// subscription, so a longer list would be accepted here and then lose
    /// codes at the panel — which reads as "some stocks simply never update".
    pub(crate) fn stream_capacity(&self) -> Option<usize> {
        (self.stream_conns > 0).then(|| self.stream_conns * STREAM_CODES_PER_SOCKET)
    }

    pub fn runs(&self) -> &RunRegistry {
        &self.runs
    }
}

pub fn router(state: Arc<ConsoleState>) -> Router {
    // Taken before `state` is moved into `with_state`. Both sides are `Router<()>`
    // afterwards, so the merge is by path rather than by nesting.
    let stream = state.stream_router();
    let rest = crate::api_data::data_routes()
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            rate_gate,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            gate_rest,
        ));
    let mcp = crate::api_data::mcp_routes()
        .layer(middleware::from_fn_with_state(Arc::clone(&state), gate_mcp));
    let events = crate::api_events::routes()
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            rate_gate,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            ws_ticket_gate,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            gate_stream,
        ));
    let app = Router::new()
        .route("/", get(index))
        .route("/api/health", get(health))
        .route("/api/ws-ticket", post(ws_ticket))
        .route("/api/methods", get(methods))
        .route("/api/overview", get(overview))
        .route("/api/rpc", post(rpc))
        .route("/api/tasks", get(list_tasks).post(create_task))
        .route("/api/tasks/bulk", post(bulk_tasks))
        .route("/api/tasks/validate", post(validate_task))
        .route(
            "/api/tasks/{id}",
            axum::routing::put(update_task).delete(delete_task),
        )
        .route("/api/tasks/{id}/toggle", post(toggle_task))
        .route("/api/tasks/{id}/run", post(run_task_now))
        .route("/api/runs", get(list_runs))
        .route("/api/runs/{id}/cancel", post(cancel_run))
        .route("/api/runs/{id}/pause", post(pause_run))
        .route("/api/runs/{id}/resume", post(resume_run))
        .route("/api/maintenance/prune", post(prune_now))
        .route(
            "/api/maintenance/policy",
            get(retention_policy).put(update_retention_policy),
        )
        .merge(rest)
        .merge(events)
        .merge(mcp)
        .merge(crate::api_monitor::routes())
        .merge(crate::api_workbench::routes())
        .merge(crate::api_ops::routes())
        .merge(crate::api_market::routes())
        .merge(crate::api_sectors::routes())
        .merge(crate::api_cninfo::routes())
        .merge(crate::news_media::routes())
        .merge(crate::api_egress::routes())
        .merge(crate::api_presets::routes())
        .merge(crate::api_security::routes())
        .merge(crate::api_settings::routes())
        .merge(crate::api_stocks::routes())
        .merge(crate::api_boards::routes())
        .merge(crate::api_selfcheck::routes())
        .merge(crate::api_watchlist::routes())
        .merge(crate::api_decision::routes())
        .merge(crate::api_research::routes())
        .merge(crate::api_replay::routes())
        .merge(crate::api_briefs::routes())
        .merge(crate::api_qa::routes())
        .merge(crate::api_alerts::routes())
        .merge(crate::api_paper::routes())
        .merge(crate::api_facts::routes())
        .merge(crate::api_layer_facts::routes())
        .merge(crate::api_layer_rules::routes())
        .merge(crate::facts_sync::routes())
        .merge(crate::facts_backfill::routes());
    // The live-quote router is built by the gateway and has no state type, so
    // it gets a closure gate instead of `from_fn_with_state`.
    let quotes = stream.map(|router| {
        let state = Arc::clone(&state);
        router.layer(middleware::from_fn(move |request: Request, next: Next| {
            let state = Arc::clone(&state);
            async move {
                if !state.egress().quotes() {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if let Some(response) = ticket_gate(&state, &request) {
                    return response;
                }
                if let Some(response) = rate_gate_response(&state, &request) {
                    return response;
                }
                next.run(request).await
            }
        }))
    });
    let app = app.with_state(state.clone());
    let app = match quotes {
        Some(stream) => app.merge(stream),
        None => app,
    };
    // Outermost: token and same-origin enforcement cover every route,
    // including the live-quote WebSocket handshake.
    let auth_state = Arc::clone(&state);
    app.layer(middleware::from_fn(move |request: Request, next: Next| {
        let state = Arc::clone(&auth_state);
        async move {
            if let Some(response) = crate::auth::check(&state, &request) {
                return response;
            }
            next.run(request).await
        }
    }))
}

/// Data-out gate: 404 rather than 403, so a disabled surface does not tell a
/// caller that it exists.
async fn gate_rest(
    State(state): State<Arc<ConsoleState>>,
    request: Request,
    next: Next,
) -> Response {
    if !state.egress().rest() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !state.egress().csv() && wants_csv(request.uri().query()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

fn wants_csv(query: Option<&str>) -> bool {
    query.is_some_and(|query| query.split('&').any(|pair| pair == "format=csv"))
}

async fn gate_mcp(
    State(state): State<Arc<ConsoleState>>,
    request: Request,
    next: Next,
) -> Response {
    if !state.egress().mcp() {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

async fn gate_stream(
    State(state): State<Arc<ConsoleState>>,
    request: Request,
    next: Next,
) -> Response {
    if !state.egress().stream() {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

/// Per-IP budget gate for route groups that carry state.
async fn rate_gate(
    State(state): State<Arc<ConsoleState>>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(response) = rate_gate_response(&state, &request) {
        return response;
    }
    next.run(request).await
}

/// Ticket gate for the change feed. The live-quote router is built by the
/// gateway and calls [`ticket_gate`] directly instead.
async fn ws_ticket_gate(
    State(state): State<Arc<ConsoleState>>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(response) = ticket_gate(&state, &request) {
        return response;
    }
    next.run(request).await
}

fn rate_gate_response(state: &ConsoleState, request: &Request) -> Option<Response> {
    let limit = state.rate_limit();
    if limit > 0 {
        let ip = client_ip(request).unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        if let Err(retry_after) = state.limiter().check(ip, limit) {
            return Some(too_many_requests(retry_after));
        }
    }
    // Counted only after the gate and the limit passed, so a disabled surface
    // stays at zero and a throttled client cannot inflate the figure.
    state.stats().record(data_channel(request));
    None
}

fn data_channel(request: &Request) -> crate::call_stats::Channel {
    use crate::call_stats::Channel;
    let path = request.uri().path();
    if path == STREAM_PATH {
        Channel::Quotes
    } else if path == "/api/data/stream" {
        Channel::Stream
    } else if path.starts_with("/api/export/") || wants_csv(request.uri().query()) {
        Channel::Csv
    } else {
        Channel::Rest
    }
}

/// Validates `?ticket=` when present. A missing ticket is not an error: the
/// console page itself authenticates with the session cookie.
fn ticket_gate(state: &ConsoleState, request: &Request) -> Option<Response> {
    let ticket = query_param(request.uri().query(), "ticket")?;
    let ip = client_ip(request).unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    (!state.tickets().consume(&ticket, ip)).then(ticket_invalid)
}

fn client_ip(request: &Request) -> Option<IpAddr> {
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
pub(crate) fn test_console_state(store: Arc<Store>) -> Arc<ConsoleState> {
    let client = TdxClient::builder()
        .pool_size(1)
        .build()
        .expect("tdx client");
    let cls = etdx::news::ClsClient::builder()
        .build()
        .expect("cls client");
    let cninfo = etdx::cninfo::CninfoClient::builder()
        .build()
        .expect("cninfo client");
    let egress = Egress::from_store(&store);
    Arc::new(ConsoleState::new(
        store,
        GatewayHandle::new(client),
        egress,
        RuntimeInfo {
            pool_size: 1,
            stream_conns: 0,
            port: 8787,
            remote_bind: false,
            token: None,
            restart: None,
        },
        cls,
        cninfo,
    ))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
pub(crate) fn test_console_state_with_sector_rpc<R: SectorRpc + 'static>(
    store: Arc<Store>,
    rpc: R,
) -> Arc<ConsoleState> {
    let client = TdxClient::builder()
        .pool_size(1)
        .build()
        .expect("tdx client");
    let cls = etdx::news::ClsClient::builder()
        .build()
        .expect("cls client");
    let cninfo = etdx::cninfo::CninfoClient::builder()
        .build()
        .expect("cninfo client");
    let egress = Egress::from_store(&store);
    let gate = Arc::new(etdx::sector::SectorRateGate::new(
        etdx::sector::SectorRatePolicy::for_test(),
    ));
    Arc::new(
        ConsoleState::new_with_sector_gate(
            store,
            GatewayHandle::new(client),
            egress,
            RuntimeInfo {
                pool_size: 1,
                stream_conns: 0,
                port: 8787,
                remote_bind: false,
                token: None,
                restart: None,
            },
            cls,
            cninfo,
            gate,
        )
        .with_sector_rpc(Arc::new(rpc)),
    )
}

#[cfg(test)]
#[allow(clippy::expect_used)]
pub(crate) fn test_console_state_with_market(
    store: Arc<Store>,
    market: etdx::market::MarketClient,
) -> Arc<ConsoleState> {
    let client = TdxClient::builder()
        .pool_size(1)
        .build()
        .expect("tdx client");
    let cls = etdx::news::ClsClient::builder()
        .build()
        .expect("cls client");
    let cninfo = etdx::cninfo::CninfoClient::builder()
        .build()
        .expect("cninfo client");
    let egress = Egress::from_store(&store);
    Arc::new(ConsoleState::new(
        store,
        GatewayHandle::new(client).with_market_client(market),
        egress,
        RuntimeInfo {
            pool_size: 1,
            stream_conns: 0,
            port: 8787,
            remote_bind: false,
            token: None,
            restart: None,
        },
        cls,
        cninfo,
    ))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
pub(crate) fn test_console_state_with_cninfo(
    store: Arc<Store>,
    cninfo: etdx::cninfo::CninfoClient,
) -> Arc<ConsoleState> {
    let client = TdxClient::builder()
        .pool_size(1)
        .build()
        .expect("tdx client");
    let cls = etdx::news::ClsClient::builder()
        .build()
        .expect("cls client");
    let egress = Egress::from_store(&store);
    Arc::new(ConsoleState::new(
        store,
        GatewayHandle::new(client),
        egress,
        RuntimeInfo {
            pool_size: 1,
            stream_conns: 0,
            port: 8787,
            remote_bind: false,
            token: None,
            restart: None,
        },
        cls,
        cninfo,
    ))
}

pub(crate) fn query_param(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.to_owned())
    })
}

fn too_many_requests(retry_after: u64) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": {
                "code": "rate_limited",
                "message": format!("接出请求过于频繁，请 {retry_after} 秒后再试"),
            }
        })),
    )
        .into_response();
    if let Ok(value) = axum::http::HeaderValue::from_str(&retry_after.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

fn ticket_invalid() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": {
                "code": "ticket_invalid",
                "message": "连接票据无效或已过期，请重新获取",
            }
        })),
    )
        .into_response()
}

#[derive(Debug, Default, Deserialize)]
struct TicketRequest {
    #[serde(default)]
    channel: Option<String>,
}

/// Mints a one-time WebSocket ticket for the calling IP.
///
/// The caller is already authenticated (cookie, bearer or `?token=` on this
/// plain GET); the ticket only exists so the handshake URL never has to carry
/// the long-lived credential.
async fn ws_ticket(
    State(state): State<Arc<ConsoleState>>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Json(body): Json<TicketRequest>,
) -> Response {
    let channel = body.channel.unwrap_or_else(|| "quotes".to_owned());
    if !matches!(channel.as_str(), "quotes" | "data") {
        return ApiError::bad_request(format!("未知的通道 {channel}")).into_response();
    }
    let ticket = state.tickets().issue(address.ip());
    Json(json!({
        "ticket": ticket,
        "expires_in": crate::ws_ticket::TICKET_TTL.as_secs(),
        "channel": channel,
    }))
    .into_response()
}

/// Opens every pool connection before the first real request needs one.
///
/// A fresh instance asked for 16 in-flight requests failed **every** shard with
/// `operation deadline elapsed` in 16.0 s; the identical load a minute later
/// finished in 13.2 s with no failures. The difference is connection setup: a
/// cold `TdxClient` establishes and logs in its connections lazily, and that
/// setup was happening *inside* the 8 s request deadline of the first callers.
///
/// Awaited before the listener starts serving, because a background warm-up
/// still let the first real runs race the probes (measured: 2/8 and 3/8 shards
/// still timed out). Failures are ignored — an unreachable gateway must not stop
/// the console from starting, it just means the first run pays the cost.
///
/// The probe must be a real quote-path call. `ping` looks like a natural choice
/// and is useless: it resolves to a local `session.ping()` and returns in
/// **1.6 ms** without opening anything. One `bars.get` for a single symbol hits
/// the same pool collection uses.
async fn warm_pool(rpc: ThrottledRpc, pool_size: usize) {
    let started = std::time::Instant::now();
    let mut set = tokio::task::JoinSet::new();
    for index in 0..pool_size.max(1) {
        let rpc = rpc.clone();
        set.spawn(async move {
            let probe = std::time::Instant::now();
            let result = rpc
                .call(
                    "bars.get",
                    json!({ "code": "sh600000", "period": "day", "count": 1 }),
                )
                .await;
            if let Err(error) = &result {
                eprintln!(
                    "etdx console: warm-up probe {index} failed after {:?}: {error}",
                    probe.elapsed()
                );
            }
            result.is_ok()
        });
    }
    let mut ok = 0;
    while let Some(joined) = set.join_next().await {
        if joined.unwrap_or(false) {
            ok += 1;
        }
    }
    eprintln!(
        "etdx console: gateway warm-up {ok}/{pool_size} in {:?}",
        started.elapsed()
    );
}

/// Builds the shared state, binds the listener and serves until shutdown.
struct NewsRateSettings {
    min_interval_ms: u32,
    jitter_percent: u8,
    max_retries: u32,
    retry_base_delay_ms: u32,
    cooldown_seconds: u32,
    timeout_ms: u32,
    proxy: Option<etdx::f10::ProxyUrl>,
}

fn news_rate_settings(store: &Store, prefix: &str) -> Result<NewsRateSettings, ConsoleError> {
    let min_interval_ms =
        crate::api_settings::effective_int(store, &format!("{prefix}.min_interval_ms"), 1_200);
    let jitter_percent =
        crate::api_settings::effective_int(store, &format!("{prefix}.jitter_percent"), 15);
    let max_retries =
        crate::api_settings::effective_int(store, &format!("{prefix}.max_retries"), 2);
    let retry_base_delay_ms =
        crate::api_settings::effective_int(store, &format!("{prefix}.retry_base_delay_ms"), 2_000);
    let cooldown_seconds =
        crate::api_settings::effective_int(store, &format!("{prefix}.cooldown_seconds"), 900);
    let timeout_ms =
        crate::api_settings::effective_int(store, &format!("{prefix}.timeout_ms"), 8_000);
    let proxy_key = format!("{prefix}.proxy");
    let proxy = store.get_setting(&proxy_key)?.unwrap_or_default();
    let proxy = proxy.trim();
    let proxy =
        if proxy.is_empty() {
            None
        } else {
            Some(etdx::f10::ProxyUrl::new(proxy).map_err(|error| {
                ConsoleError::Invalid(format!("{proxy_key} is invalid: {error}"))
            })?)
        };
    Ok(NewsRateSettings {
        min_interval_ms,
        jitter_percent: u8::try_from(jitter_percent).unwrap_or(15).min(50),
        max_retries: max_retries.min(5),
        retry_base_delay_ms,
        cooldown_seconds,
        timeout_ms,
        proxy,
    })
}

fn cls_client_from_store(store: &Store) -> Result<etdx::news::ClsClient, ConsoleError> {
    let settings = news_rate_settings(store, "news.cls")?;
    etdx::news::ClsClient::builder()
        .with_min_interval(Duration::from_millis(u64::from(settings.min_interval_ms)))
        .with_jitter_percent(settings.jitter_percent)
        .with_max_retries(settings.max_retries)
        .with_retry_base_delay(Duration::from_millis(u64::from(
            settings.retry_base_delay_ms,
        )))
        .with_cooldown(Duration::from_secs(u64::from(settings.cooldown_seconds)))
        .with_timeout(Duration::from_millis(u64::from(settings.timeout_ms)))
        .with_proxy(settings.proxy)
        .build()
        .map_err(ConsoleError::Client)
}

fn sina_client_from_store(store: &Store) -> Result<etdx::news::SinaClient, ConsoleError> {
    let settings = news_rate_settings(store, "news.sina")?;
    etdx::news::SinaClient::builder()
        .with_min_interval(Duration::from_millis(u64::from(settings.min_interval_ms)))
        .with_jitter_percent(settings.jitter_percent)
        .with_max_retries(settings.max_retries)
        .with_retry_base_delay(Duration::from_millis(u64::from(
            settings.retry_base_delay_ms,
        )))
        .with_cooldown(Duration::from_secs(u64::from(settings.cooldown_seconds)))
        .with_timeout(Duration::from_millis(u64::from(settings.timeout_ms)))
        .with_proxy(settings.proxy)
        .build()
        .map_err(ConsoleError::Client)
}

pub(crate) fn cninfo_client_from_store(
    store: &Store,
) -> Result<etdx::cninfo::CninfoClient, ConsoleError> {
    let settings = news_rate_settings(store, "cninfo")?;
    let pdf_timeout_ms = crate::api_settings::effective_int(store, "cninfo.pdf_timeout_ms", 30_000);
    etdx::cninfo::CninfoClient::builder()
        .with_min_interval(Duration::from_millis(u64::from(settings.min_interval_ms)))
        .with_jitter_percent(settings.jitter_percent)
        .with_max_retries(settings.max_retries)
        .with_retry_base_delay(Duration::from_millis(u64::from(
            settings.retry_base_delay_ms,
        )))
        .with_cooldown(Duration::from_secs(u64::from(settings.cooldown_seconds)))
        .with_timeout(Duration::from_millis(u64::from(settings.timeout_ms)))
        .with_pdf_timeout(Duration::from_millis(u64::from(pdf_timeout_ms)))
        .with_proxy(settings.proxy)
        .build()
        .map_err(ConsoleError::Client)
}

fn sector_market_client_from_store(
    store: &Store,
    gate: &Arc<etdx::sector::SectorRateGate>,
) -> Result<etdx::market::MarketClient, ConsoleError> {
    let policy = gate.policy();
    // Sector settings do not declare their own proxy; reuse the market proxy.
    let proxy = news_rate_settings(store, "market")?.proxy;
    let pacer: etdx::pacing::SharedPacer = gate.clone();
    etdx::market::MarketClient::builder()
        .with_min_interval(policy.min_interval())
        .with_jitter_percent(policy.jitter_percent)
        .with_max_retries(0)
        .with_retry_base_delay(policy.retry_base_delay())
        .with_cooldown(policy.cooldown())
        .with_timeout(policy.timeout())
        .with_proxy(proxy)
        .with_request_pacer(pacer)
        .build()
        .map_err(ConsoleError::Client)
}

fn market_client_from_store(store: &Store) -> Result<etdx::market::MarketClient, ConsoleError> {
    let settings = news_rate_settings(store, "market")?;
    etdx::market::MarketClient::builder()
        .with_min_interval(Duration::from_millis(u64::from(settings.min_interval_ms)))
        .with_jitter_percent(settings.jitter_percent)
        .with_max_retries(settings.max_retries)
        .with_retry_base_delay(Duration::from_millis(u64::from(
            settings.retry_base_delay_ms,
        )))
        .with_cooldown(Duration::from_secs(u64::from(settings.cooldown_seconds)))
        .with_timeout(Duration::from_millis(u64::from(settings.timeout_ms)))
        .with_proxy(settings.proxy)
        .build()
        .map_err(ConsoleError::Client)
}

pub async fn run(config: ConsoleConfig) -> Result<Served, ConsoleError> {
    let store = Arc::new(Store::open(&config.db_path)?);
    // Seed the block only when it is missing or unusable. A valid stored port
    // is the operator's preference for the next GUI launch; overwriting it with
    // whatever port this process happened to bind would silently lose that
    // choice.
    let stored_port = store.get_setting(crate::api_settings::CONSOLE_PORT)?;
    let stored_port_usable = stored_port
        .as_deref()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .is_some_and(|port| port >= 1024);
    if !stored_port_usable {
        store.set_setting(crate::api_settings::CONSOLE_PORT, &config.port.to_string())?;
    }
    if config.pool_size == 0 || config.pool_size > MAX_POOL_SIZE {
        return Err(ConsoleError::Invalid(format!(
            "pool_size must be between 1 and {MAX_POOL_SIZE}"
        )));
    }
    // At least one socket has to stay with collection; reserving all of them
    // would leave `ThrottledRpc` with nothing to hand out.
    if config.stream_conns >= config.pool_size {
        return Err(ConsoleError::Invalid(format!(
            "stream_conns ({}) must be less than pool_size ({})",
            config.stream_conns, config.pool_size
        )));
    }
    // Sector Center has its own pacer and its own gateway clients. Market radar
    // keeps its independent `market.*` limiter/cooldown and F10 collection keeps
    // its existing transport behaviour; neither shares the sector gate.
    let sector_policy = crate::api_settings::sector_rate_policy_from_store(&store);
    let sector_gate = Arc::new(etdx::sector::SectorRateGate::new(sector_policy));
    let sector_pacer: etdx::pacing::SharedPacer = sector_gate.clone();
    let client = TdxClient::builder().pool_size(config.pool_size).build()?;
    let egress = Egress::from_store(&store);
    let (restart, restart_rx) = if config.restartable {
        let (control, receiver) = RestartControl::new();
        (Some(control), Some(receiver))
    } else {
        (None, None)
    };
    let cls = cls_client_from_store(&store)?;
    let sina = sina_client_from_store(&store)?;
    let market = market_client_from_store(&store)?;
    let sector_market = sector_market_client_from_store(&store, &sector_gate)?;
    let sector_tdx = TdxClient::builder()
        .pool_size(1)
        .with_request_pacer(Arc::clone(&sector_pacer))
        .build()?;
    let sector_gateway = GatewayHandle::new(sector_tdx).with_market_client(sector_market.clone());
    let cninfo = cninfo_client_from_store(&store)?;
    let media_cls = cls.clone();
    let state = Arc::new(
        ConsoleState::new_with_sector_gate(
            store,
            // The subscription limit mirrors the reservation: one group per reserved
            // socket. Without it a subscriber could pin more sockets than were set
            // aside and starve collection, which is exactly the failure the gate
            // exists to prevent.
            GatewayHandle::new(client)
                .with_subscription_groups(config.stream_conns)
                .with_cls_client(cls)
                .with_sina_client(sina)
                .with_market_client(market),
            egress,
            RuntimeInfo {
                pool_size: config.pool_size,
                stream_conns: config.stream_conns,
                port: config.port,
                remote_bind: !config.bind.is_loopback(),
                token: config.token.clone(),
                restart: restart.clone(),
            },
            media_cls,
            cninfo,
            Arc::clone(&sector_gate),
        )
        .with_sector_market_client(sector_market)
        .with_sector_rpc(Arc::new(sector_gateway)),
    );
    let app = router(Arc::clone(&state));
    // Before serving: a request that arrives first would otherwise pay the
    // connection handshake inside its own 8 s deadline.
    warm_pool(state.rpc(), config.pool_size).await;
    crate::scheduler::spawn(Arc::clone(&state));
    // 名称索引的首次拉取慢到可能失败；启动时先暖一遍，用户第一次搜索就能命中。
    crate::api_stocks::spawn_prefetch(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(config.bind, config.port)).await?;
    // Connect info carries the client IP the rate limit and WebSocket tickets
    // are keyed on; without it every request would look like loopback.
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(restart_rx))
    .await?;
    let restarted = restart.as_ref().is_some_and(RestartControl::was_requested);
    Ok(if restarted {
        Served::Restarted
    } else {
        Served::Stopped
    })
}

async fn shutdown_signal(restart: Option<tokio::sync::watch::Receiver<()>>) {
    match restart {
        Some(mut receiver) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = receiver.changed() => {}
            }
        }
        None => {
            // Without a signal handler the process simply serves until killed.
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}

// ---------------------------------------------------------------- handlers

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn health(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = Arc::clone(&state.store);
    let probe = tokio::task::spawn_blocking(move || {
        let path = store.path().to_path_buf();
        let started = Instant::now();
        // A real write, rolled back. Anything cheaper cannot see a full disk.
        let writable = store.probe_writable().is_ok();
        let probe_ms = started.elapsed().as_secs_f64() * 1000.0;
        let schema_version = store.schema_version()?;
        // 0/1 means `incremental_vacuum` reclaims nothing, so a prune deletes
        // rows but never shrinks the file. Surfacing the mode is what turns
        // that from an invisible surprise into a fixable state.
        let auto_vacuum = store.auto_vacuum_mode().unwrap_or(-1);
        Ok::<_, StoreError>((schema_version, writable, probe_ms, path, auto_vacuum))
    })
    .await;
    let (schema_version, writable, probe_ms, path, auto_vacuum) = match probe {
        Ok(Ok(values)) => values,
        Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    let (gate_available, gate_capacity) = state.gate();
    let disk = disk_space(&path);
    Json(json!({
        "ok": true,
        "service": SERVICE,
        "version": VERSION,
        "schema_version": schema_version,
        "uptime_ms": state.started.elapsed().as_millis() as u64,
        // `available < capacity` means collection is queued behind the gate,
        // which is different from the gateway itself being slow.
        "pool": { "available": gate_available, "capacity": gate_capacity },
        // Sockets withheld from collection and the endpoint that uses them.
        // Reporting the reservation makes "why is collection slower than the
        // pool suggests" answerable from one request.
        "stream": {
            "path": (state.stream_conns > 0).then_some(STREAM_PATH),
            "conns": state.stream_conns,
        },
        // The data plane. `writable: false` is the one failure the process
        // cannot recover from on its own, so it is reported on every probe.
        "db": {
            "writable": writable,
            "probe_ms": (probe_ms * 10.0).round() / 10.0,
            "auto_vacuum": auto_vacuum,
            // 2 is the only mode where pruning reclaims file space.
            "space_reclaimable": auto_vacuum == 2,
            // Where the data actually lives. The desktop app reports it too so
            // a second launch can tell whether an already-running console owns
            // the same directory instead of starting a duplicate collector.
            "path": path.display().to_string(),
            "portable": std::env::var_os("ETDX_DATA_DIR").is_some(),
        },
        "disk": disk.map(|(free, total)| json!({
            "free_bytes": free,
            "total_bytes": total,
            "free_ratio": if total > 0 { ((free as f64 / total as f64) * 1000.0).round() / 1000.0 } else { 0.0 },
        })),
        "runs": { "running": state.runs.active_runs().len() },
    }))
    .into_response()
}

/// Free and total bytes of the filesystem holding `path`.
///
/// `statvfs` is the same call `df` makes; anything less direct (parsing
/// `/proc/mounts`, or `fs::metadata`) either misses the actual mount or reports
/// the file size. `None` on platforms without it, and the JSON field is simply
/// omitted rather than filled with a guess.
#[cfg(unix)]
fn disk_space(path: &std::path::Path) -> Option<(u64, u64)> {
    let stats = nix::sys::statvfs::statvfs(path).ok()?;
    let block = stats.fragment_size();
    Some((stats.blocks_available() * block, stats.blocks() * block))
}

#[cfg(not(unix))]
fn disk_space(_path: &std::path::Path) -> Option<(u64, u64)> {
    None
}

/// 网关的方法白名单。界面用它做下拉，避免用户手打一个不在签名里的名字——
/// 那种错误只会在运行期以 `unexpected keyword argument` 或 `unknown method` 出现。
async fn methods() -> Json<Value> {
    Json(methods_payload())
}

async fn overview(State(state): State<Arc<ConsoleState>>) -> Response {
    let cached = state.counts.lock().ok().and_then(|cache| cache.fresh());
    let measured = cached.is_none();
    let store = Arc::clone(&state.store);
    let snapshot = tokio::task::spawn_blocking(move || -> Result<(Value, Counts), StoreError> {
        let tasks = store.list_tasks()?;
        let enabled = tasks.iter().filter(|task| task.enabled).count();
        let channels = store.list_news_channels(false)?.len();
        let counts = match cached {
            Some(counts) => counts,
            None => Counts {
                articles: store.count_news_articles()?,
                bodies: store.count_news_bodies()?,
                payloads: store.count_payloads()?,
                klines: store.count_klines()?,
                quotes: store.count_quote_snapshots()?,
                minutes: store.count_minutes()?,
                ticks: store.count_ticks()?,
                f10: store.count_f10_documents()?,
                financials: store.count_financial_snapshots()?,
                capital_changes: store.count_capital_changes()?,
                financial_reports: store.count_financial_reports()?,
                counted_at: format_iso_utc(now_epoch()),
            },
        };
        let payload = json!({
            "tasks": { "total": tasks.len(), "enabled": enabled },
            "news": {
                "channels": channels,
                "articles": counts.articles,
                "bodies": counts.bodies,
            },
            "storage": {
                "payloads": counts.payloads,
                "klines": counts.klines,
                "quotes": counts.quotes,
                "minutes": counts.minutes,
                "ticks": counts.ticks,
                "f10": counts.f10,
                "financials": counts.financials,
                "capital_changes": counts.capital_changes,
                "financial_reports": counts.financial_reports,
            },
            "changes": { "latest_seq": store.latest_change_seq()? },
            "runs": store.recent_runs(5)?.into_iter().map(run_summary_json).collect::<Vec<_>>(),
            "audit": store.recent_audit(10)?.into_iter().map(|entry| json!({
                "id": entry.id,
                "ts": entry.ts,
                "actor": entry.actor,
                "action": entry.action,
                "target": entry.target,
            })).collect::<Vec<_>>(),
            "counted_at": counts.counted_at,
        });
        Ok((payload, counts))
    })
    .await;
    match snapshot {
        Ok(Ok((payload, counts))) => {
            if measured {
                if let Ok(mut cache) = state.counts.lock() {
                    cache.store(counts);
                }
            }
            Json(payload).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct RpcRequest {
    method: String,
    #[serde(default)]
    params: Value,
}

async fn rpc(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<RpcRequest>,
) -> Response {
    if body.method.trim().is_empty() {
        return ApiError::bad_request("method must not be empty").into_response();
    }
    match state.gateway.call(&body.method, body.params).await {
        Ok(result) => Json(json!({ "result": result })).into_response(),
        Err(error) => {
            audit(
                &state,
                LOCAL_ACTOR,
                "rpc.error",
                &body.method,
                json!({ "error": error.to_string() }),
                None,
            );
            ApiError::new(StatusCode::BAD_GATEWAY, "gateway_error", error.to_string())
                .into_response()
        }
    }
}

// ------------------------------------------------------------ task endpoints

fn default_port() -> u16 {
    7709
}

fn default_mode() -> String {
    "incremental".to_owned()
}

/// Shard size when the request omits it. 50 symbols cost about 2.9 s on one
/// connection against the gateway's 8 s deadline; 100 cost 5.9 s and left only
/// two seconds of headroom.
fn default_shard_size() -> i64 {
    50
}

/// Must stay **above** the gateway's own 8 s request deadline. When both are
/// 8000 ms the console cancels first and the recorded error becomes
/// "timed out after 8000 ms", hiding the real gateway verdict
/// (`operation deadline elapsed` / 502) that tells you why the shard failed.
fn default_timeout_ms() -> i64 {
    10_000
}

fn default_retry() -> i64 {
    2
}

fn default_concurrency() -> i64 {
    1
}

fn default_schedule() -> String {
    "manual".to_owned()
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TaskRequest {
    name: String,
    #[serde(default = "default_port")]
    port: u16,
    dataset: String,
    method: String,
    #[serde(default)]
    params: Value,
    #[serde(default = "default_mode")]
    mode: String,
    watermark_type: Option<String>,
    #[serde(default)]
    overlap_days: i64,
    #[serde(default = "default_shard_size")]
    shard_size: i64,
    max_pages: Option<i64>,
    max_records: Option<i64>,
    #[serde(default = "default_schedule")]
    schedule_kind: String,
    schedule_expr: Option<String>,
    #[serde(default = "default_timeout_ms")]
    timeout_ms: i64,
    #[serde(default = "default_retry")]
    retry: i64,
    #[serde(default = "default_concurrency")]
    concurrency: i64,
    retention_days: Option<i64>,
}

impl TaskRequest {
    pub(crate) fn into_task(self) -> Result<NewTask, ApiError> {
        let mode = CollectionMode::from_str(self.mode.trim()).map_err(|_| {
            ApiError::bad_request(format!(
                "mode must be one of full, incremental, backfill, refresh (got {})",
                self.mode
            ))
        })?;
        if !self.params.is_object() && !self.params.is_null() {
            return Err(ApiError::bad_request("params must be a JSON object"));
        }
        // 非法调度表达式必须在写入前拒绝。否则任务会建成功、next_run_at 恒为
        // 「—」，而 scheduler 只在审计日志里报一次，界面上看起来只是「还没到点」。
        Schedule::parse(self.schedule_kind.trim(), self.schedule_expr.as_deref())
            .map_err(|error| ApiError::bad_request(format!("schedule: {error}")))?;
        // News tasks may omit `method` and describe only `params.news_scope`;
        // derive the gateway method here so the stored task stays self-describing.
        let mut method = self.method.trim().to_owned();
        if method.is_empty() {
            if self.dataset.starts_with("news") {
                match scope_from_params(&self.dataset, "", &self.params) {
                    Ok(Some(scope)) => method = scope.method().to_owned(),
                    Ok(None) => {}
                    Err(detail) => return Err(ApiError::bad_request(detail)),
                }
            }
            if method.is_empty() {
                return Err(ApiError::bad_request(
                    "method is required unless the news task declares params.news_scope",
                ));
            }
        }
        let mut task = NewTask::new(
            self.name,
            self.port,
            self.dataset,
            method,
            self.params,
            mode,
        );
        task.watermark_type = self.watermark_type;
        task.overlap_days = self.overlap_days;
        task.shard_size = self.shard_size;
        task.max_pages = self.max_pages;
        task.max_records = self.max_records;
        task.schedule_kind = self.schedule_kind;
        task.schedule_expr = self.schedule_expr;
        task.timeout_ms = self.timeout_ms;
        task.retry = self.retry;
        task.concurrency = self.concurrency;
        task.retention_days = self.retention_days;
        Ok(task)
    }
}

async fn list_tasks(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    let background = Arc::clone(&state);
    match tokio::task::spawn_blocking(move || {
        let store = Arc::clone(&background.store);
        let tasks = store.list_tasks()?;
        let last_runs = store.latest_runs_per_task()?;
        let now = now_epoch();
        let mut enriched = Vec::with_capacity(tasks.len());
        for task in tasks {
            let last_started = store.last_run_started(task.id)?;
            let parsed_schedule =
                Schedule::parse(&task.schedule_kind, task.schedule_expr.as_deref());
            let schedule_valid = parsed_schedule.is_ok();
            let next_run_at = parsed_schedule
                .ok()
                .and_then(|schedule| next_due(&schedule, last_started.as_deref(), now))
                .map(format_iso_utc);
            let last_run = last_runs.get(&task.id).cloned().map(run_summary_json);
            enriched.push(json!({
                "id": task.id,
                "name": task.name,
                "port": task.port,
                "dataset": task.dataset,
                "method": task.method,
                "params": task.params,
                "mode": task.mode,
                "watermark_type": task.watermark_type,
                "overlap_days": task.overlap_days,
                "shard_size": task.shard_size,
                "max_pages": task.max_pages,
                "max_records": task.max_records,
                "schedule_kind": task.schedule_kind,
                "schedule_expr": task.schedule_expr,
                "schedule_valid": schedule_valid,
                "enabled": task.enabled,
                "timeout_ms": task.timeout_ms,
                "retry": task.retry,
                "concurrency": task.concurrency,
                "retention_days": task.retention_days,
                "created_at": task.created_at,
                "updated_at": task.updated_at,
                "last_run_at": last_started,
                "last_run": last_run,
                "next_run_at": next_run_at,
                "running": background.runs.is_task_running(task.id),
            }));
        }
        Ok::<_, StoreError>(enriched)
    })
    .await
    {
        Ok(Ok(tasks)) => Json(json!({ "tasks": tasks })).into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

fn sector_error_field(code: &str) -> &'static str {
    match code {
        "sector_catalog_f10_unsupported" | "sector_source_mismatch" | "sector_params_invalid" => {
            "params"
        }
        "invalid_sector_id" => "sector_ids",
        "invalid_code" | "codes_required" => "codes",
        "invalid_date" => "date",
        "sector_backfill_unsupported" => "mode",
        "sector_concurrency_invalid" => "concurrency",
        "sector_kind_invalid" => "dataset",
        _ => "params",
    }
}

fn validate_sector_new_task(
    task: &NewTask,
) -> Result<(), Vec<etdx::sector::SectorValidationError>> {
    if !task.dataset.starts_with("sector.") && !task.method.starts_with("sector.") {
        return Ok(());
    }
    etdx::sector::validate_sector_task_fields(
        &task.dataset,
        &task.method,
        &task.params,
        task.concurrency,
        task.mode.as_str(),
    )
}

fn sector_validation_response(errors: &[etdx::sector::SectorValidationError]) -> Response {
    match errors.first() {
        Some(first) => {
            let mut error =
                ApiError::new(StatusCode::BAD_REQUEST, first.code, first.message.clone());
            if let Some(hint) = &first.hint {
                error = error.with_hint(hint.clone());
            }
            error.into_response()
        }
        None => ApiError::bad_request("invalid sector task").into_response(),
    }
}

/// Field-level validation for the task editor's pre-flight check.
///
/// The create/update endpoints remain the authority; this only mirrors their
/// rules so the wizard can point at the exact field before a round trip.
fn task_request_errors(body: &TaskRequest) -> Vec<Value> {
    let mut errors: Vec<Value> = Vec::new();
    let mut push = |field: &str, message: String, hint: Option<&str>| {
        let mut item = json!({ "field": field, "message": message });
        if let Some(hint) = hint {
            item["hint"] = json!(hint);
        }
        errors.push(item);
    };

    if body.name.trim().is_empty() {
        push("name", "任务名必填".to_owned(), Some("例如：日线全市场"));
    }
    if body.dataset.trim().is_empty() {
        push("dataset", "数据集必填".to_owned(), Some("例如：klines"));
    }
    if body.port == 0 {
        push("port", "行情端口必须大于 0".to_owned(), Some("通常为 7709"));
    }
    if body.method.trim().is_empty() {
        if body.dataset.trim().starts_with("news") {
            match scope_from_params(&body.dataset, "", &body.params) {
                Ok(Some(_)) => {}
                Ok(None) => push(
                    "method",
                    "方法必填".to_owned(),
                    Some("新闻任务需声明 params.news_scope，或直接填写方法名"),
                ),
                Err(detail) => push("params", detail, Some("检查 params.news_scope")),
            }
        } else {
            push("method", "方法必填".to_owned(), Some("从网关白名单选择"));
        }
    }
    if !body.params.is_null() && !body.params.is_object() {
        push("params", "params 必须是 JSON 对象".to_owned(), None);
    }
    if CollectionMode::from_str(body.mode.trim()).is_err() {
        push(
            "mode",
            format!(
                "mode 必须是 full、incremental、backfill、refresh 之一（收到 {}）",
                body.mode
            ),
            None,
        );
    }
    if let Err(error) = Schedule::parse(body.schedule_kind.trim(), body.schedule_expr.as_deref()) {
        push(
            "schedule_expr",
            format!("schedule: {error}"),
            Some("手动用 manual，间隔用 interval（如 600 或 10m），每日用 daily（HH:MM）"),
        );
    }
    if body.shard_size < 1 || body.shard_size > 100_000 {
        push("shard_size", "分片大小需在 1–100000 之间".to_owned(), None);
    }
    if body.concurrency < 1 || body.concurrency > 8 {
        push("concurrency", "并发需在 1–8 之间".to_owned(), None);
    }
    if body.timeout_ms < 100 || body.timeout_ms > 60_000 {
        push("timeout_ms", "超时需在 100–60000 ms 之间".to_owned(), None);
    }
    if body.retry < 0 || body.retry > 10 {
        push("retry", "重试次数需在 0–10 之间".to_owned(), None);
    }
    if body.overlap_days < 0 || body.overlap_days > 365 {
        push("overlap_days", "重叠天数需在 0–365 之间".to_owned(), None);
    }
    if body.max_pages.is_some_and(|value| value < 1) {
        push("max_pages", "最大页数必须是正整数，或留空".to_owned(), None);
    }
    if body.max_records.is_some_and(|value| value < 1) {
        push(
            "max_records",
            "最大记录必须是正整数，或留空".to_owned(),
            None,
        );
    }
    if body.retention_days.is_some_and(|value| value < 1) {
        push(
            "retention_days",
            "保留天数必须是正整数，或留空".to_owned(),
            None,
        );
    }

    if body.dataset.trim().starts_with("sector.") || body.method.trim().starts_with("sector.") {
        if let Err(sector_errors) = etdx::sector::validate_sector_task_fields(
            &body.dataset,
            &body.method,
            &body.params,
            body.concurrency,
            body.mode.trim(),
        ) {
            for error in sector_errors {
                push(
                    sector_error_field(error.code),
                    format!("{}: {}", error.code, error.message),
                    error.hint.as_deref(),
                );
            }
        }
    }

    if errors.is_empty() {
        if let Err(error) = body.clone().into_task() {
            let message = error.message;
            let field = if message.starts_with("schedule:") {
                "schedule_expr"
            } else if message.contains("params") || message.contains("news_scope") {
                "params"
            } else if message.contains("method") {
                "method"
            } else {
                "form"
            };
            let mut item = json!({ "field": field, "message": message });
            if let Some(hint) = error.hint {
                item["hint"] = json!(hint);
            }
            errors.push(item);
        }
    }
    errors
}

async fn validate_task(
    State(_state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<TaskRequest>,
) -> Response {
    let errors = task_request_errors(&body);
    Json(json!({ "ok": errors.is_empty(), "errors": errors })).into_response()
}

#[derive(Debug, Deserialize)]
struct BulkTaskRequest {
    action: String,
    ids: Vec<i64>,
}

const BULK_TASK_LIMIT: usize = 200;

async fn bulk_tasks(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<BulkTaskRequest>,
) -> Response {
    let action = body.action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "enable" | "disable" | "run" | "delete") {
        return ApiError::bad_request(format!(
            "action must be one of enable, disable, run, delete (got {})",
            body.action
        ))
        .into_response();
    }
    if body.ids.is_empty() {
        return ApiError::bad_request("ids must not be empty").into_response();
    }
    if body.ids.len() > BULK_TASK_LIMIT {
        return ApiError::bad_request(format!(
            "at most {BULK_TASK_LIMIT} task ids per bulk request"
        ))
        .into_response();
    }
    let mut seen = HashSet::new();
    let ids: Vec<i64> = body.ids.into_iter().filter(|id| seen.insert(*id)).collect();

    let mut results = Vec::with_capacity(ids.len());
    let mut succeeded = 0_usize;
    let mut failed = 0_usize;
    for id in &ids {
        let id = *id;
        let outcome: Result<Option<i64>, String> = match action.as_str() {
            "enable" | "disable" => bulk_set_enabled(&state, id, action == "enable")
                .await
                .map(|()| None),
            "delete" => bulk_delete_task(&state, id).await.map(|()| None),
            "run" => bulk_run_task(&state, id).await.map(Some),
            _ => Err(format!("unsupported action {action}")),
        };
        match outcome {
            Ok(run_id) => {
                succeeded += 1;
                let mut entry = json!({ "id": id, "ok": true });
                if let Some(run_id) = run_id {
                    entry["run_id"] = json!(run_id);
                }
                results.push(entry);
            }
            Err(error) => {
                failed += 1;
                results.push(json!({ "id": id, "ok": false, "error": error }));
            }
        }
    }

    audit(
        &state,
        LOCAL_ACTOR,
        "task.bulk",
        "collection_tasks",
        json!({
            "action": action,
            "succeeded": succeeded,
            "failed": failed,
            "ids": ids,
        }),
        None,
    );
    Json(json!({
        "action": action,
        "succeeded": succeeded,
        "failed": failed,
        "results": results,
    }))
    .into_response()
}

async fn bulk_set_enabled(state: &Arc<ConsoleState>, id: i64, enabled: bool) -> Result<(), String> {
    let store = Arc::clone(&state.store);
    let outcome = tokio::task::spawn_blocking(move || -> Result<bool, StoreError> {
        if store.get_task(id)?.is_none() {
            return Ok(false);
        }
        store.set_task_enabled(id, enabled)?;
        Ok(true)
    })
    .await;
    match outcome {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err(format!("task {id} does not exist")),
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

async fn bulk_delete_task(state: &Arc<ConsoleState>, id: i64) -> Result<(), String> {
    if state.runs.is_task_running(id) {
        return Err(format!(
            "task {id} is running; cancel the run before deleting it"
        ));
    }
    let store = Arc::clone(&state.store);
    match tokio::task::spawn_blocking(move || store.delete_task(id)).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err(format!("task {id} does not exist")),
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

async fn bulk_run_task(state: &Arc<ConsoleState>, id: i64) -> Result<i64, String> {
    let store = Arc::clone(&state.store);
    let task = match tokio::task::spawn_blocking(move || store.get_task(id)).await {
        Ok(Ok(Some(task))) => task,
        Ok(Ok(None)) => return Err(format!("task {id} does not exist")),
        Ok(Err(error)) => return Err(error.to_string()),
        Err(error) => return Err(error.to_string()),
    };
    if !task.enabled {
        return Err(format!("task {id} is disabled"));
    }
    if !state.runs.claim_task(id) {
        return Err(format!("task {id} is already running"));
    }
    launch_task_run(state, task, "console", None)
        .await
        .map_err(|error| error.to_string())
}

/// Shared launcher for console, bulk and resume runs.
///
/// The caller must already have claimed the task. On failure to open the run
/// row the claim is released here; on success the spawned task releases it
/// after `finish_run`, exactly as the single-run endpoint does.
async fn launch_task_run(
    state: &Arc<ConsoleState>,
    task: CollectionTask,
    trigger: &str,
    resumed_from: Option<i64>,
) -> Result<i64, CollectError> {
    let run_id = match start_run(
        &state.store,
        &task,
        &RunOptions {
            trigger: trigger.to_owned(),
            resumed_from,
        },
    )
    .await
    {
        Ok(run_id) => run_id,
        Err(error) => {
            state.runs.release_task(task.id);
            return Err(error);
        }
    };
    let (flag, pause) = state.runs.register_run_flags(run_id);
    let error_action = if resumed_from.is_some() {
        "task.resume_error"
    } else {
        "task.run_error"
    };
    let background = Arc::clone(state);
    let pending = task.clone();
    tokio::spawn(async move {
        let store = Arc::clone(&background.store);
        let gateway = background.rpc();
        let task_id = pending.id;
        let sector_context = background.sector_context();
        if let Err(error) = execute_run_controlled_with_context(
            store,
            gateway,
            pending,
            run_id,
            flag,
            pause,
            resumed_from,
            Some(sector_context),
        )
        .await
        {
            let store = Arc::clone(&background.store);
            let message = error.to_string();
            let _ = tokio::task::spawn_blocking(move || {
                store.append_audit(
                    "system",
                    error_action,
                    &format!("collection_runs/{run_id}"),
                    &json!({ "error": message }),
                    None,
                )
            })
            .await;
        }
        background.runs.finish_run(run_id);
        background.runs.release_task(task_id);
    });
    Ok(run_id)
}

async fn create_task(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(body): Json<TaskRequest>,
) -> Response {
    let task = match body.into_task() {
        Ok(task) => task,
        Err(error) => return error.into_response(),
    };
    if let Err(errors) = validate_sector_new_task(&task) {
        return sector_validation_response(&errors);
    }
    let store = Arc::clone(&state.store);
    let created = tokio::task::spawn_blocking(move || store.create_task(&task)).await;
    match created {
        Ok(Ok(id)) => {
            audit(
                &state,
                LOCAL_ACTOR,
                "task.create",
                &format!("collection_tasks/{id}"),
                json!({ "id": id }),
                None,
            );
            (StatusCode::CREATED, Json(json!({ "id": id }))).into_response()
        }
        Ok(Err(error)) => ApiError::bad_request(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct ToggleRequest {
    enabled: bool,
}

/// Rewrite an existing task in place.
///
/// A running task is refused with 409: the collector already snapshotted the
/// task it is executing, so an edit would apply to the next run while the UI
/// would imply it applied to the current one.
async fn update_task(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<TaskRequest>,
) -> Response {
    if state.runs.is_task_running(id) {
        return ApiError::new(
            StatusCode::CONFLICT,
            "task_running",
            format!("task {id} is running; cancel the run before editing it"),
        )
        .into_response();
    }
    let task = match body.into_task() {
        Ok(task) => task,
        Err(error) => return error.into_response(),
    };
    if let Err(errors) = validate_sector_new_task(&task) {
        return sector_validation_response(&errors);
    }
    let store = Arc::clone(&state.store);
    let outcome = tokio::task::spawn_blocking(move || {
        if store.get_task(id)?.is_none() {
            return Ok::<_, StoreError>(false);
        }
        store.update_task(id, &task)?;
        Ok(true)
    })
    .await;
    match outcome {
        Ok(Ok(true)) => {
            audit(
                &state,
                LOCAL_ACTOR,
                "task.update",
                &format!("collection_tasks/{id}"),
                json!({ "id": id }),
                None,
            );
            Json(json!({ "id": id, "updated": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            format!("task {id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::bad_request(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Delete a task. Run history goes with it through `ON DELETE CASCADE`.
async fn delete_task(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if state.runs.is_task_running(id) {
        return ApiError::new(
            StatusCode::CONFLICT,
            "task_running",
            format!("task {id} is running; cancel the run before deleting it"),
        )
        .into_response();
    }
    let store = Arc::clone(&state.store);
    match tokio::task::spawn_blocking(move || store.delete_task(id)).await {
        Ok(Ok(true)) => {
            audit(
                &state,
                LOCAL_ACTOR,
                "task.delete",
                &format!("collection_tasks/{id}"),
                json!({ "id": id }),
                None,
            );
            Json(json!({ "id": id, "deleted": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            format!("task {id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn toggle_task(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<ToggleRequest>,
) -> Response {
    let store = Arc::clone(&state.store);
    let outcome = tokio::task::spawn_blocking(move || -> Result<bool, StoreError> {
        if store.get_task(id)?.is_none() {
            return Ok(false);
        }
        store.set_task_enabled(id, body.enabled)?;
        Ok(true)
    })
    .await;
    match outcome {
        Ok(Ok(true)) => {
            audit(
                &state,
                LOCAL_ACTOR,
                if body.enabled {
                    "task.enable"
                } else {
                    "task.disable"
                },
                &format!("collection_tasks/{id}"),
                json!({ "enabled": body.enabled }),
                None,
            );
            Json(json!({ "id": id, "enabled": body.enabled })).into_response()
        }
        Ok(Ok(false)) => ApiError::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            format!("task {id} does not exist"),
        )
        .into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

async fn run_task_now(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let task = {
        let store = Arc::clone(&state.store);
        match tokio::task::spawn_blocking(move || store.get_task(id)).await {
            Ok(Ok(Some(task))) => task,
            Ok(Ok(None)) => {
                return ApiError::new(
                    StatusCode::NOT_FOUND,
                    "task_not_found",
                    format!("task {id} does not exist"),
                )
                .into_response();
            }
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        }
    };
    if !task.enabled {
        return ApiError::new(
            StatusCode::CONFLICT,
            "task_disabled",
            format!("task {id} is disabled"),
        )
        .into_response();
    }
    if !state.runs.claim_task(id) {
        return ApiError::new(
            StatusCode::CONFLICT,
            "task_running",
            format!("task {id} is already running"),
        )
        .into_response();
    }

    let run_id = match launch_task_run(&state, task, "console", None).await {
        Ok(run_id) => run_id,
        Err(error) => return collect_error(error),
    };

    audit(
        &state,
        LOCAL_ACTOR,
        "task.run",
        &format!("collection_tasks/{id}"),
        json!({ "run_id": run_id }),
        None,
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({ "run_id": run_id, "task_id": id, "status": "running" })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct RunsQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    task_id: Option<i64>,
    status: Option<String>,
    trigger: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

/// Accepts `YYYY-MM-DD` (UTC day bounds) or an ISO-8601 timestamp; the frontend
/// converts local date inputs to UTC ISO before sending.
fn normalize_run_time_boundary(raw: &str, end: bool) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Err("time boundary must not be empty".to_owned());
    }
    if value.len() == 10 && parse_iso_utc(&format!("{value}T00:00:00Z")).is_some() {
        let suffix = if end {
            "23:59:59.999Z"
        } else {
            "00:00:00.000Z"
        };
        return Ok(format!("{value}T{suffix}"));
    }
    if parse_iso_utc(value).is_some() {
        return Ok(value.to_owned());
    }
    Err(format!(
        "must be YYYY-MM-DD or UTC ISO-8601 timestamp (got {value})"
    ))
}

async fn list_runs(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<RunsQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let offset = query.offset.unwrap_or(0).max(0);
    let task_id = query.task_id;
    let status = query
        .status
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(status) = status.as_deref() {
        if !matches!(
            status,
            "running" | "success" | "failed" | "cancelled" | "paused"
        ) {
            return ApiError::bad_request(format!(
                "status must be one of running, success, failed, cancelled, paused (got {status})"
            ))
            .into_response();
        }
    }
    let trigger = query
        .trigger
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let from = match query
        .from
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match normalize_run_time_boundary(raw, false) {
            Ok(value) => Some(value),
            Err(message) => {
                return ApiError::bad_request(format!("from: {message}")).into_response();
            }
        },
        None => None,
    };
    let to = match query
        .to
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => match normalize_run_time_boundary(raw, true) {
            Ok(value) => Some(value),
            Err(message) => return ApiError::bad_request(format!("to: {message}")).into_response(),
        },
        None => None,
    };
    if let (Some(from), Some(to)) = (from.as_deref(), to.as_deref()) {
        let from_epoch = parse_iso_utc(from).unwrap_or(i64::MAX);
        let to_epoch = parse_iso_utc(to).unwrap_or(i64::MIN);
        if from_epoch > to_epoch {
            return ApiError::bad_request("from must not be after to").into_response();
        }
    }
    let store = Arc::clone(&state.store);
    let runs = tokio::task::spawn_blocking(move || {
        let runs = store.recent_runs_filtered(
            task_id,
            status.as_deref(),
            trigger.as_deref(),
            from.as_deref(),
            to.as_deref(),
            limit,
            offset,
        )?;
        let total = store.count_runs_filtered(
            task_id,
            status.as_deref(),
            trigger.as_deref(),
            from.as_deref(),
            to.as_deref(),
        )?;
        // Preferred source is the snapshot written when the run opened, so the
        // denominator of a finished run cannot move when its task is edited.
        // Rows from before schema v6 carry NULL, so derive a value for those
        // only — a current-task derivation is better than showing no bar at all.
        let totals: std::collections::HashMap<i64, i64> = store
            .list_tasks()?
            .iter()
            .map(|task| (task.id, build_shards(task).len() as i64))
            .collect();
        Ok::<_, StoreError>((runs, total, totals))
    })
    .await;
    match runs {
        Ok(Ok((runs, total, totals))) => {
            let enriched: Vec<Value> = runs
                .into_iter()
                .map(|run| {
                    let total = run
                        .total_shards
                        .unwrap_or_else(|| totals.get(&run.task_id).copied().unwrap_or(0));
                    let mut value = serde_json::to_value(&run).unwrap_or_else(|_| json!({}));
                    value["total_shards"] = json!(total);
                    value
                })
                .collect();
            Json(json!({
                "runs": enriched,
                "total": total,
                "limit": limit,
                "offset": offset,
            }))
            .into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

fn collect_error(error: CollectError) -> Response {
    match error {
        CollectError::TaskNotFound(id) => ApiError::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            format!("task {id} does not exist"),
        )
        .into_response(),
        CollectError::TaskDisabled { task_id } => ApiError::new(
            StatusCode::CONFLICT,
            "task_disabled",
            format!("task {task_id} is disabled"),
        )
        .into_response(),
        CollectError::Store(error) => ApiError::internal(error.to_string()).into_response(),
        CollectError::MissingMethod { task_id } => {
            ApiError::bad_request(format!("task {task_id} has no gateway method")).into_response()
        }
        CollectError::InvalidWindow { task_id, detail } => {
            ApiError::bad_request(format!("task {task_id}: {detail}")).into_response()
        }
        CollectError::InvalidNewsScope { task_id, detail } => {
            ApiError::bad_request(format!("task {task_id}: {detail}")).into_response()
        }
        CollectError::News(message) => {
            ApiError::new(StatusCode::BAD_GATEWAY, "news_collect_failed", message).into_response()
        }
        CollectError::Cninfo(message) => {
            ApiError::new(StatusCode::BAD_GATEWAY, "cninfo_collect_failed", message).into_response()
        }
        CollectError::Sector(message) => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("cooldown") {
                ApiError::new(StatusCode::TOO_MANY_REQUESTS, "sector_cooldown", message)
                    .with_hint("上游处于冷却期，请稍后再试；不要连续重试。")
                    .into_response()
            } else if lower.contains("budget") {
                ApiError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "sector_budget_exceeded",
                    message,
                )
                .into_response()
            } else {
                ApiError::new(StatusCode::BAD_GATEWAY, "sector_collect_failed", message)
                    .into_response()
            }
        }
        CollectError::SectorRpcUnavailable { task_id } => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "sector_rpc_unavailable",
            format!("task {task_id}: sector execution requires a configured SectorRpc context"),
        )
        .into_response(),
    }
}

async fn cancel_run(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !state.runs.cancel_run(id) {
        return ApiError::new(
            StatusCode::CONFLICT,
            "run_not_active",
            format!("run {id} is not active in this process"),
        )
        .into_response();
    }
    audit(
        &state,
        LOCAL_ACTOR,
        "run.cancel",
        &format!("collection_runs/{id}"),
        json!({}),
        None,
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({ "run_id": id, "cancel": "requested" })),
    )
        .into_response()
}

async fn pause_run(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if !state.runs.pause_run(id) {
        return ApiError::new(
            StatusCode::CONFLICT,
            "run_not_active",
            format!("run {id} is not active in this process"),
        )
        .into_response();
    }
    audit(
        &state,
        LOCAL_ACTOR,
        "run.pause",
        &format!("collection_runs/{id}"),
        json!({}),
        None,
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({ "run_id": id, "pause": "requested" })),
    )
        .into_response()
}

async fn resume_run(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let run = {
        let store = state.store_handle();
        match tokio::task::spawn_blocking(move || store.get_run(id)).await {
            Ok(Ok(Some(run))) => run,
            Ok(Ok(None)) => {
                return ApiError::new(
                    StatusCode::NOT_FOUND,
                    "run_not_found",
                    format!("run {id} does not exist"),
                )
                .into_response();
            }
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        }
    };
    if !matches!(run.status.as_str(), "paused" | "failed" | "cancelled") {
        return ApiError::new(
            StatusCode::CONFLICT,
            "run_not_resumable",
            format!("run {id} is {}", run.status),
        )
        .into_response();
    }
    let task = {
        let store = state.store_handle();
        let task_id = run.task_id;
        match tokio::task::spawn_blocking(move || store.get_task(task_id)).await {
            Ok(Ok(Some(task))) => task,
            Ok(Ok(None)) => {
                return ApiError::new(
                    StatusCode::NOT_FOUND,
                    "task_not_found",
                    format!("task {} does not exist", run.task_id),
                )
                .into_response();
            }
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        }
    };
    if !task.enabled {
        return ApiError::new(
            StatusCode::CONFLICT,
            "task_disabled",
            format!("task {} is disabled", task.id),
        )
        .into_response();
    }
    if !state.runs.claim_task(task.id) {
        return ApiError::new(
            StatusCode::CONFLICT,
            "task_running",
            format!("task {} is already running", task.id),
        )
        .into_response();
    }

    let run_id = match launch_task_run(&state, task, "resume", Some(id)).await {
        Ok(run_id) => run_id,
        Err(error) => return collect_error(error),
    };

    audit(
        &state,
        LOCAL_ACTOR,
        "run.resume",
        &format!("collection_runs/{id}"),
        json!({ "run_id": run_id }),
        None,
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({ "run_id": run_id, "resumed_from": id, "status": "running" })),
    )
        .into_response()
}

async fn retention_policy(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    let store = state.store_handle();
    match tokio::task::spawn_blocking(move || RetentionPolicy::from_settings(&store)).await {
        Ok(Ok(policy)) => Json(json!({ "policy": policy })).into_response(),
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

/// Partial update of the retention policy.
///
/// Every field is optional and only the supplied ones are written, so the UI can
/// change one window without restating the rest. `-1` means "keep forever" and
/// is the only accepted negative: any other negative value is rejected rather
/// than silently treated as disabled, because `-30` almost certainly means the
/// caller wanted 30.
async fn update_retention_policy(
    State(state): State<Arc<ConsoleState>>,
    _headers: HeaderMap,
    Json(update): Json<PolicyUpdate>,
) -> Response {
    let pairs = update.into_pairs();
    for (key, value) in &pairs {
        if *value < -1 {
            return ApiError::bad_request(format!("{key} must be -1 or >= 0")).into_response();
        }
    }
    let store = state.store_handle();
    let applied = tokio::task::spawn_blocking(move || {
        for (key, value) in pairs {
            store.set_setting(key, &value.to_string())?;
        }
        RetentionPolicy::from_settings(&store)
    })
    .await;
    match applied {
        Ok(Ok(policy)) => {
            audit(
                &state,
                LOCAL_ACTOR,
                "maintenance.policy",
                "retention",
                json!({ "policy": policy }),
                None,
            );
            Json(json!({ "policy": policy })).into_response()
        }
        Ok(Err(error)) => ApiError::internal(error.to_string()).into_response(),
        Err(error) => ApiError::internal(error.to_string()).into_response(),
    }
}

#[derive(Debug, Default, Deserialize)]
struct PolicyUpdate {
    raw_days: Option<i64>,
    snapshot_days: Option<i64>,
    news_days: Option<i64>,
    audit_days: Option<i64>,
    change_keep: Option<i64>,
    ticks_days: Option<i64>,
    ticks_days_watch: Option<i64>,
    minutes_days: Option<i64>,
    klines_days: Option<i64>,
}

impl PolicyUpdate {
    fn into_pairs(self) -> Vec<(&'static str, i64)> {
        let candidates = [
            ("data.retention.raw_days", self.raw_days),
            ("data.retention.snapshot_days", self.snapshot_days),
            ("data.retention.news_days", self.news_days),
            ("data.retention.audit_days", self.audit_days),
            ("data.retention.change_keep", self.change_keep),
            ("data.retention.ticks_days", self.ticks_days),
            ("data.retention.ticks_days_watch", self.ticks_days_watch),
            ("data.retention.minutes_days", self.minutes_days),
            ("data.retention.klines_days", self.klines_days),
        ];
        candidates
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key, value)))
            .collect()
    }
}

async fn prune_now(State(state): State<Arc<ConsoleState>>, _headers: HeaderMap) -> Response {
    let store = state.store_handle();
    let policy =
        match tokio::task::spawn_blocking(move || RetentionPolicy::from_settings(&store)).await {
            Ok(Ok(policy)) => policy,
            Ok(Err(error)) => return ApiError::internal(error.to_string()).into_response(),
            Err(error) => return ApiError::internal(error.to_string()).into_response(),
        };
    let report: RetentionReport = match prune(&state.store, policy).await {
        Ok(report) => report,
        Err(error) => return ApiError::internal(error.to_string()).into_response(),
    };
    audit(
        &state,
        LOCAL_ACTOR,
        "maintenance.prune",
        "retention",
        json!({ "report": report, "mode": "manual" }),
        None,
    );
    Json(json!({ "policy": policy, "report": report })).into_response()
}

fn run_summary_json(run: RunSummary) -> Value {
    json!({
        "id": run.id,
        "task_id": run.task_id,
        "trigger": run.trigger,
        "mode": run.mode,
        "status": run.status,
        "rows": run.rows,
        "bytes": run.bytes,
        "pages": run.pages,
        "total_shards": run.total_shards,
        "watermark_before": run.watermark_before,
        "watermark_after": run.watermark_after,
        "started_at": run.started_at,
        "finished_at": run.finished_at,
        "duration_ms": run.duration_ms,
        "error": run.error,
    })
}

// ------------------------------------------------------------------ helpers

/// Actor recorded in the audit log. The console has no login layer and only
/// accepts loopback binds, so every action comes from the local operator.
pub(crate) fn require_actor() -> String {
    LOCAL_ACTOR.to_string()
}

pub(crate) fn audit(
    state: &ConsoleState,
    actor: &str,
    action: &str,
    target: &str,
    detail: Value,
    ip: Option<String>,
) {
    let store = Arc::clone(&state.store);
    let actor = actor.to_owned();
    let action = action.to_owned();
    let target = target.to_owned();
    // Audit writes must never fail a request, but they stay best-effort only
    // for logging; the caller already owns the authoritative result.
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            let _ = store.append_audit(&actor, &action, &target, &detail, ip.as_deref());
        });
    }
}

#[derive(Debug, Clone)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    hint: Option<String>,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            hint: None,
        }
    }

    /// 面向普通用户的下一步建议；前端只展示 message + hint，不解析错误码。
    pub(crate) fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    /// Kept for future gated endpoints; unused since the console dropped sessions.
    #[allow(dead_code)]
    fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "sign in to continue",
        )
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn payload(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let (Some(hint), Some(map)) = (&self.hint, error.as_object_mut()) {
            map.insert("hint".to_owned(), Value::String(hint.clone()));
        }
        json!({ "error": error, "status": self.status.as_u16() })
    }

    #[cfg(test)]
    pub(crate) fn status(&self) -> StatusCode {
        self.status
    }

    #[cfg(test)]
    pub(crate) fn code(&self) -> &'static str {
        self.code
    }

    #[cfg(test)]
    pub(crate) fn hint(&self) -> Option<&str> {
        self.hint.as_deref()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let (Some(hint), Some(map)) = (self.hint, error.as_object_mut()) {
            map.insert("hint".to_owned(), Value::String(hint));
        }
        (self.status, Json(json!({ "error": error }))).into_response()
    }
}

#[cfg(console_web_dist)]
const INDEX_HTML: &str = include_str!(concat!(env!("OUT_DIR"), "/index.html"));
#[cfg(not(console_web_dist))]
const INDEX_HTML: &str = include_str!("web/index.html");

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use axum::body::Body;
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn market_and_sector_clients_keep_separate_pacers() {
        let store = Store::open_in_memory().expect("in-memory store");
        let market = market_client_from_store(&store).expect("market client");
        assert!(!market.has_request_pacer());
        let gate = Arc::new(etdx::sector::SectorRateGate::new(
            etdx::sector::SectorRatePolicy {
                min_interval_ms: 5_000,
                jitter_percent: 0,
                ..etdx::sector::SectorRatePolicy::for_test()
            },
        ));
        let sector_market =
            sector_market_client_from_store(&store, &gate).expect("sector market client");
        assert!(sector_market.has_request_pacer());
        let main_tdx = TdxClient::builder()
            .pool_size(1)
            .build()
            .expect("tdx client");
        assert!(!main_tdx.f10().config().has_request_pacer());
        let pacer: etdx::pacing::SharedPacer = gate.clone();
        let sector_tdx = TdxClient::builder()
            .pool_size(1)
            .with_request_pacer(pacer)
            .build()
            .expect("sector tdx client");
        assert!(sector_tdx.f10().config().has_request_pacer());
        assert!(!gate.in_cooldown());
    }

    #[test]
    fn sector_context_shares_the_console_cninfo_client() {
        let store = Arc::new(Store::open_in_memory().expect("in-memory store"));
        let cninfo = etdx::cninfo::CninfoClient::builder()
            .with_base_url("http://127.0.0.1:1/")
            .with_static_base_url("http://127.0.0.1:1/")
            .with_irm_base_url("http://127.0.0.1:1/")
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_millis(200))
            .build()
            .expect("cninfo client");
        let state = test_console_state_with_cninfo(store, cninfo);
        let context = state.sector_context();
        let shared = context.cninfo.as_ref().expect("shared cninfo client");
        let _ = shared.search_companies(
            &etdx::cninfo::CninfoCompanyQuery::new().with_keyword("000001"),
            &etdx::OperationOptions::default(),
        );
        let diagnostics = state.cninfo().diagnostics().expect("diagnostics");
        assert!(
            diagnostics.last_error.is_some(),
            "task context must share the console CNINFO limiter and diagnostics"
        );
    }

    fn export_state() -> Arc<ConsoleState> {
        let store = Store::open_in_memory().expect("in-memory store");
        let client = TdxClient::builder()
            .pool_size(1)
            .build()
            .expect("tdx client");
        let cls = etdx::news::ClsClient::builder()
            .build()
            .expect("cls client");
        let cninfo = etdx::cninfo::CninfoClient::builder()
            .build()
            .expect("cninfo client");
        let egress = Egress::from_store(&store);
        Arc::new(ConsoleState::new(
            Arc::new(store),
            GatewayHandle::new(client),
            egress,
            RuntimeInfo {
                pool_size: 1,
                stream_conns: 0,
                port: 8787,
                remote_bind: false,
                token: None,
                restart: None,
            },
            cls,
            cninfo,
        ))
    }

    const RANGE_DATES: [&str; 4] = ["2000-11-30", "2000-12-01", "2000-12-02", "2000-12-03"];

    /// 每个数据集都写入区间前后各一条、区间端点各一条。不同日期使用不同
    /// 唯一键，避免 F10/新闻这类 upsert 把前一天的行覆盖掉。
    fn seed_dated_export_rows(state: &ConsoleState) {
        use etdx_store::{
            CapitalChangeRow, FinancialSnapshotRow, NewsArticleInput, QuoteSnapshotRow,
        };

        let store = state.store();
        for (index, date) in RANGE_DATES.into_iter().enumerate() {
            let code = "sh600519";
            let fetched_at = format!("{date}T12:00:00Z");
            store
                .upsert_payload(&etdx_store::NewPayload {
                    run_id: None,
                    port: 7709,
                    dataset: "range-test",
                    code,
                    trade_date: date,
                    params_hash: "range-test",
                    payload: &json!({ "date": date }),
                })
                .expect("payload");
            store
                .upsert_quote_snapshot(
                    &QuoteSnapshotRow {
                        code: code.to_owned(),
                        ts: fetched_at.clone(),
                        price: Some(10.0),
                        pre_close: None,
                        open: None,
                        high: None,
                        low: None,
                        volume: None,
                        amount: None,
                    },
                    None,
                    None,
                )
                .expect("quote");
            store
                .upsert_minute(
                    code,
                    date,
                    "0930",
                    Some(10.0),
                    Some(100.0),
                    None,
                    None,
                    None,
                )
                .expect("minute");
            store
                .upsert_tick(
                    code,
                    date,
                    1,
                    Some("09:30:00"),
                    Some(10.0),
                    Some(100.0),
                    Some("B"),
                    None,
                )
                .expect("tick");
            store
                .upsert_f10_document(
                    code,
                    &format!("entry-{index}"),
                    "default",
                    &json!({ "date": date }),
                    &fetched_at,
                    None,
                )
                .expect("f10");
            store
                .upsert_financial_snapshot(
                    &FinancialSnapshotRow {
                        code: code.to_owned(),
                        updated_date: date.to_owned(),
                        ipo_date: None,
                        eps: None,
                        bvps: None,
                        total_assets: None,
                        net_assets: None,
                        revenue: None,
                        net_profit: None,
                        operating_profit: None,
                        total_shares: None,
                        float_shares: None,
                        shareholders: None,
                        province_code: None,
                        industry_code: None,
                    },
                    None,
                )
                .expect("financial snapshot");
            store
                .upsert_capital_change(
                    &CapitalChangeRow {
                        code: code.to_owned(),
                        change_date: date.to_owned(),
                        category: 1,
                        category_name: None,
                        c1: None,
                        c2: None,
                        c3: None,
                        c4: None,
                    },
                    None,
                )
                .expect("capital change");
            store
                .upsert_financial_report(
                    code,
                    0,
                    date,
                    0,
                    &[],
                    &format!("report-{date}.dat"),
                    &fetched_at,
                    None,
                )
                .expect("financial report");
            let mut article = NewsArticleInput::new(
                "news.market",
                "range-test",
                "channel",
                "range-test",
                "news",
                format!("rec-{date}"),
                format!("key-{date}"),
                format!("标题 {date}"),
            );
            article.published_at = Some(format!("{date} 09:00:00"));
            store.upsert_news_article(&article).expect("news");
        }
    }

    async fn get_for_test(state: &Arc<ConsoleState>, uri: &str) -> (StatusCode, String) {
        let response = router(Arc::clone(state))
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("router response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("response body");
        (
            status,
            String::from_utf8(bytes.to_vec()).expect("utf8 response"),
        )
    }

    async fn post_json_for_test(
        state: &Arc<ConsoleState>,
        uri: &str,
        body: Value,
    ) -> (StatusCode, String) {
        let response = router(Arc::clone(state))
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("host", "127.0.0.1:8787")
                    .header("origin", "http://127.0.0.1:8787")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("request"),
            )
            .await
            .expect("router response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("response body");
        (
            status,
            String::from_utf8(bytes.to_vec()).expect("utf8 response"),
        )
    }

    fn new_task_request(name: &str) -> Value {
        json!({
            "name": name,
            "dataset": "kline.daily",
            "method": "bars.get",
            "params": { "code": ["sz000001"] },
            "mode": "incremental",
            "schedule_kind": "manual"
        })
    }

    async fn get_bytes_for_test(state: &Arc<ConsoleState>, uri: &str) -> (StatusCode, Vec<u8>) {
        let response = router(Arc::clone(state))
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("host", "127.0.0.1:8787")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("router response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .expect("response body");
        (status, bytes.to_vec())
    }

    async fn tokenless_status(
        method: axum::http::Method,
        uri: &str,
        headers: &[(&'static str, &str)],
    ) -> StatusCode {
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        router(export_state())
            .oneshot(builder.body(Body::empty()).expect("request"))
            .await
            .expect("router response")
            .status()
    }

    #[tokio::test]
    async fn tokenless_console_rejects_cross_site_state_changes() {
        // A page on another site can send simple POSTs to 127.0.0.1 and open
        // cross-site WebSockets; neither may reach a handler without a token.
        let cross_site = [
            ("host", "127.0.0.1:8787"),
            ("origin", "http://evil.example"),
            ("sec-fetch-site", "cross-site"),
        ];
        assert_eq!(
            tokenless_status(
                axum::http::Method::POST,
                "/api/maintenance/prune",
                &cross_site,
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            tokenless_status(
                axum::http::Method::GET,
                "/api/stream",
                &[
                    ("host", "127.0.0.1:8787"),
                    ("origin", "http://evil.example"),
                    ("upgrade", "websocket"),
                ],
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn tokenless_console_rejects_rebound_hosts() {
        // Under DNS rebinding Origin and Host agree on the attacker's domain,
        // so the Host itself has to be a loopback literal.
        assert_eq!(
            tokenless_status(
                axum::http::Method::GET,
                "/api/health",
                &[
                    ("host", "evil.example:8787"),
                    ("origin", "http://evil.example:8787")
                ],
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn tokenless_console_admits_same_origin_and_hostless_clients() {
        let same_origin = [
            ("host", "127.0.0.1:8787"),
            ("origin", "http://127.0.0.1:8787"),
            ("sec-fetch-site", "same-origin"),
        ];
        assert_ne!(
            tokenless_status(
                axum::http::Method::POST,
                "/api/maintenance/prune",
                &same_origin,
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_ne!(
            tokenless_status(
                axum::http::Method::GET,
                "/api/health",
                &[("host", "localhost:8787")],
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn export_rejects_invalid_or_reversed_date_ranges() {
        let state = export_state();
        for uri in [
            "/api/export/klines?from=2026-02-30",
            "/api/export/klines?to=2026-13-01",
            "/api/export/klines?from=2000-12-02&to=2000-12-01",
        ] {
            let (status, body) = get_for_test(&state, uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
            let error: Value = serde_json::from_str(&body).expect("error json");
            assert_eq!(error["error"]["code"], "invalid_request", "{uri}");
            assert!(
                error["error"]["hint"].as_str().is_some(),
                "{uri} should include a plain-language hint: {body}"
            );
        }
    }

    #[tokio::test]
    async fn export_filters_klines_by_inclusive_date_range() {
        let state = export_state();
        for date in ["2000-11-30", "2000-12-01", "2000-12-02", "2000-12-03"] {
            state
                .store()
                .upsert_kline(
                    "sh600519",
                    "tdx",
                    "day",
                    "qfq",
                    date,
                    Some(10.0),
                    Some(11.0),
                    Some(9.0),
                    Some(10.5),
                    Some(1000.0),
                    Some(10_500.0),
                    None,
                )
                .expect("insert kline");
        }

        let (status, csv) = get_for_test(
            &state,
            "/api/export/klines?code=sh600519&from=2000-12-01&to=2000-12-02&limit=2",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{csv}");
        assert!(csv.contains("2000-12-01"), "lower bound must be included");
        assert!(csv.contains("2000-12-02"), "upper bound must be included");
        assert!(!csv.contains("2000-11-30"), "row before `from` leaked");
        assert!(!csv.contains("2000-12-03"), "row after `to` leaked");
    }

    #[tokio::test]
    async fn every_date_based_export_filters_before_csv_pagination() {
        let state = export_state();
        seed_dated_export_rows(&state);
        let datasets = [
            "payloads",
            "quotes",
            "minutes",
            "ticks",
            "f10",
            "financials",
            "capital-changes",
            "financial-reports",
            "news",
        ];
        for dataset in datasets {
            let (status, csv) = get_for_test(
                &state,
                &format!("/api/export/{dataset}?from=2000-12-01&to=2000-12-02&limit=100"),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{dataset}: {csv}");
            let data_rows = csv.lines().skip(1).filter(|line| !line.is_empty()).count();
            assert_eq!(data_rows, 2, "{dataset}: expected exactly two rows\n{csv}");
            assert!(csv.contains("2000-12-01"), "{dataset}: lower bound missing");
            assert!(csv.contains("2000-12-02"), "{dataset}: upper bound missing");
            assert!(!csv.contains("2000-11-30"), "{dataset}: row before `from`");
            assert!(!csv.contains("2000-12-03"), "{dataset}: row after `to`");
        }
    }

    #[tokio::test]
    async fn export_supports_one_sided_ranges_and_filtered_zip_bundles() {
        let state = export_state();
        seed_dated_export_rows(&state);

        let (status, csv) =
            get_for_test(&state, "/api/export/minutes?from=2000-12-02&limit=100").await;
        assert_eq!(status, StatusCode::OK, "{csv}");
        assert_eq!(
            csv.lines().skip(1).filter(|line| !line.is_empty()).count(),
            2
        );
        assert!(!csv.contains("2000-12-01"));
        assert!(csv.contains("2000-12-03"));

        let (status, bytes) = get_bytes_for_test(
            &state,
            "/api/export/minutes,ticks?to=2000-12-01&format=zip&limit=100",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("open zip");
        assert_eq!(archive.len(), 2);
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("zip entry");
            let mut csv = String::new();
            std::io::Read::read_to_string(&mut entry, &mut csv).expect("read csv");
            let rows = csv.lines().skip(1).filter(|line| !line.is_empty()).count();
            assert_eq!(rows, 2, "{}: {csv}", entry.name());
            assert!(csv.contains("2000-11-30"), "{}", entry.name());
            assert!(csv.contains("2000-12-01"), "{}", entry.name());
            assert!(!csv.contains("2000-12-02"), "{}", entry.name());
            assert!(!csv.contains("2000-12-03"), "{}", entry.name());
        }
    }

    #[test]
    fn csv_suffix_is_detected_only_as_a_format_value() {
        assert!(wants_csv(Some("format=csv")));
        assert!(wants_csv(Some("code=sh600519&format=csv")));
        assert!(!wants_csv(Some("format=csvx")));
        assert!(!wants_csv(Some("code=format=csv")));
        assert!(!wants_csv(None));
    }

    #[tokio::test]
    async fn task_validate_reports_field_errors_without_writing() {
        let state = export_state();

        let (status, body) =
            post_json_for_test(&state, "/api/tasks/validate", new_task_request("合法任务")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["ok"], json!(true));
        assert_eq!(parsed["errors"], json!([]));

        let (status, body) = post_json_for_test(
            &state,
            "/api/tasks/validate",
            json!({
                "name": " ",
                "dataset": "kline.daily",
                "method": "",
                "params": [],
                "mode": "turbo",
                "shard_size": 0,
                "concurrency": 99,
                "timeout_ms": 1,
                "retry": 99,
                "overlap_days": 999,
                "max_pages": 0,
                "max_records": 0,
                "retention_days": 0,
                "schedule_kind": "daily",
                "schedule_expr": "not-a-time"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["ok"], json!(false));
        let fields: Vec<&str> = parsed["errors"]
            .as_array()
            .expect("errors array")
            .iter()
            .filter_map(|issue| issue["field"].as_str())
            .collect();
        for expected in [
            "name",
            "method",
            "params",
            "mode",
            "schedule_expr",
            "shard_size",
            "concurrency",
            "timeout_ms",
            "retry",
            "overlap_days",
            "max_pages",
            "max_records",
            "retention_days",
        ] {
            assert!(
                fields.contains(&expected),
                "missing field {expected}: {fields:?}"
            );
        }
        assert!(state.store().list_tasks().expect("tasks").is_empty());
    }

    #[tokio::test]
    async fn bulk_task_actions_report_partial_failures_and_audit() {
        let state = export_state();
        let store = state.store();
        let mut first = NewTask::new(
            "bulk-a",
            7709,
            "kline.daily",
            "bars.get",
            json!({ "code": ["sz000001"] }),
            CollectionMode::Incremental,
        );
        first.schedule_kind = "manual".to_owned();
        let first_id = store.create_task(&first).expect("create first");
        let second_id = store.create_task(&first).expect("create second");
        store
            .set_task_enabled(second_id, false)
            .expect("disable second");

        let (status, body) = post_json_for_test(
            &state,
            "/api/tasks/bulk",
            json!({ "action": "disable", "ids": [first_id, 99_999, first_id] }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["succeeded"], json!(1));
        assert_eq!(parsed["failed"], json!(1));
        let results = parsed["results"].as_array().expect("results");
        assert_eq!(results.len(), 2, "duplicate ids must be deduplicated");
        assert_eq!(results[0]["ok"], json!(true));
        assert_eq!(results[1]["id"], json!(99_999));
        assert_eq!(results[1]["ok"], json!(false));
        let stored = store.get_task(first_id).expect("task").expect("exists");
        assert!(!stored.enabled);

        // A disabled task cannot be bulk-run; the failure is per-item.
        let (status, body) = post_json_for_test(
            &state,
            "/api/tasks/bulk",
            json!({ "action": "run", "ids": [first_id] }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["failed"], json!(1));
        assert!(parsed["results"][0]["error"]
            .as_str()
            .is_some_and(|error| error.contains("disabled")));

        // A running task cannot be deleted.
        assert!(state.runs().claim_task(first_id));
        let (status, body) = post_json_for_test(
            &state,
            "/api/tasks/bulk",
            json!({ "action": "delete", "ids": [first_id, second_id] }),
        )
        .await;
        state.runs().release_task(first_id);
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["succeeded"], json!(1));
        assert_eq!(parsed["failed"], json!(1));
        assert!(store.get_task(first_id).expect("task").is_some());
        assert!(store.get_task(second_id).expect("task").is_none());

        let (status, body) = post_json_for_test(
            &state,
            "/api/tasks/bulk",
            json!({ "action": "explode", "ids": [first_id] }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        // The bulk action is audited once with counts (spawned best-effort).
        let mut audited = false;
        for _ in 0..50 {
            let entries = store.recent_audit(50).expect("audit");
            if entries.iter().any(|entry| {
                entry.action == "task.bulk"
                    && entry.detail["action"] == json!("delete")
                    && entry.detail["succeeded"] == json!(1)
            }) {
                audited = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(audited, "missing task.bulk audit entry");
    }

    #[tokio::test]
    async fn run_filters_and_task_last_run_are_exposed() {
        use etdx_store::{RunStart, RunStatus};

        let state = export_state();
        let store = state.store();
        let task = NewTask::new(
            "filter-task",
            7709,
            "kline.daily",
            "bars.get",
            json!({ "code": ["sz000001"] }),
            CollectionMode::Incremental,
        );
        let task_id = store.create_task(&task).expect("create task");
        let mut invalid = NewTask::new(
            "invalid-schedule",
            7709,
            "news.market",
            "f10.channel_news",
            json!({ "news_scope": { "kind": "home", "tab": "hot" } }),
            CollectionMode::Incremental,
        );
        invalid.schedule_kind = "daily".to_owned();
        invalid.schedule_expr = Some("not-a-time".to_owned());
        let invalid_id = store.create_task(&invalid).expect("create invalid");
        fn start(id: i64, trigger: &str) -> RunStart<'_> {
            RunStart {
                task_id: id,
                trigger,
                mode: CollectionMode::Incremental,
                range_start: None,
                range_end: None,
                watermark_before: None,
                resumed_from: None,
            }
        }
        let failed = store
            .begin_run(&start(task_id, "console"), Some(3))
            .expect("run1");
        store
            .finish_run(
                failed,
                RunStatus::Failed,
                5,
                10,
                Some("synthetic boom"),
                None,
            )
            .expect("finish failed");
        let success = store
            .begin_run(&start(task_id, "schedule"), Some(3))
            .expect("run2");
        store
            .finish_run(success, RunStatus::Success, 7, 20, None, None)
            .expect("finish success");
        let paused = store
            .begin_run(&start(invalid_id, "console"), Some(1))
            .expect("run3");
        store
            .finish_run(paused, RunStatus::Paused, 0, 0, None, None)
            .expect("finish paused");

        let (status, body) = get_for_test(
            &state,
            &format!("/api/runs?task_id={task_id}&status=failed&trigger=console&limit=10"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["total"], json!(1));
        assert_eq!(parsed["runs"].as_array().expect("runs").len(), 1);
        assert_eq!(parsed["runs"][0]["id"], json!(failed));
        assert_eq!(parsed["runs"][0]["total_shards"], json!(3));

        let (status, body) = get_for_test(
            &state,
            &format!("/api/runs?task_id={task_id}&status=paused&limit=10"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["total"], json!(0));

        let (status, body) = get_for_test(
            &state,
            &format!("/api/runs?task_id={task_id}&limit=1&offset=1"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["total"], json!(2));
        assert_eq!(parsed["runs"][0]["id"], json!(failed));
        assert_eq!(parsed["offset"], json!(1));

        let (status, body) = get_for_test(
            &state,
            &format!("/api/runs?task_id={task_id}&from=2000-01-01&to=2999-12-31"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["total"], json!(2));

        let (status, body) = get_for_test(
            &state,
            &format!("/api/runs?task_id={task_id}&from=2999-01-01"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(parsed["total"], json!(0));

        let (status, _) = get_for_test(&state, "/api/runs?from=not-a-date").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = get_for_test(&state, "/api/runs?from=2026-12-02&to=2026-12-01").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = get_for_test(&state, "/api/runs?status=bogus").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, body) = get_for_test(&state, "/api/tasks").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let parsed: Value = serde_json::from_str(&body).expect("json");
        let tasks = parsed["tasks"].as_array().expect("tasks");
        let filtered = tasks
            .iter()
            .find(|item| item["id"] == json!(task_id))
            .expect("task present");
        assert_eq!(filtered["schedule_valid"], json!(true));
        assert_eq!(filtered["last_run"]["id"], json!(success));
        assert_eq!(filtered["last_run"]["status"], json!("success"));
        let invalid_row = tasks
            .iter()
            .find(|item| item["id"] == json!(invalid_id))
            .expect("invalid task present");
        assert_eq!(invalid_row["schedule_valid"], json!(false));
        assert_eq!(invalid_row["last_run"]["status"], json!("paused"));
    }

    #[test]
    fn egress_flags_default_to_on_and_follow_settings() {
        let store = match Store::open_in_memory() {
            Ok(store) => store,
            Err(error) => panic!("in-memory store: {error}"),
        };
        let defaults = Egress::from_store(&store);
        assert!(defaults.rest());
        assert!(defaults.csv());
        assert!(defaults.stream());
        assert!(defaults.quotes());
        assert!(defaults.mcp());

        if let Err(error) = store.set_setting("egress.rest.enabled", "false") {
            panic!("write setting: {error}");
        }
        let updated = Egress::from_store(&store);
        assert!(!updated.rest());
        assert!(updated.csv());
    }

    #[test]
    fn news_rate_settings_are_independent_and_validate_proxy() {
        let store = Store::open_in_memory().expect("in-memory store");
        let sina_default = news_rate_settings(&store, "news.sina").expect("defaults");
        assert_eq!(sina_default.min_interval_ms, 1_200);
        assert_eq!(sina_default.jitter_percent, 15);
        assert_eq!(sina_default.max_retries, 2);
        assert_eq!(sina_default.retry_base_delay_ms, 2_000);
        assert_eq!(sina_default.timeout_ms, 8_000);
        assert!(sina_default.proxy.is_none());

        store
            .set_setting("news.cls.min_interval_ms", "3000")
            .expect("write cls setting");
        store
            .set_setting("news.sina.min_interval_ms", "900")
            .expect("write sina setting");
        store
            .set_setting("news.sina.retry_base_delay_ms", "4000")
            .expect("write sina retry delay");
        store
            .set_setting("news.sina.timeout_ms", "15000")
            .expect("write sina timeout");
        let cls = news_rate_settings(&store, "news.cls").expect("cls settings");
        let sina = news_rate_settings(&store, "news.sina").expect("sina settings");
        assert_eq!(cls.min_interval_ms, 3_000);
        assert_eq!(cls.retry_base_delay_ms, 2_000);
        assert_eq!(cls.timeout_ms, 8_000);
        assert_eq!(sina.min_interval_ms, 900);
        assert_eq!(sina.retry_base_delay_ms, 4_000);
        assert_eq!(sina.timeout_ms, 15_000);

        store
            .set_setting("news.sina.proxy", "not a url")
            .expect("write invalid proxy");
        assert!(news_rate_settings(&store, "news.sina").is_err());
    }
}
