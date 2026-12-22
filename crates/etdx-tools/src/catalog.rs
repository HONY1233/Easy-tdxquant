//! Machine-readable port catalog.
//!
//! The registry answers "what exists"; this module adds the operator-facing
//! context: which port it speaks, which family it belongs to, where it can be
//! used, and what is still missing. The console serves it at `/api/catalog`,
//! and [`validate`] is the contract test that keeps it honest as methods are
//! added.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{mcp_registry, registry};

pub const STATUS_AVAILABLE: &str = "available";
pub const STATUS_PARTIAL: &str = "partial";
pub const STATUS_MISSING: &str = "missing";

#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    /// Method name (`f10.company_profile`), MCP name (`data_query`) or route
    /// (`GET /api/catalog`).
    pub id: String,
    /// `rpc` / `mcp` / `rest` / `ws`.
    pub surface: &'static str,
    /// `7709`, `7615` or `local`.
    pub port: &'static str,
    pub family: String,
    pub status: &'static str,
    pub channels: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub total: usize,
    pub rpc: usize,
    pub mcp: usize,
    pub rest: usize,
    pub ws: usize,
    pub available: usize,
    pub partial: usize,
    pub missing: usize,
    pub ports: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
    pub counts: Counts,
}

fn entry(
    id: impl Into<String>,
    surface: &'static str,
    port: &'static str,
    family: impl Into<String>,
    status: &'static str,
    channels: &[&'static str],
    note: Option<&'static str>,
) -> CatalogEntry {
    CatalogEntry {
        id: id.into(),
        surface,
        port,
        family: family.into(),
        status,
        channels: channels.to_vec(),
        note,
    }
}

fn rpc_entry(method: &str) -> CatalogEntry {
    let port = if method.starts_with("f10.") || method == "money_flow.history" {
        "7615"
    } else if method.starts_with("news.") || method.starts_with("market.") {
        "443"
    } else {
        "7709"
    };
    let family = if method.contains('.') {
        method
            .split_once('.')
            .map_or("session", |(service, _)| service)
    } else {
        // `ping` / `clear_cache` are session-level, not their own family.
        "session"
    };
    let channels: &[&str] = if method == "quotes.subscribe" {
        &["ws"]
    } else if method.starts_with("session.")
        || matches!(method, "ping" | "clear_cache")
        || method.starts_with("resources.")
        || method.starts_with("workdays.")
        || method.starts_with("market.")
    {
        &["rpc"]
    } else {
        &["rpc", "collect"]
    };
    let note = match method {
        "quotes.subscribe" => Some("网关 WS；需 --stream-conns>0"),
        "quotes.poll_push" | "quotes.drain_pushes" => Some("读取订阅推送缓存，需先订阅"),
        "news.cls_telegraph" => Some("财联社 7×24 电报；公网 HTTPS，需联网"),
        "news.sina_7x24" => Some("新浪财经 7×24 直播；公网 HTTPS，需联网"),
        "market.emotion" => Some("财联社市场情绪；公网 HTTPS，需联网"),
        "market.sector_heat" => Some("财联社板块热度；公网 HTTPS，需联网"),
        "market.sector_rotation" => Some("财联社板块轮动；公网 HTTPS，需联网"),
        "market.limit_up_pool" => Some("东方财富涨停池；公网 HTTPS，需联网"),
        "market.limit_down_pool" => Some("东方财富跌停池；公网 HTTPS，需联网"),
        "market.yesterday_limit_up" => Some("东方财富昨日涨停；公网 HTTPS，需联网"),
        "market.hot_rank" => Some("同花顺人气榜；公网 HTTPS，需联网"),
        "market.zt_reasons" => Some("财联社涨停原因；公网 HTTPS，需联网"),
        "market.emotion_kph" => Some("开盘啦市场情绪（实时/历史）；公网 HTTPS，需联网"),
        "market.kph_sector_ranking" => Some("开盘啦板块排行；公网 HTTPS，需联网"),
        "market.kph_sector_stocks" => Some("开盘啦板块历史成分股；公网 HTTPS，需联网"),
        "market.kph_limit_history" => Some("开盘啦历史涨跌停/风标池；公网 HTTPS，需联网"),
        "market.kph_limit_ladder" => Some("开盘啦涨停梯队；公网 HTTPS，需联网"),
        "market.kph_market_review" => Some("开盘啦盘面梳理；公网 HTTPS，需联网"),
        "market.kph_limit_resumption" => Some("开盘啦涨停复盘；公网 HTTPS，需联网"),
        "market.cls_wind" => Some("财联社今日风口；公网 HTTPS，需联网"),
        "market.cls_wind_stocks" => Some("财联社风口个股；公网 HTTPS，需联网"),
        "market.cls_mainline" => Some("财联社盘面主线；公网 HTTPS，需联网"),
        "market.em_changes" => Some("东方财富盘口异动列表；公网 HTTPS，需联网"),
        "market.em_change_detail" => Some("东方财富个股异动详情；公网 HTTPS，需联网"),
        "market.em_index_quotes" => Some("东方财富指数行情；公网 HTTPS，需联网"),
        "market.em_sectors" => Some("东方财富板块排行；公网 HTTPS，需联网"),
        "market.em_sector_stocks" => Some("东方财富板块成分股；公网 HTTPS，需联网"),
        "market.em_stock_belongs" => Some("东方财富个股所属板块；公网 HTTPS，需联网"),
        "market.cls_sector_industry" => Some("财联社行业板块；公网 HTTPS，需联网"),
        "market.cls_stock_kline" => Some("财联社个股 K 线；公网 HTTPS，需联网"),
        "market.cls_stock_timeline" => Some("财联社个股分时；公网 HTTPS，需联网"),
        "market.wencai_query" => {
            Some("问财自然语言选股（第三方 Cookie 服务，手动查询）；公网 HTTPS，需联网")
        }
        "market.diagnostics" => Some("市场雷达限流/重试/冷却诊断"),
        _ => None,
    };
    entry(
        method,
        "rpc",
        port,
        family,
        STATUS_AVAILABLE,
        channels,
        note,
    )
}

fn mcp_entry(name: &str) -> CatalogEntry {
    let hq = mcp_registry::lookup(name).is_some_and(|tool| tool.hq);
    let port = if name.starts_with("data_") {
        "local"
    } else if hq {
        "7709"
    } else {
        "7615"
    };
    let family = name.split_once('_').map_or(name, |(head, _)| head);
    let (status, note) = match name {
        "index_close" => (
            STATUS_AVAILABLE,
            Some("走 7709 指数日线（kind=index）；不依赖未确认的 ReqId=200134"),
        ),
        "data_query" | "data_status" | "data_changes" => (
            STATUS_AVAILABLE,
            Some("查本地采集库，不是实时行情；需控制台数据库"),
        ),
        "docs_index" => (STATUS_AVAILABLE, Some("返回 etdx://docs/* resource URI")),
        _ => (STATUS_AVAILABLE, None),
    };
    entry(name, "mcp", port, family, status, &["mcp"], note)
}

/// REST/WS surfaces that are not gateway methods. Kept deliberately short:
/// this is the data-out and operations surface an operator needs to discover.
fn console_entries() -> Vec<CatalogEntry> {
    vec![
        entry(
            "GET /api/data/changes",
            "rest",
            "local",
            "data-out",
            STATUS_AVAILABLE,
            &["rest"],
            Some("change_log 分页读取；since_seq/next_seq 续传"),
        ),
        entry(
            "WS /api/data/stream",
            "ws",
            "local",
            "data-out",
            STATUS_AVAILABLE,
            &["ws"],
            Some(
                "subscribe/data.change/data.snapshot/task.subscribe/stream.lagged；不占 7709 连接",
            ),
        ),
        entry(
            "GET /api/datasets",
            "rest",
            "local",
            "monitor",
            STATUS_AVAILABLE,
            &["rest"],
            None,
        ),
        entry(
            "GET /api/datasets/{dataset}/coverage",
            "rest",
            "local",
            "monitor",
            STATUS_AVAILABLE,
            &["rest"],
            Some("仅 K 线与新闻支持日期对账"),
        ),
        entry(
            "GET /api/runs",
            "rest",
            "local",
            "runs",
            STATUS_AVAILABLE,
            &["rest"],
            None,
        ),
        entry(
            "GET /api/mcp/tools",
            "rest",
            "local",
            "mcp",
            STATUS_AVAILABLE,
            &["rest"],
            None,
        ),
        entry(
            "GET /api/mcp/calls",
            "rest",
            "local",
            "mcp",
            STATUS_AVAILABLE,
            &["rest"],
            Some("由 etdx-mcp 进程写入"),
        ),
        entry(
            "GET /api/news/telegraph",
            "rest",
            "local",
            "news",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社 7×24 电报实时页，代理 news.cls_telegraph"),
        ),
        entry(
            "GET /api/news/telegraph/status",
            "rest",
            "local",
            "news",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社限流/重试/冷却诊断"),
        ),
        entry(
            "GET /api/news/sina",
            "rest",
            "local",
            "news",
            STATUS_AVAILABLE,
            &["rest"],
            Some("新浪财经 7×24 直播实时页，代理 news.sina_7x24"),
        ),
        entry(
            "GET /api/news/telegraph/history",
            "rest",
            "local",
            "news",
            STATUS_AVAILABLE,
            &["rest"],
            Some("已采集财联社电报检索（分类/关键词/日期）"),
        ),
        entry(
            "GET /api/news/telegraph/{id}",
            "rest",
            "local",
            "news",
            STATUS_AVAILABLE,
            &["rest"],
            Some("已采集财联社电报正文详情"),
        ),
        entry(
            "GET /api/market/emotion",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("市场情绪；代理 market.emotion，15 秒缓存"),
        ),
        entry(
            "GET /api/market/sector-heat",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("板块热度；代理 market.sector_heat，15 秒缓存"),
        ),
        entry(
            "GET /api/market/sector-rotation",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("板块轮动；days 1–10，代理 market.sector_rotation"),
        ),
        entry(
            "GET /api/market/limit-up",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("涨停池；可选 date，代理 market.limit_up_pool"),
        ),
        entry(
            "GET /api/market/limit-down",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("跌停池；可选 date，代理 market.limit_down_pool"),
        ),
        entry(
            "GET /api/market/yesterday-limit-up",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("昨日涨停表现；可选 date，代理 market.yesterday_limit_up"),
        ),
        entry(
            "GET /api/market/hot-rank",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("人气榜；limit 1–100，60 秒缓存"),
        ),
        entry(
            "GET /api/market/zt-reasons",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("当日涨停原因；代理 market.zt_reasons"),
        ),
        entry(
            "GET /api/market/status",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("市场雷达限流/重试/冷却诊断"),
        ),
        entry(
            "GET /api/market/emotion-kph",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦市场情绪；代理 market.emotion_kph"),
        ),
        entry(
            "GET /api/market/kph/sector-ranking",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦板块排行；代理 market.kph_sector_ranking"),
        ),
        entry(
            "GET /api/market/kph/sector-stocks",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦板块历史成分股；代理 market.kph_sector_stocks"),
        ),
        entry(
            "GET /api/market/kph/limit-history",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦历史涨跌停/风标池；代理 market.kph_limit_history"),
        ),
        entry(
            "GET /api/market/kph/limit-ladder",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦涨停梯队；代理 market.kph_limit_ladder"),
        ),
        entry(
            "GET /api/market/kph/market-review",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦盘面梳理；代理 market.kph_market_review"),
        ),
        entry(
            "GET /api/market/kph/limit-resumption",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("开盘啦涨停复盘；代理 market.kph_limit_resumption"),
        ),
        entry(
            "GET /api/market/cls/wind",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社今日风口；代理 market.cls_wind"),
        ),
        entry(
            "GET /api/market/cls/wind-stocks",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社风口个股；代理 market.cls_wind_stocks"),
        ),
        entry(
            "GET /api/market/cls/mainline",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社盘面主线；代理 market.cls_mainline"),
        ),
        entry(
            "GET /api/market/changes",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("东方财富盘口异动；代理 market.em_changes"),
        ),
        entry(
            "GET /api/market/changes/detail",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("东方财富个股异动详情；代理 market.em_change_detail"),
        ),
        entry(
            "GET /api/market/em/index-quotes",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("东方财富指数行情；代理 market.em_index_quotes"),
        ),
        entry(
            "GET /api/market/em/sectors",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("东方财富板块排行；代理 market.em_sectors"),
        ),
        entry(
            "GET /api/market/em/sector-stocks",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("东方财富板块成分股；代理 market.em_sector_stocks"),
        ),
        entry(
            "GET /api/market/em/stock-belongs",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("东方财富个股所属板块；代理 market.em_stock_belongs"),
        ),
        entry(
            "GET /api/market/cls/sector-industry",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社行业板块；代理 market.cls_sector_industry"),
        ),
        entry(
            "GET /api/market/cls/stock-kline",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社个股 K 线；代理 market.cls_stock_kline"),
        ),
        entry(
            "GET /api/market/cls/stock-timeline",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("财联社个股分时；代理 market.cls_stock_timeline"),
        ),
        entry(
            "GET /api/market/wencai",
            "rest",
            "local",
            "market",
            STATUS_AVAILABLE,
            &["rest"],
            Some("问财自然语言选股；代理 market.wencai_query"),
        ),
        entry(
            "GET /api/catalog",
            "rest",
            "local",
            "catalog",
            STATUS_AVAILABLE,
            &["rest"],
            Some("本清单；计数与注册表一致"),
        ),
    ]
}

pub fn entries() -> Vec<CatalogEntry> {
    let mut out = registry::gateway_methods()
        .iter()
        .map(|method| rpc_entry(method))
        .collect::<Vec<_>>();
    out.extend(registry::mcp_tool_names().into_iter().map(mcp_entry));
    out.extend(console_entries());
    out
}

pub fn counts(entries: &[CatalogEntry]) -> Counts {
    let mut counts = Counts {
        total: entries.len(),
        ..Counts::default()
    };
    for entry in entries {
        // Surface counts answer "what can I call today"; planned gaps are only
        // in `missing`, so a 7709 count never includes a method that 404s.
        if entry.status == STATUS_MISSING {
            counts.missing += 1;
        } else {
            match entry.surface {
                "rpc" => counts.rpc += 1,
                "mcp" => counts.mcp += 1,
                "rest" => counts.rest += 1,
                "ws" => counts.ws += 1,
                _ => {}
            }
        }
        match entry.status {
            STATUS_AVAILABLE => counts.available += 1,
            STATUS_PARTIAL => counts.partial += 1,
            _ => {}
        }
        *counts.ports.entry(entry.port.to_owned()).or_default() += 1;
    }
    counts
}

pub fn catalog() -> Catalog {
    let entries = entries();
    let counts = counts(&entries);
    Catalog { entries, counts }
}

/// Contract check shared by the test suite and any caller that wants to fail
/// closed when the catalog drifts from the registry.
pub fn validate() -> Result<(), String> {
    let entries = entries();
    let mut seen = std::collections::HashSet::new();
    for entry in &entries {
        if entry.port.is_empty() || entry.family.is_empty() {
            return Err(format!("{} has an empty port or family", entry.id));
        }
        if !seen.insert((entry.surface, entry.id.clone())) {
            return Err(format!(
                "duplicate catalog entry {}/{}",
                entry.surface, entry.id
            ));
        }
    }

    let methods = registry::gateway_methods();
    for method in &methods {
        let matches = entries
            .iter()
            .filter(|entry| entry.surface == "rpc" && entry.id == *method)
            .count();
        if matches != 1 {
            return Err(format!("rpc {method} has {matches} catalog entries"));
        }
    }
    for name in registry::mcp_tool_names() {
        let matches = entries
            .iter()
            .filter(|entry| entry.surface == "mcp" && entry.id == name)
            .count();
        if matches != 1 {
            return Err(format!("mcp {name} has {matches} catalog entries"));
        }
    }
    let registered = entries
        .iter()
        .filter(|entry| matches!(entry.surface, "rpc" | "mcp") && entry.status != STATUS_MISSING)
        .count();
    let (rpc, mcp) = registry::counts();
    if registered != rpc + mcp {
        return Err(format!(
            "catalog has {registered} registered rpc/mcp entries, registry has {}",
            rpc + mcp
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn catalog_matches_the_registry() {
        validate().expect("catalog must cover every registered method and tool");
        let counts = catalog().counts;
        assert_eq!(counts.rpc, registry::gateway_methods().len());
        assert_eq!(counts.mcp, registry::mcp_tool_names().len());
        assert_eq!(
            counts.total,
            counts.rpc + counts.mcp + counts.rest + counts.ws + counts.missing
        );
        assert_eq!(
            counts.total,
            counts.available + counts.partial + counts.missing
        );
    }

    #[test]
    fn index_close_uses_the_7709_kline_channel() {
        let entries = entries();
        let index = entries
            .iter()
            .find(|entry| entry.id == "index_close")
            .expect("index close is listed");
        assert_eq!(index.status, STATUS_AVAILABLE);
        assert_eq!(index.port, "7709");
        assert!(index.note.is_some());

        let stream = entries
            .iter()
            .find(|entry| entry.id == "WS /api/data/stream")
            .expect("data stream is listed");
        assert_eq!(stream.status, STATUS_AVAILABLE);
        assert_eq!(stream.port, "local");
    }

    #[test]
    fn local_data_tools_are_marked_local() {
        let entries = entries();
        for name in ["data_query", "data_status", "data_changes"] {
            let entry = entries
                .iter()
                .find(|entry| entry.surface == "mcp" && entry.id == name)
                .expect("data tool is listed");
            assert_eq!(entry.port, "local");
            assert_eq!(entry.channels, vec!["mcp"]);
        }
    }

    #[test]
    fn subscribe_is_ws_only_and_f10_is_7615() {
        let entries = entries();
        let subscribe = entries
            .iter()
            .find(|entry| entry.id == "quotes.subscribe")
            .expect("subscribe is listed");
        assert_eq!(subscribe.channels, vec!["ws"]);
        let profile = entries
            .iter()
            .find(|entry| entry.id == "f10.company_profile")
            .expect("f10 profile is listed");
        assert_eq!(profile.port, "7615");
        assert_eq!(profile.family, "f10");
    }
}
