#![recursion_limit = "512"]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

//! Collection orchestration and local admin console for Easy-tdxquant.
//!
//! The news slice normalizes 7615 news pages into storage inputs, decides
//! whether a paginated run should continue, and drives that page loop through
//! an injectable RPC boundary. The server slice exposes the pipeline and data
//! plane over HTTP: loopback-bound only, no login layer, every mutation
//! attributed to a local actor in the audit log.

pub mod agents;
pub mod alerts;
pub mod api_alerts;
pub mod api_boards;
pub mod api_briefs;
pub mod api_cninfo;
pub mod api_data;
pub mod api_decision;
pub mod api_egress;
pub mod api_events;
pub mod api_export;
pub mod api_facts;
pub mod api_layer_facts;
pub mod api_layer_rules;
pub mod api_market;
pub mod api_monitor;
pub mod api_ops;
pub mod api_paper;
pub mod api_presets;
pub mod api_qa;
pub mod api_replay;
pub mod api_research;
pub mod api_sectors;
pub mod api_security;
pub mod api_selfcheck;
pub mod api_settings;
pub mod api_stocks;
pub mod api_watchlist;
pub mod api_workbench;
pub mod auth;
pub mod briefs;
pub mod call_stats;
pub mod classify;
pub mod clock;
pub mod collect;
pub mod datasets;
pub mod decision;
pub mod export;
pub mod facts_backfill;
pub mod facts_sync;
pub mod financial_sync;
pub mod layer_rules;
pub mod llm;
pub mod llm_context;
pub mod news;
pub mod news_collect;
pub mod news_gateway;
pub mod news_media;
pub mod news_search;
pub mod paper;
pub mod qa;
pub mod rate_limit;
pub mod replay;
pub mod research;
pub mod research_memory;
pub mod retention;
pub mod rpc;
pub mod runs;
pub mod schedule;
pub mod scheduler;
pub mod server;
pub mod stock_context;
pub mod stock_data;
pub mod ws_ticket;

pub use clock::{format_iso_utc, now_epoch, parse_iso_utc, shanghai_date};
pub use collect::{
    build_shards, count_rows, execute_run, execute_run_cancellable, run_task, start_run,
    CollectError, Rpc, RunOptions, RunReport,
};
pub use datasets::{persist_typed, persist_typed_in, TypedOutcome};
pub use news::{
    channel_scopes, decide_page, home_scopes, parse_news_page, NewsPage, NewsScope, PageDecision,
    StopReason, HOME_TABS,
};
pub use news_collect::{
    collect_news_scope, NewsCollectError, NewsRpc, NewsRunOptions, NewsRunReport,
};
pub use news_gateway::GatewayNewsRpc;
pub use retention::{prune, prune_blocking, RetentionPolicy, RetentionReport};
pub use rpc::ThrottledRpc;
pub use runs::RunRegistry;
pub use schedule::{is_due, next_due, Schedule, ScheduleError};
pub use server::{
    router, run, ConsoleConfig, ConsoleError, ConsoleState, DEFAULT_POOL_SIZE, MAX_POOL_SIZE,
    STREAM_PATH,
};
