//! Public A-share market radar clients.
//!
//! This module wraps a small set of public web endpoints used for market
//! sentiment, sector heat/rotation, limit-up/down pools and the THS popularity
//! ranking. It reuses the F10 HTTP/TLS/DNS/proxy stack and enforces a shared
//! minimum request interval, jitter, retry/backoff and cooldown so console
//! refreshes cannot hammer the upstreams.
//!
//! The endpoints are undocumented and may change without notice; callers must
//! treat missing fields as missing rather than guessing values.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{FixedOffset, NaiveDate, Utc};
use serde_json::{json, Map, Value};
use url::Url;

use crate::f10::{
    F10Client, F10ClientBuilder, F10Diagnostics, Header, ProxyUrl, ResolverPolicy, TlsPolicy,
};
use crate::news::{sign_params, RateLimiter};
use crate::{Error, ErrorKind, OperationOptions, Result};

pub const CLS_QUOTE_BASE_URL: &str = "https://x-quote.cls.cn/";
pub const CLS_API_BASE_URL: &str = "https://api3.cls.cn/";
pub const EASTMONEY_PUSH2EX_BASE_URL: &str = "https://push2ex.eastmoney.com/";
pub const EASTMONEY_PUSH2DELAY_BASE_URL: &str = "https://push2delay.eastmoney.com/";
pub const EASTMONEY_PUSH2_BASE_URL: &str = "https://push2.eastmoney.com/";
pub const EASTMONEY_PUSH2HIS_BASE_URL: &str = "https://push2his.eastmoney.com/";
pub const THS_HOT_BASE_URL: &str = "https://dq.10jqka.com.cn/";
pub const KPH_REALTIME_BASE_URL: &str = "https://apphwshhq.kaipanhong.com/";
pub const KPH_HISTORY_BASE_URL: &str = "https://apphis.kaipanhong.com/";
pub const LEVIZHANG_BASE_URL: &str = "https://api.levizhang.com/";
pub const WENCAI_BASE_URL: &str = "https://www.iwencai.com/";

const CLS_ANDROID_SV: &str = "8.7.4";
const CLS_WEB_SV: &str = "8.4.6";
const KPH_PATH: &str = "/w1/api/index.php";
const KPH_DEVICE_ID: &str = "1a609dd6-b2b8-3bf9-ac40-a77581551454";
const EM_DEFAULT_INDICES: &[&str] = &[
    "上证指数",
    "深证成指",
    "创业板指",
    "科创50",
    "沪深300",
    "中证500",
];

const TRANSIENT_FAILURE_COOLDOWN_CAP: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug)]
enum Upstream {
    Cls,
    ClsApi,
    Eastmoney,
    EastmoneyDelay,
    EastmoneyPush2,
    EastmoneyHis,
    Ths,
    KphRealtime,
    KphHistory,
    Levizhang,
}

impl Upstream {
    fn name(self) -> &'static str {
        match self {
            Self::Cls => "cls",
            Self::ClsApi => "cls_api",
            Self::Eastmoney => "eastmoney",
            Self::EastmoneyDelay => "eastmoney_delay",
            Self::EastmoneyPush2 => "eastmoney_push2",
            Self::EastmoneyHis => "eastmoney_his",
            Self::Ths => "ths",
            Self::KphRealtime => "kph_realtime",
            Self::KphHistory => "kph_history",
            Self::Levizhang => "levizhang",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct MarketPolicy {
    min_interval: Duration,
    jitter_percent: u8,
    max_retries: u32,
    retry_base_delay: Duration,
    cooldown: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpstreamCooldown {
    pub upstream: String,
    pub remaining_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketDiagnostics {
    pub min_interval_ms: u64,
    pub jitter_percent: u8,
    pub max_retries: u32,
    pub retry_base_delay_ms: u64,
    pub cooldown_ms: u64,
    pub completed_requests: u64,
    pub retries: u64,
    pub consecutive_failures: u32,
    /// Maximum of global and per-upstream cooldown remaining (backward compatible).
    pub cooldown_remaining_ms: u64,
    /// Full cooldown triggered by 403/429; applies to every upstream.
    pub global_cooldown_remaining_ms: u64,
    /// Short retry-exhausted cooldowns isolated per upstream.
    pub upstream_cooldowns: Vec<UpstreamCooldown>,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Default)]
struct MarketState {
    completed_requests: u64,
    retries: u64,
    consecutive_failures: u32,
    /// Full cooldown from rate-limit or permanent failures; applies globally.
    cooldown_until: Option<Instant>,
    /// Short cooldown after retry-exhausted transport failures. Isolated per
    /// upstream so one dead host cannot block every radar panel.
    upstream_cooldowns: HashMap<&'static str, Instant>,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_error: Option<String>,
}

/// Synchronous public market-data client. Clones share transport owners,
/// limiter and diagnostic state.
#[derive(Clone, Debug)]
pub struct MarketClient {
    cls: F10Client,
    cls_api: F10Client,
    eastmoney: F10Client,
    eastmoney_delay: F10Client,
    eastmoney_push2: F10Client,
    eastmoney_his: F10Client,
    ths: F10Client,
    kph_realtime: F10Client,
    kph_history: F10Client,
    levizhang: F10Client,
    wencai_builder: F10ClientBuilder,
    wencai_base_url: String,
    policy: MarketPolicy,
    rate_limit: Arc<RateLimiter>,
    state: Arc<Mutex<MarketState>>,
}

impl MarketClient {
    pub fn builder() -> MarketClientBuilder {
        MarketClientBuilder::new()
    }

    /// CLS market sentiment (`x-quote.cls.cn`).
    pub fn emotion(&self, options: &OperationOptions) -> Result<Value> {
        let params = signed_params(
            vec![
                ("app", "CailianpressWeb".to_owned()),
                ("os", "web".to_owned()),
                ("sv", CLS_WEB_SV.to_owned()),
            ],
            &[],
        )?;
        let url = endpoint_url(
            self.cls.config().base_url(),
            "/v2/quote/a/stock/emotion",
            &params,
        )?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS market emotion")?;
        let data = root
            .get("data")
            .filter(|value| value.is_object())
            .ok_or_else(|| protocol("CLS market emotion is missing data"))?;
        Ok(json!({
            "source": "cls",
            "market_degree": field_or_null(data, "market_degree"),
            "shsz_balance": field_or_null(data, "shsz_balance"),
            "shsz_balance_change_px": field_or_null(data, "shsz_balance_change_px"),
            "preview_balance": field_or_null(data, "preview_balance"),
            "preview_balance_change_px": field_or_null(data, "preview_balance_change_px"),
            "up_ratio": field_or_null(data, "up_ratio"),
            "up_ratio_num": field_or_null(data, "up_ratio_num"),
            "up_open_num": field_or_null(data, "up_open_num"),
            "performance": field_or_null(data, "performance"),
            "up_open_ratio": field_or_null(data, "up_open_ratio"),
            "profit_ratio": field_or_null(data, "profit_ratio"),
            "up_down_dis": data.get("up_down_dis").cloned().unwrap_or_else(|| json!({})),
            "limit_up_board": parse_limit_up_board(data),
        }))
    }

    /// CLS sector heat ranking.
    pub fn sector_heat(&self, options: &OperationOptions) -> Result<Value> {
        let params = signed_params(cls_android_params(), &[])?;
        let url = endpoint_url(
            self.cls.config().base_url(),
            "/v2/quote/a/plate/plate_heat_list",
            &params,
        )?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS sector heat")?;
        let rows = root
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("CLS sector heat is missing data"))?;
        let items = rows
            .iter()
            .filter_map(|row| row.as_object().map(parse_sector_heat_row))
            .collect::<Vec<_>>();
        Ok(json!({ "source": "cls", "items": items }))
    }

    /// CLS sector rotation over the last `days` trading days.
    pub fn sector_rotation(&self, days: u32, options: &OperationOptions) -> Result<Value> {
        if !(1..=10).contains(&days) {
            return Err(invalid("sector rotation days must be between 1 and 10"));
        }
        let params = signed_params(cls_android_params(), &[("days", days.to_string())])?;
        let url = endpoint_url(
            self.cls.config().base_url(),
            "/v2/quote/a/plate/rotation",
            &params,
        )?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS sector rotation")?;
        let rows = root
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("CLS sector rotation is missing data"))?;
        let items = rows
            .iter()
            .filter_map(|row| row.as_object().map(parse_sector_rotation_row))
            .collect::<Vec<_>>();
        Ok(json!({ "source": "cls", "days": days, "items": items }))
    }

    /// Eastmoney limit-up pool for one trading day.
    pub fn limit_up_pool(&self, date: Option<&str>, options: &OperationOptions) -> Result<Value> {
        let date = normalize_trade_date(date)?;
        let params = em_pool_params("fbt:asc", &date);
        let url = endpoint_url(
            self.eastmoney.config().base_url(),
            "/getTopicZTPool",
            &params,
        )?;
        let root = self.request_json(Upstream::Eastmoney, url, options)?;
        ensure_em_success(&root, "Eastmoney limit-up pool")?;
        let rows = em_pool_rows(&root);
        let items = rows
            .iter()
            .filter_map(|row| row.as_object().map(|item| parse_limit_up_row(&date, item)))
            .collect::<Vec<_>>();
        Ok(json!({ "source": "eastmoney", "date": date, "items": items }))
    }

    /// Eastmoney limit-down pool for one trading day.
    pub fn limit_down_pool(&self, date: Option<&str>, options: &OperationOptions) -> Result<Value> {
        let date = normalize_trade_date(date)?;
        let params = em_pool_params("fund:asc", &date);
        let url = endpoint_url(
            self.eastmoney.config().base_url(),
            "/getTopicDTPool",
            &params,
        )?;
        let root = self.request_json(Upstream::Eastmoney, url, options)?;
        ensure_em_success(&root, "Eastmoney limit-down pool")?;
        let rows = em_pool_rows(&root);
        let items = rows
            .iter()
            .filter_map(|row| {
                row.as_object()
                    .map(|item| parse_limit_down_row(&date, item))
            })
            .collect::<Vec<_>>();
        Ok(json!({ "source": "eastmoney", "date": date, "items": items }))
    }

    /// Eastmoney yesterday-limit-up performance for one trading day.
    pub fn yesterday_limit_up(
        &self,
        date: Option<&str>,
        options: &OperationOptions,
    ) -> Result<Value> {
        let date = normalize_trade_date(date)?;
        let params = em_pool_params("zs:desc", &date);
        let url = endpoint_url(
            self.eastmoney.config().base_url(),
            "/getYesterdayZTPool",
            &params,
        )?;
        let root = self.request_json(Upstream::Eastmoney, url, options)?;
        ensure_em_success(&root, "Eastmoney yesterday limit-up")?;
        let rows = em_pool_rows(&root);
        let items = rows
            .iter()
            .filter_map(|row| {
                row.as_object()
                    .map(|item| parse_yesterday_limit_up_row(&date, item))
            })
            .collect::<Vec<_>>();
        Ok(json!({ "source": "eastmoney", "date": date, "items": items }))
    }

    /// THS popularity ranking (rank/code/name/tag only; quotes are not fetched
    /// here so one refresh costs exactly one upstream request).
    pub fn hot_rank(&self, limit: u32, options: &OperationOptions) -> Result<Value> {
        if !(1..=100).contains(&limit) {
            return Err(invalid("hot rank limit must be between 1 and 100"));
        }
        let params = vec![
            ("stock_type".to_owned(), "a".to_owned()),
            ("type".to_owned(), "hour".to_owned()),
            ("list_type".to_owned(), "normal".to_owned()),
        ];
        let url = endpoint_url(
            self.ths.config().base_url(),
            "/fuyao/hot_list_data/out/hot_list/v1/stock",
            &params,
        )?;
        let root = self.request_json(Upstream::Ths, url, options)?;
        let status = int_field(&root, "status_code").unwrap_or(0);
        if status != 0 {
            let message = text_field(&root, "status_msg");
            return Err(api_error(format!(
                "THS hot rank returned status_code {status}: {message}"
            )));
        }
        let rows = root
            .get("data")
            .and_then(|data| data.get("stock_list"))
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("THS hot rank is missing data.stock_list"))?;
        let items = rows
            .iter()
            .take(limit as usize)
            .enumerate()
            .filter_map(|(index, row)| {
                row.as_object()
                    .map(|item| parse_hot_rank_row(index + 1, item))
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "ths",
            "quote_enriched": false,
            "items": items,
        }))
    }

    /// CLS current-day limit-up pool with reasons (today only upstream).
    pub fn zt_reasons(&self, options: &OperationOptions) -> Result<Value> {
        let params = signed_params(
            vec![
                ("app", "CailianpressWeb".to_owned()),
                ("os", "web".to_owned()),
                ("rever", "1".to_owned()),
                ("sv", CLS_WEB_SV.to_owned()),
                ("type", "up_pool".to_owned()),
                ("way", "last_px".to_owned()),
            ],
            &[],
        )?;
        let url = endpoint_url(
            self.cls.config().base_url(),
            "/quote/index/up_down_analysis",
            &params,
        )?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS limit-up reasons")?;
        let rows = root
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("CLS limit-up reasons is missing data"))?;
        let items = rows
            .iter()
            .filter_map(|row| row.as_object().map(parse_zt_reason_row))
            .collect::<Vec<_>>();
        Ok(json!({ "source": "cls", "items": items }))
    }

    /// Kaipanhong market emotion (realtime or historical).
    pub fn emotion_kph(&self, date: Option<&str>, options: &OperationOptions) -> Result<Value> {
        let (date, realtime) = kph_date_route(date)?;
        let (upstream, params) = if realtime {
            (
                Upstream::KphRealtime,
                kph_params(&[("a", "ZhangFuDetail"), ("c", "HomeDingPan")]),
            )
        } else {
            (
                Upstream::KphHistory,
                kph_params(&[
                    ("a", "HisZhangFuDetail"),
                    ("c", "HisHomeDingPan"),
                    ("Day", date.as_str()),
                ]),
            )
        };
        let url = endpoint_url(self.transport(upstream).config().base_url(), KPH_PATH, &[])?;
        let root = self.request_form_json(upstream, url, &params, options)?;
        ensure_kph_success(&root, "KPH market emotion")?;
        let info = root
            .get("info")
            .filter(|value| value.is_object())
            .ok_or_else(|| protocol("KPH market emotion is missing info"))?;
        let mut rise_dist = Map::new();
        for index in 1..=10 {
            let key = index.to_string();
            rise_dist.insert(key.clone(), field_or_null(info, &key));
        }
        let mut fall_dist = Map::new();
        for index in (-10..=-1).rev() {
            let key = index.to_string();
            fall_dist.insert(key.clone(), field_or_null(info, &key));
        }
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "realtime": realtime,
            "zt": field_or_null(info, "ZT"),
            "dt": field_or_null(info, "DT"),
            "sjzt": field_or_null(info, "SJZT"),
            "sjdt": field_or_null(info, "SJDT"),
            "stzt": field_or_null(info, "STZT"),
            "stdt": field_or_null(info, "STDT"),
            "rise_num": field_or_null(info, "SZJS"),
            "fall_num": field_or_null(info, "XDJS"),
            "sign": field_or_null(info, "sign"),
            "flat": field_or_null(info, "0"),
            "rise_dist": rise_dist,
            "fall_dist": fall_dist,
            "szln": field_or_null(info, "szln"),
            "qscln": field_or_null(info, "qscln"),
            "s_zrcs": field_or_null(info, "s_zrcs"),
            "q_zrcs": field_or_null(info, "q_zrcs"),
        }))
    }

    /// Kaipanhong sector ranking (industry / region / selected).
    pub fn kph_sector_ranking(
        &self,
        date: Option<&str>,
        zs_type: Option<&str>,
        limit: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        if !(1..=200).contains(&limit) {
            return Err(invalid(
                "KPH sector ranking limit must be between 1 and 200",
            ));
        }
        let (zs_type_name, zs_type_code, type_code) = normalize_zs_type(zs_type)?;
        let (date, realtime) = kph_date_route(date)?;
        let upstream = if realtime {
            Upstream::KphRealtime
        } else {
            Upstream::KphHistory
        };
        let mut items = Vec::new();
        let mut offset = 0usize;
        let mut last_page_full = false;
        while items.len() < limit as usize {
            let params = kph_params(&[
                ("a", "RealRankingInfo"),
                ("c", "ZhiShuRanking"),
                ("Order", "1"),
                ("st", "50"),
                ("Index", &offset.to_string()),
                ("Date", date.as_str()),
                ("Type", type_code),
                ("ZSType", zs_type_code),
            ]);
            let url = endpoint_url(self.transport(upstream).config().base_url(), KPH_PATH, &[])?;
            let root = self.request_form_json(upstream, url, &params, options)?;
            ensure_kph_success(&root, "KPH sector ranking")?;
            let rows = root
                .get("list")
                .and_then(Value::as_array)
                .ok_or_else(|| protocol("KPH sector ranking is missing list"))?;
            last_page_full = rows.len() >= 50;
            for row in rows {
                if items.len() >= limit as usize {
                    break;
                }
                items.push(parse_kph_sector_row(row));
            }
            if !last_page_full {
                break;
            }
            offset += 50;
        }
        let truncated = items.len() >= limit as usize && last_page_full;
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "realtime": realtime,
            "zs_type": zs_type_name,
            "items": items,
            "truncated": truncated,
        }))
    }

    /// Kaipanhong historical sector constituents.
    pub fn kph_sector_stocks(
        &self,
        plate_id: &str,
        date: Option<&str>,
        options: &OperationOptions,
    ) -> Result<Value> {
        let plate_id = plate_id.trim();
        if plate_id.is_empty() {
            return Err(invalid("KPH sector stocks plate_id is required"));
        }
        let date = require_past_date(date, "KPH sector stocks")?;
        let mut items = Vec::new();
        let mut offset = 0usize;
        let mut pages = 0usize;
        let mut last_page_full = false;
        while pages < 5 {
            let params = kph_params(&[
                ("a", "ZhiShuStockList_W8"),
                ("c", "ZhiShuRanking"),
                ("Order", "1"),
                ("st", "1000"),
                ("old", "1"),
                ("Index", &offset.to_string()),
                ("Date", date.as_str()),
                ("Type", "6"),
                ("PlateID", plate_id),
                ("IsZZ", "0"),
                ("IsKZType", "0"),
                ("TSZB", "0"),
                ("TSZB_Type", "0"),
                ("filterType", "0"),
            ]);
            let url = endpoint_url(
                self.transport(Upstream::KphHistory).config().base_url(),
                KPH_PATH,
                &[],
            )?;
            let root = self.request_form_json(Upstream::KphHistory, url, &params, options)?;
            ensure_kph_success(&root, "KPH sector stocks")?;
            let rows = root
                .get("list")
                .and_then(Value::as_array)
                .ok_or_else(|| protocol("KPH sector stocks is missing list"))?;
            pages += 1;
            last_page_full = rows.len() >= 1000;
            items.extend(rows.iter().map(parse_kph_sector_stock_row));
            if !last_page_full {
                break;
            }
            offset += 1000;
        }
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "plate_id": plate_id,
            "items": items,
            "truncated": pages >= 5 && last_page_full,
        }))
    }

    /// Kaipanhong historical limit-up / limit-down / wind-vane pool.
    pub fn kph_limit_history(
        &self,
        date: Option<&str>,
        kind: Option<&str>,
        limit: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        if !(1..=500).contains(&limit) {
            return Err(invalid("KPH limit history limit must be between 1 and 500"));
        }
        let (kind_name, pid_type) = normalize_limit_kind(kind)?;
        let date = require_past_date(date, "KPH limit history")?;
        let mut items = Vec::new();
        let mut offset = 0usize;
        let mut last_page_full = false;
        while items.len() < limit as usize {
            let params = kph_params(&[
                ("a", "HisDaBanList"),
                ("c", "HisHomeDingPan"),
                ("Order", "1"),
                ("st", "50"),
                ("Index", &offset.to_string()),
                ("Is_st", "1"),
                ("PidType", pid_type),
                ("Type", "6"),
                ("FilterMotherboard", "0"),
                ("Filter", "0"),
                ("FilterTIB", "0"),
                ("FilterGem", "0"),
                ("Day", date.as_str()),
            ]);
            let url = endpoint_url(
                self.transport(Upstream::KphHistory).config().base_url(),
                KPH_PATH,
                &[],
            )?;
            let root = self.request_form_json(Upstream::KphHistory, url, &params, options)?;
            ensure_kph_success(&root, "KPH limit history")?;
            let rows = root
                .get("list")
                .and_then(Value::as_array)
                .ok_or_else(|| protocol("KPH limit history is missing list"))?;
            last_page_full = rows.len() >= 50;
            let include_extra = kind_name != "limit_down";
            for row in rows {
                if items.len() >= limit as usize {
                    break;
                }
                items.push(parse_kph_limit_row(row, include_extra));
            }
            if !last_page_full {
                break;
            }
            offset += 50;
        }
        let truncated = items.len() >= limit as usize && last_page_full;
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "kind": kind_name,
            "items": items,
            "truncated": truncated,
        }))
    }

    /// Kaipanhong limit-up ladder.
    pub fn kph_limit_ladder(
        &self,
        date: Option<&str>,
        options: &OperationOptions,
    ) -> Result<Value> {
        let (date, realtime) = kph_date_route(date)?;
        let upstream = if realtime {
            Upstream::KphRealtime
        } else {
            Upstream::KphHistory
        };
        let params = kph_params(&[
            ("a", "GetZhangTingTianTi"),
            ("c", "FuPanLa"),
            ("Date", date.as_str()),
        ]);
        let url = endpoint_url(self.transport(upstream).config().base_url(), KPH_PATH, &[])?;
        let root = self.request_form_json(upstream, url, &params, options)?;
        ensure_kph_success(&root, "KPH limit ladder")?;
        let rows = root
            .get("StockList")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("KPH limit ladder is missing StockList"))?;
        let items = rows.iter().map(parse_kph_ladder_row).collect::<Vec<_>>();
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "realtime": realtime,
            "items": items,
        }))
    }

    /// Kaipanhong market review timeline.
    pub fn kph_market_review(
        &self,
        date: Option<&str>,
        st: u32,
        page: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        if !(1..=100).contains(&st) {
            return Err(invalid("KPH market review st must be between 1 and 100"));
        }
        if !(1..=100).contains(&page) {
            return Err(invalid("KPH market review page must be between 1 and 100"));
        }
        let (date, realtime) = kph_date_route(date)?;
        let upstream = if realtime {
            Upstream::KphRealtime
        } else {
            Upstream::KphHistory
        };
        let offset = (page - 1) * st;
        let params = kph_params(&[
            ("a", "GetPMSL_PMLD"),
            ("c", "FuPanLa"),
            ("st", &st.to_string()),
            ("Index", &offset.to_string()),
            ("Date", date.as_str()),
        ]);
        let url = endpoint_url(self.transport(upstream).config().base_url(), KPH_PATH, &[])?;
        let root = self.request_form_json(upstream, url, &params, options)?;
        ensure_kph_success(&root, "KPH market review")?;
        let rows = root
            .get("List")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("KPH market review is missing List"))?;
        let items = rows
            .iter()
            .filter_map(Value::as_object)
            .map(parse_kph_review_row)
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "realtime": realtime,
            "st": st,
            "page": page,
            "items": items,
        }))
    }

    /// Kaipanhong historical limit-up resumption grouped by sector.
    pub fn kph_limit_resumption(
        &self,
        date: Option<&str>,
        st: u32,
        page: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        if !(1..=100).contains(&st) {
            return Err(invalid("KPH limit resumption st must be between 1 and 100"));
        }
        if !(1..=100).contains(&page) {
            return Err(invalid(
                "KPH limit resumption page must be between 1 and 100",
            ));
        }
        let date = require_past_date(date, "KPH limit resumption")?;
        let offset = (page - 1) * st;
        let params = kph_params(&[
            ("a", "GetPlateInfo_w38"),
            ("c", "HisLimitResumption"),
            ("st", &st.to_string()),
            ("Index", &offset.to_string()),
            ("Date", date.as_str()),
        ]);
        let url = endpoint_url(
            self.transport(Upstream::KphHistory).config().base_url(),
            KPH_PATH,
            &[],
        )?;
        let root = self.request_form_json(Upstream::KphHistory, url, &params, options)?;
        ensure_kph_success(&root, "KPH limit resumption")?;
        let rows = root
            .get("list")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("KPH limit resumption is missing list"))?;
        let items = rows
            .iter()
            .filter_map(Value::as_object)
            .map(parse_kph_resumption_group)
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "kaipanhong",
            "date": date,
            "st": st,
            "page": page,
            "nums": root.get("nums").cloned().unwrap_or_else(|| json!({})),
            "items": items,
        }))
    }

    /// CLS market wind (todayTuyere).
    pub fn cls_wind(&self, options: &OperationOptions) -> Result<Value> {
        let params = signed_params(cls_android_params(), &[])?;
        let url = endpoint_url(self.cls_api.config().base_url(), "/v2/todayTuyere", &params)?;
        let root = self.request_json(Upstream::ClsApi, url, options)?;
        ensure_cls_success(&root, "CLS market wind")?;
        let rows = root
            .get("data")
            .and_then(|data| data.get("today_tuyere"))
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("CLS market wind is missing data.today_tuyere"))?;
        let items = rows
            .iter()
            .filter_map(Value::as_object)
            .map(|item| {
                json!({
                    "plate_code": field_or_null(item, "plate_code"),
                    "plate_name": field_or_null(item, "title"),
                    "catalyst": field_or_null(item, "interpret"),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({ "source": "cls", "items": items }))
    }

    /// CLS market wind stocks for one plate.
    pub fn cls_wind_stocks(&self, plate_code: &str, options: &OperationOptions) -> Result<Value> {
        let plate_code = plate_code.trim();
        if plate_code.is_empty() {
            return Err(invalid("CLS wind stocks plate_code is required"));
        }
        let params = signed_params(
            cls_android_params(),
            &[("plate_code", plate_code.to_owned())],
        )?;
        let url = endpoint_url(
            self.cls.config().base_url(),
            "/v2/quote/a/plate/tuyere/stocks",
            &params,
        )?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS market wind stocks")?;
        let rows = root
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("CLS market wind stocks is missing data"))?;
        let items = rows
            .iter()
            .filter_map(Value::as_object)
            .map(|item| {
                json!({
                    "secu_code": field_or_null(item, "secu_code"),
                    "secu_name": field_or_null(item, "secu_name"),
                    "last_px": field_or_null(item, "last_px"),
                    "change": field_or_null(item, "change"),
                    "continuous": field_or_null(item, "continuous"),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "cls",
            "plate_code": plate_code,
            "items": items,
        }))
    }

    /// CLS market mainline data.
    pub fn cls_mainline(&self, options: &OperationOptions) -> Result<Value> {
        let params = signed_params(cls_android_params(), &[])?;
        let url = endpoint_url(
            self.cls_api.config().base_url(),
            "/v2/dingPan/mainline",
            &params,
        )?;
        let root = self.request_json(Upstream::ClsApi, url, options)?;
        ensure_cls_success(&root, "CLS market mainline")?;
        Ok(json!({
            "source": "cls",
            "data": root.get("data").cloned().unwrap_or_else(|| json!({})),
        }))
    }

    /// Eastmoney intraday stock changes list.
    pub fn em_changes(
        &self,
        change_type: Option<&str>,
        filter_st: bool,
        limit: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        if !(1..=2000).contains(&limit) {
            return Err(invalid(
                "Eastmoney changes limit must be between 1 and 2000",
            ));
        }
        let (change_type, change_type_name) = normalize_change_type(change_type)?;
        let params = vec![
            ("type".to_owned(), change_type.to_owned()),
            (
                "ut".to_owned(),
                "7eea3edcaed734bea9cbfc24409ed989".to_owned(),
            ),
            ("pageindex".to_owned(), "0".to_owned()),
            ("pagesize".to_owned(), "10000".to_owned()),
            ("dpt".to_owned(), "wzchanges".to_owned()),
        ];
        let url = endpoint_url(
            self.eastmoney.config().base_url(),
            "/getAllStockChanges",
            &params,
        )?;
        let root = self.request_json(Upstream::Eastmoney, url, options)?;
        ensure_em_success(&root, "Eastmoney stock changes")?;
        let (items, truncated) = parse_em_changes(
            &root,
            &change_type,
            &change_type_name,
            filter_st,
            limit as usize,
        );
        Ok(json!({
            "source": "eastmoney",
            "change_type": change_type,
            "change_type_name": change_type_name,
            "items": items,
            "truncated": truncated,
        }))
    }

    /// Eastmoney intraday change timeline for one stock.
    pub fn em_change_detail(
        &self,
        code: &str,
        market: &str,
        date: Option<&str>,
        options: &OperationOptions,
    ) -> Result<Value> {
        let code = code.trim();
        let market = market.trim();
        if code.is_empty() || market.is_empty() {
            return Err(invalid(
                "Eastmoney change detail code and market are required",
            ));
        }
        let date = normalize_trade_date(date)?;
        let params = vec![
            (
                "ut".to_owned(),
                "7eea3edcaed734bea9cbfc24409ed989".to_owned(),
            ),
            ("date".to_owned(), date.clone()),
            ("dpt".to_owned(), "wzchanges".to_owned()),
            ("code".to_owned(), code.to_owned()),
            ("market".to_owned(), market.to_owned()),
        ];
        let url = endpoint_url(
            self.eastmoney.config().base_url(),
            "/getStockChanges",
            &params,
        )?;
        let root = self.request_json(Upstream::Eastmoney, url, options)?;
        ensure_em_success(&root, "Eastmoney stock change detail")?;
        let items = parse_em_change_detail(&root);
        Ok(json!({
            "source": "eastmoney",
            "date": date,
            "code": code,
            "market": market,
            "items": items,
        }))
    }

    /// Eastmoney index quotes from the delayed quote list (`push2delay`).
    pub fn em_index_quotes(&self, all: bool, options: &OperationOptions) -> Result<Value> {
        let params = em_index_params();
        let url = endpoint_url(
            self.eastmoney_delay.config().base_url(),
            "/api/qt/clist/get",
            &params,
        )?;
        let root = self.request_json(Upstream::EastmoneyDelay, url, options)?;
        ensure_em_success(&root, "Eastmoney index quotes")?;
        let rows = em_clist_rows(&root);
        let items = rows
            .iter()
            .filter_map(Value::as_object)
            .filter(|item| all || EM_DEFAULT_INDICES.contains(&map_text(item, "f14").as_str()))
            .map(parse_em_index_row)
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "eastmoney",
            "all": all,
            "items": items,
        }))
    }

    /// Eastmoney sector ranking list (industry / concept / industry levels).
    pub fn em_sectors(
        &self,
        sector_type: Option<&str>,
        options: &OperationOptions,
    ) -> Result<Value> {
        let (type_name, fs) = normalize_em_sector_type(sector_type)?;
        let mut items = Vec::new();
        let mut page = 1_u32;
        let mut total: Option<u64> = None;
        let mut truncated = false;
        while page <= 10 {
            let params = em_sector_list_params(
                fs,
                page,
                "f3",
                "f12,f14,f2,f3,f4,f5,f6,f7,f8,f20,f62,f128,f136,f140,f104,f105,f207,f208",
            );
            let url = endpoint_url(
                self.eastmoney_delay.config().base_url(),
                "/api/qt/clist/get",
                &params,
            )?;
            let root = self.request_json(Upstream::EastmoneyDelay, url, options)?;
            ensure_em_success(&root, "Eastmoney sector list")?;
            if total.is_none() {
                total = root
                    .get("data")
                    .and_then(|data| data.get("total"))
                    .and_then(Value::as_u64);
            }
            let rows = em_clist_rows(&root);
            let fetched = rows.len();
            for row in rows {
                if let Some(item) = row.as_object() {
                    items.push(parse_em_sector_row(item));
                }
            }
            let target = total.unwrap_or(u64::MAX);
            if items.len() as u64 >= target || fetched < 200 {
                break;
            }
            if page == 10 {
                truncated = true;
                break;
            }
            page += 1;
        }
        Ok(json!({
            "source": "eastmoney",
            "sector_type": type_name,
            "items": items,
            "truncated": truncated,
        }))
    }

    /// Eastmoney constituents for one sector code.
    pub fn em_sector_stocks(&self, sector_code: &str, options: &OperationOptions) -> Result<Value> {
        let sector_code = sector_code.trim();
        if sector_code.is_empty() {
            return Err(invalid("Eastmoney sector_code is required"));
        }
        let fs = format!("b:{sector_code}+f:!50");
        let mut items = Vec::new();
        let mut page = 1_u32;
        let mut total: Option<u64> = None;
        let mut truncated = false;
        while page <= 10 {
            let params = em_sector_list_params(&fs, page, "f3", "f12,f14");
            let url = endpoint_url(
                self.eastmoney_delay.config().base_url(),
                "/api/qt/clist/get",
                &params,
            )?;
            let root = self.request_json(Upstream::EastmoneyDelay, url, options)?;
            ensure_em_success(&root, "Eastmoney sector stocks")?;
            if total.is_none() {
                total = root
                    .get("data")
                    .and_then(|data| data.get("total"))
                    .and_then(Value::as_u64);
            }
            let rows = em_clist_rows(&root);
            let fetched = rows.len();
            for row in rows {
                if let Some(item) = row.as_object() {
                    items.push(parse_em_sector_stock_row(item));
                }
            }
            let target = total.unwrap_or(u64::MAX);
            if items.len() as u64 >= target || fetched < 200 {
                break;
            }
            if page == 10 {
                truncated = true;
                break;
            }
            page += 1;
        }
        Ok(json!({
            "source": "eastmoney",
            "sector_code": sector_code,
            "items": items,
            "truncated": truncated,
        }))
    }

    /// Eastmoney sector historical fund flow (daily kline series). Uses the
    /// same shared market rate limiter queue as every other public source.
    /// Amount units are not declared by the upstream and stay labelled unknown.
    pub fn em_sector_flow(
        &self,
        sector_code: &str,
        limit: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        let sector_code = normalize_em_sector_code(sector_code)?;
        let limit = limit.clamp(1, 1000).to_string();
        let params = vec![
            ("secid".to_owned(), format!("90.{sector_code}")),
            ("fields1".to_owned(), "f1,f2,f3,f7".to_owned()),
            (
                "fields2".to_owned(),
                "f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61,f62,f63".to_owned(),
            ),
            ("klt".to_owned(), "101".to_owned()),
            ("lmt".to_owned(), limit),
            (
                "ut".to_owned(),
                "b2884a393a59ad64002292a3e90d46a5".to_owned(),
            ),
        ];
        let url = endpoint_url(
            self.eastmoney_push2.config().base_url(),
            "/api/qt/stock/fflow/kline/get",
            &params,
        )?;
        let root = self.request_json(Upstream::EastmoneyPush2, url, options)?;
        ensure_em_success(&root, "Eastmoney sector flow")?;
        let items = em_kline_rows(&root)
            .iter()
            .filter_map(Value::as_str)
            .filter_map(parse_em_sector_flow_kline)
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "eastmoney",
            "sector_code": sector_code,
            "amount_unit": "unknown",
            "ratio_unit": "unknown",
            "items": items,
        }))
    }

    /// Eastmoney sector daily K-line series. Shares the market rate limiter.
    pub fn em_sector_kline(
        &self,
        sector_code: &str,
        limit: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        let sector_code = normalize_em_sector_code(sector_code)?;
        let limit = limit.clamp(1, 1000).to_string();
        let params = vec![
            ("secid".to_owned(), format!("90.{sector_code}")),
            ("fields1".to_owned(), "f1,f2,f3,f4,f5,f6".to_owned()),
            (
                "fields2".to_owned(),
                "f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61".to_owned(),
            ),
            ("klt".to_owned(), "101".to_owned()),
            ("fqt".to_owned(), "1".to_owned()),
            ("end".to_owned(), "20500101".to_owned()),
            ("lmt".to_owned(), limit),
            (
                "ut".to_owned(),
                "fa5fd1943c7b386f172d6893dbfba10b".to_owned(),
            ),
        ];
        let url = endpoint_url(
            self.eastmoney_his.config().base_url(),
            "/api/qt/stock/kline/get",
            &params,
        )?;
        let root = self.request_json(Upstream::EastmoneyHis, url, options)?;
        ensure_em_success(&root, "Eastmoney sector kline")?;
        let items = em_kline_rows(&root)
            .iter()
            .filter_map(Value::as_str)
            .filter_map(parse_em_sector_kline)
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "eastmoney",
            "sector_code": sector_code,
            "items": items,
        }))
    }

    /// Eastmoney stock-to-sector membership lookup.
    pub fn em_stock_belongs(&self, stock_codes: &str, options: &OperationOptions) -> Result<Value> {
        let secids = build_em_secids(stock_codes)?;
        let params = vec![
            ("fields".to_owned(), "f12,f14,f100".to_owned()),
            ("invt".to_owned(), "2".to_owned()),
            (
                "ut".to_owned(),
                "fa5fd1943c7b386f172d6893dbfba10b".to_owned(),
            ),
            ("wbp2u".to_owned(), "|0|0|0|web".to_owned()),
            ("secids".to_owned(), secids),
        ];
        let url = endpoint_url(
            self.eastmoney_delay.config().base_url(),
            "/api/qt/ulist.np/get",
            &params,
        )?;
        let root = self.request_json(Upstream::EastmoneyDelay, url, options)?;
        ensure_em_success(&root, "Eastmoney stock belongs")?;
        let items = em_ulist_rows(&root)
            .iter()
            .filter_map(Value::as_object)
            .map(parse_em_belong_row)
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "eastmoney",
            "items": items,
        }))
    }

    /// CLS industry plate list (`x-quote.cls.cn`).
    pub fn cls_sector_industry(&self, options: &OperationOptions) -> Result<Value> {
        let params = vec![
            ("app".to_owned(), "CailianpressWeb".to_owned()),
            ("os".to_owned(), "web".to_owned()),
            ("page".to_owned(), "5".to_owned()),
            ("rever".to_owned(), "1".to_owned()),
            ("sv".to_owned(), CLS_WEB_SV.to_owned()),
            ("type".to_owned(), "industry".to_owned()),
            ("way".to_owned(), "change".to_owned()),
            (
                "sign".to_owned(),
                "ef1ec7886be706a0b722d7e7bf3c0054".to_owned(),
            ),
        ];
        let url = endpoint_url(
            self.cls.config().base_url(),
            "/web_quote/plate/plate_list",
            &params,
        )?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS industry plates")?;
        let rows = root
            .get("data")
            .and_then(|data| data.get("plate_data"))
            .and_then(Value::as_array)
            .ok_or_else(|| protocol("CLS industry plates is missing data.plate_data"))?;
        let items = rows
            .iter()
            .filter_map(Value::as_object)
            .map(parse_cls_plate_row)
            .collect::<Vec<_>>();
        Ok(json!({ "source": "cls", "items": items }))
    }

    /// CLS stock K-line (daily / weekly / monthly / yearly).
    pub fn cls_stock_kline(
        &self,
        stock_code: &str,
        kline_type: Option<&str>,
        limit: u32,
        offset: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        if !(1..=500).contains(&limit) {
            return Err(invalid("CLS kline limit must be between 1 and 500"));
        }
        if offset > 100_000 {
            return Err(invalid("CLS kline offset must be between 0 and 100000"));
        }
        let secu_code = normalize_cls_secu_code(stock_code)?;
        let (type_name, type_code) = normalize_cls_kline_type(kline_type)?;
        let params = vec![
            ("app".to_owned(), "CailianpressWeb".to_owned()),
            ("os".to_owned(), "web".to_owned()),
            ("sv".to_owned(), CLS_WEB_SV.to_owned()),
            ("secu_code".to_owned(), secu_code.clone()),
            ("type".to_owned(), type_code.to_owned()),
            ("limit".to_owned(), limit.to_string()),
            ("offset".to_owned(), offset.to_string()),
            (
                "sign".to_owned(),
                "d2656d0d3fdc1d489f6f316ea820cc17".to_owned(),
            ),
        ];
        let url = endpoint_url(self.cls.config().base_url(), "/quote/stock/kline", &params)?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS stock kline")?;
        let rows = match root.get("data") {
            Some(Value::Array(rows)) => rows.clone(),
            Some(Value::Null) | None => Vec::new(),
            _ => return Err(protocol("CLS stock kline data is not an array")),
        };
        let items = rows
            .iter()
            .map(|row| {
                parse_raw_fields(
                    row,
                    &[
                        "date",
                        "open",
                        "close",
                        "high",
                        "low",
                        "volume",
                        "amount",
                        "change",
                        "change_rate",
                    ],
                )
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "cls",
            "stock_code": secu_code,
            "kline_type": type_name,
            "limit": limit,
            "offset": offset,
            "items": items,
        }))
    }

    /// CLS intraday stock timeline.
    pub fn cls_stock_timeline(
        &self,
        stock_code: &str,
        options: &OperationOptions,
    ) -> Result<Value> {
        let secu_code = normalize_cls_secu_code(stock_code)?;
        let params = vec![
            ("app".to_owned(), "CailianpressWeb".to_owned()),
            ("os".to_owned(), "web".to_owned()),
            ("sv".to_owned(), CLS_WEB_SV.to_owned()),
            ("secu_code".to_owned(), secu_code.clone()),
            (
                "fields".to_owned(),
                "date,minute,last_px,business_balance,business_amount,open_px,preclose_px,av_px"
                    .to_owned(),
            ),
            (
                "sign".to_owned(),
                "afad7ec0475a1b9854313502389f3346".to_owned(),
            ),
        ];
        let url = endpoint_url(self.cls.config().base_url(), "/quote/stock/tline", &params)?;
        let root = self.request_json(Upstream::Cls, url, options)?;
        ensure_cls_success(&root, "CLS stock timeline")?;
        let rows = root
            .get("data")
            .and_then(|data| data.get("line"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let items = rows
            .iter()
            .map(|row| {
                parse_raw_fields(
                    row,
                    &[
                        "date",
                        "minute",
                        "last_px",
                        "business_balance",
                        "business_amount",
                        "open_px",
                        "preclose_px",
                        "av_px",
                    ],
                )
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "source": "cls",
            "stock_code": secu_code,
            "items": items,
        }))
    }

    /// Wencai natural-language stock selection. This performs two upstream
    /// requests (cookie service + Wencai page) and is deliberately manual and
    /// rate-limited like every other market source.
    pub fn wencai_query(
        &self,
        query: &str,
        page: u32,
        perpage: u32,
        options: &OperationOptions,
    ) -> Result<Value> {
        let query = query.trim();
        if query.is_empty() {
            return Err(invalid("Wencai query is required"));
        }
        if query.chars().count() > 200 {
            return Err(invalid("Wencai query must be at most 200 characters"));
        }
        if !(1..=100).contains(&page) {
            return Err(invalid("Wencai page must be between 1 and 100"));
        }
        if !(1..=100).contains(&perpage) {
            return Err(invalid("Wencai perpage must be between 1 and 100"));
        }
        let cookie_url = endpoint_url(self.levizhang.config().base_url(), "/getCookie", &[])?;
        let cookie_root = self.request_json(Upstream::Levizhang, cookie_url, options)?;
        let code = text_field(&cookie_root, "code");
        if code != "000000" {
            return Err(api_error(format!(
                "Wencai cookie service returned code {code}: {}",
                text_field(&cookie_root, "message")
            )));
        }
        let cookie = text_field(&cookie_root, "data");
        if cookie.trim().is_empty() {
            return Err(protocol("Wencai cookie service is missing data"));
        }
        let headers = vec![
            Header::new("Accept", "application/json, text/plain, */*")?,
            Header::new(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/101.0.4951.64 Safari/537.36",
            )?,
            Header::new(
                "Referer",
                "https://www.iwencai.com/stockpick/search?typed=1&preParams=&ts=1&f=3&qs=result_rewrite&selfsectsn=&querytype=stock&searchfilter=&tid=stockpick&w=macd&queryarea=",
            )?,
            Header::new("X-Requested-With", "XMLHttpRequest")?,
            Header::new("Cookie", format!("v={cookie}"))?,
            Header::new("hexin-v", cookie)?,
        ];
        let wencai = self
            .wencai_builder
            .clone()
            .with_base_url(self.wencai_base_url.clone())
            .with_headers(headers)
            .build()?;
        let params = vec![
            ("typed".to_owned(), "1".to_owned()),
            ("ts".to_owned(), "1".to_owned()),
            ("f".to_owned(), "3".to_owned()),
            ("qs".to_owned(), "result_rewrite".to_owned()),
            ("querytype".to_owned(), "stock".to_owned()),
            ("tid".to_owned(), "stockpick".to_owned()),
            ("page".to_owned(), page.to_string()),
            ("perpage".to_owned(), perpage.to_string()),
            ("w".to_owned(), query.to_owned()),
        ];
        let url = endpoint_url(wencai.config().base_url(), "/stockpick/load-data", &params)?;
        let outcome = self.request_json_client("wencai", url.path(), &wencai, |client| {
            client.get_bytes(url.clone(), options)
        });
        let _ = wencai.close();
        let root = outcome?;
        let success = root
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !success {
            return Err(api_error(format!(
                "Wencai returned failure: {}",
                text_field(&root, "message")
            )));
        }
        let (title, items) =
            parse_wencai_result(root.get("data").and_then(|data| data.get("result")));
        Ok(json!({
            "source": "wencai",
            "query": query,
            "page": page,
            "perpage": perpage,
            "title": title,
            "items": items,
        }))
    }

    pub fn diagnostics(&self) -> Result<MarketDiagnostics> {
        let state = self.state_lock()?;
        let now = Instant::now();
        let global_cooldown_remaining_ms = state
            .cooldown_until
            .map(|until| until.saturating_duration_since(now))
            .map(|remaining| remaining.as_millis().min(u128::from(u64::MAX)) as u64)
            .unwrap_or(0);
        let mut upstream_cooldowns: Vec<UpstreamCooldown> = state
            .upstream_cooldowns
            .iter()
            .filter_map(|(upstream, until)| {
                let remaining = until.saturating_duration_since(now);
                (!remaining.is_zero()).then(|| UpstreamCooldown {
                    upstream: (*upstream).to_owned(),
                    remaining_ms: remaining.as_millis().min(u128::from(u64::MAX)) as u64,
                })
            })
            .collect();
        upstream_cooldowns.sort_by(|left, right| {
            right
                .remaining_ms
                .cmp(&left.remaining_ms)
                .then_with(|| left.upstream.cmp(&right.upstream))
        });
        let cooldown_remaining_ms = global_cooldown_remaining_ms.max(
            upstream_cooldowns
                .first()
                .map_or(0, |item| item.remaining_ms),
        );
        Ok(MarketDiagnostics {
            min_interval_ms: u64::try_from(self.policy.min_interval.as_millis())
                .unwrap_or(u64::MAX),
            jitter_percent: self.policy.jitter_percent,
            max_retries: self.policy.max_retries,
            retry_base_delay_ms: u64::try_from(self.policy.retry_base_delay.as_millis())
                .unwrap_or(u64::MAX),
            cooldown_ms: u64::try_from(self.policy.cooldown.as_millis()).unwrap_or(u64::MAX),
            completed_requests: state.completed_requests,
            retries: state.retries,
            consecutive_failures: state.consecutive_failures,
            cooldown_remaining_ms,
            global_cooldown_remaining_ms,
            upstream_cooldowns,
            last_success_at: state.last_success_at,
            last_error_at: state.last_error_at,
            last_error: state.last_error.clone(),
        })
    }

    pub fn transport_diagnostics(&self) -> Result<F10Diagnostics> {
        self.cls.diagnostics()
    }

    /// Whether the configured outbound pacer was installed on the transports.
    pub fn has_request_pacer(&self) -> bool {
        self.eastmoney.config().has_request_pacer()
    }

    pub fn close(&self) -> Result<()> {
        let cls = self.cls.close();
        let cls_api = self.cls_api.close();
        let eastmoney = self.eastmoney.close();
        let eastmoney_delay = self.eastmoney_delay.close();
        let eastmoney_push2 = self.eastmoney_push2.close();
        let eastmoney_his = self.eastmoney_his.close();
        let ths = self.ths.close();
        let kph_realtime = self.kph_realtime.close();
        let kph_history = self.kph_history.close();
        let levizhang = self.levizhang.close();
        cls.and(cls_api)
            .and(eastmoney)
            .and(eastmoney_delay)
            .and(eastmoney_push2)
            .and(eastmoney_his)
            .and(ths)
            .and(kph_realtime)
            .and(kph_history)
            .and(levizhang)
    }

    fn request_json(
        &self,
        upstream: Upstream,
        url: Url,
        options: &OperationOptions,
    ) -> Result<Value> {
        self.request_json_with(upstream, &url, |client| {
            client.get_bytes(url.clone(), options)
        })
    }

    fn request_form_json(
        &self,
        upstream: Upstream,
        url: Url,
        params: &[(String, String)],
        options: &OperationOptions,
    ) -> Result<Value> {
        let body = form_body(params);
        self.request_json_with(upstream, &url, |client| {
            client.post_bytes(url.clone(), body.clone(), options)
        })
    }

    fn request_json_with<F>(&self, upstream: Upstream, url: &Url, call: F) -> Result<Value>
    where
        F: FnMut(&F10Client) -> Result<Vec<u8>>,
    {
        self.request_json_client(upstream.name(), url.path(), self.transport(upstream), call)
    }

    fn request_json_client<F>(
        &self,
        upstream: &'static str,
        request_path: &str,
        client: &F10Client,
        mut call: F,
    ) -> Result<Value>
    where
        F: FnMut(&F10Client) -> Result<Vec<u8>>,
    {
        for attempt in 0..=self.policy.max_retries {
            if let Some(remaining) = self.cooldown_remaining(upstream)? {
                return Err(cooldown_error(remaining)
                    .with_context("upstream", upstream)
                    .with_context("request_path", request_path));
            }
            self.rate_limit.wait()?;
            let outcome = call(client).and_then(|bytes| parse_json(&bytes));
            match outcome {
                Ok(value) => {
                    self.record_success(upstream)?;
                    return Ok(value);
                }
                Err(error) => {
                    let error = error
                        .with_context("upstream", upstream)
                        .with_context("request_path", request_path);
                    let status = http_status(&error);
                    if status == Some(429) {
                        let delay = retry_after(&error)
                            .unwrap_or(Duration::from_secs(60))
                            .clamp(Duration::from_secs(1), Duration::from_secs(3600));
                        self.record_failure(&error)?;
                        self.start_cooldown(delay)?;
                        return Err(with_cooldown_context(error, delay));
                    }
                    if is_permanent_failure(&error) {
                        self.record_failure(&error)?;
                        self.start_cooldown(self.policy.cooldown)?;
                        return Err(with_cooldown_context(error, self.policy.cooldown));
                    }
                    let retryable = is_retryable_failure(&error);
                    if !retryable {
                        self.record_failure(&error)?;
                        return Err(error);
                    }
                    self.record_failure(&error)?;
                    if attempt == self.policy.max_retries {
                        let cooldown = transient_cooldown(self.policy.cooldown);
                        self.start_upstream_cooldown(upstream, cooldown)?;
                        return Err(with_cooldown_context(error, cooldown));
                    }
                    self.record_retry()?;
                    let delay =
                        retry_delay(self.policy.retry_base_delay, attempt, retry_after(&error));
                    if !delay.is_zero() {
                        std::thread::sleep(delay);
                    }
                }
            }
        }
        Err(Error::new(
            ErrorKind::Internal,
            "market retry loop exited unexpectedly",
        ))
    }

    fn transport(&self, upstream: Upstream) -> &F10Client {
        match upstream {
            Upstream::Cls => &self.cls,
            Upstream::ClsApi => &self.cls_api,
            Upstream::Eastmoney => &self.eastmoney,
            Upstream::EastmoneyDelay => &self.eastmoney_delay,
            Upstream::EastmoneyPush2 => &self.eastmoney_push2,
            Upstream::EastmoneyHis => &self.eastmoney_his,
            Upstream::Ths => &self.ths,
            Upstream::KphRealtime => &self.kph_realtime,
            Upstream::KphHistory => &self.kph_history,
            Upstream::Levizhang => &self.levizhang,
        }
    }

    fn state_lock(&self) -> Result<std::sync::MutexGuard<'_, MarketState>> {
        self.state
            .lock()
            .map_err(|_| Error::new(ErrorKind::Internal, "market diagnostics lock is poisoned"))
    }

    fn cooldown_remaining(&self, upstream: &str) -> Result<Option<Duration>> {
        let mut state = self.state_lock()?;
        let now = Instant::now();
        if state.cooldown_until.is_some_and(|until| until <= now) {
            state.cooldown_until = None;
        }
        if state
            .upstream_cooldowns
            .get(upstream)
            .is_some_and(|until| *until <= now)
        {
            state.upstream_cooldowns.remove(upstream);
        }
        let global = state
            .cooldown_until
            .map(|until| until.saturating_duration_since(now));
        let upstream_until = state
            .upstream_cooldowns
            .get(upstream)
            .map(|until| until.saturating_duration_since(now));
        Ok(global.into_iter().chain(upstream_until).max())
    }

    fn start_cooldown(&self, duration: Duration) -> Result<()> {
        let until = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| invalid("market cooldown duration overflows the monotonic clock"))?;
        let mut state = self.state_lock()?;
        state.cooldown_until = Some(until);
        Ok(())
    }

    fn start_upstream_cooldown(&self, upstream: &'static str, duration: Duration) -> Result<()> {
        let until = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| invalid("market cooldown duration overflows the monotonic clock"))?;
        let mut state = self.state_lock()?;
        state.upstream_cooldowns.insert(upstream, until);
        Ok(())
    }

    fn record_success(&self, upstream: &'static str) -> Result<()> {
        let mut state = self.state_lock()?;
        state.completed_requests = state.completed_requests.checked_add(1).ok_or_else(|| {
            Error::new(ErrorKind::LimitExceeded, "market request counter overflow")
        })?;
        state.consecutive_failures = 0;
        state.cooldown_until = None;
        state.upstream_cooldowns.remove(upstream);
        state.last_success_at = unix_now();
        state.last_error_at = None;
        state.last_error = None;
        Ok(())
    }

    fn record_retry(&self) -> Result<()> {
        let mut state = self.state_lock()?;
        state.retries = state
            .retries
            .checked_add(1)
            .ok_or_else(|| Error::new(ErrorKind::LimitExceeded, "market retry counter overflow"))?;
        Ok(())
    }

    fn record_failure(&self, error: &Error) -> Result<()> {
        let mut state = self.state_lock()?;
        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
        state.last_error_at = unix_now();
        state.last_error = Some(describe_error(error));
        Ok(())
    }
}

/// Configuration assembly only. `build` does not resolve DNS or open sockets.
#[derive(Clone, Debug)]
pub struct MarketClientBuilder {
    cls_base_url: String,
    cls_api_base_url: String,
    eastmoney_base_url: String,
    eastmoney_delay_base_url: String,
    eastmoney_push2_base_url: String,
    eastmoney_his_base_url: String,
    ths_base_url: String,
    kph_realtime_base_url: String,
    kph_history_base_url: String,
    levizhang_base_url: String,
    wencai_base_url: String,
    min_interval: Duration,
    jitter_percent: u8,
    max_retries: u32,
    retry_base_delay: Duration,
    cooldown: Duration,
    f10: F10ClientBuilder,
}

impl Default for MarketClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MarketClientBuilder {
    pub fn new() -> Self {
        Self {
            cls_base_url: CLS_QUOTE_BASE_URL.to_owned(),
            cls_api_base_url: CLS_API_BASE_URL.to_owned(),
            eastmoney_base_url: EASTMONEY_PUSH2EX_BASE_URL.to_owned(),
            eastmoney_delay_base_url: EASTMONEY_PUSH2DELAY_BASE_URL.to_owned(),
            eastmoney_push2_base_url: EASTMONEY_PUSH2_BASE_URL.to_owned(),
            eastmoney_his_base_url: EASTMONEY_PUSH2HIS_BASE_URL.to_owned(),
            ths_base_url: THS_HOT_BASE_URL.to_owned(),
            kph_realtime_base_url: KPH_REALTIME_BASE_URL.to_owned(),
            kph_history_base_url: KPH_HISTORY_BASE_URL.to_owned(),
            levizhang_base_url: LEVIZHANG_BASE_URL.to_owned(),
            wencai_base_url: WENCAI_BASE_URL.to_owned(),
            min_interval: Duration::from_millis(1_200),
            jitter_percent: 15,
            max_retries: 2,
            retry_base_delay: Duration::from_secs(2),
            cooldown: Duration::from_secs(900),
            f10: F10ClientBuilder::new().with_max_redirects(2),
        }
    }

    pub fn with_cls_base_url(mut self, value: impl Into<String>) -> Self {
        self.cls_base_url = value.into();
        self
    }

    pub fn with_cls_api_base_url(mut self, value: impl Into<String>) -> Self {
        self.cls_api_base_url = value.into();
        self
    }

    pub fn with_eastmoney_base_url(mut self, value: impl Into<String>) -> Self {
        self.eastmoney_base_url = value.into();
        self
    }

    pub fn with_eastmoney_delay_base_url(mut self, value: impl Into<String>) -> Self {
        self.eastmoney_delay_base_url = value.into();
        self
    }

    pub fn with_eastmoney_push2_base_url(mut self, value: impl Into<String>) -> Self {
        self.eastmoney_push2_base_url = value.into();
        self
    }

    pub fn with_eastmoney_his_base_url(mut self, value: impl Into<String>) -> Self {
        self.eastmoney_his_base_url = value.into();
        self
    }

    /// Installs the same outbound pacer on every underlying F10 transport.
    /// Callers sharing one pacer across normal and sector clients keep a single
    /// global queue; pagination and redirects still acquire one permit each.
    pub fn with_request_pacer(mut self, value: crate::pacing::SharedPacer) -> Self {
        self.f10 = self.f10.with_request_pacer(value);
        self
    }

    pub fn with_ths_base_url(mut self, value: impl Into<String>) -> Self {
        self.ths_base_url = value.into();
        self
    }

    pub fn with_kph_realtime_base_url(mut self, value: impl Into<String>) -> Self {
        self.kph_realtime_base_url = value.into();
        self
    }

    pub fn with_kph_history_base_url(mut self, value: impl Into<String>) -> Self {
        self.kph_history_base_url = value.into();
        self
    }

    pub fn with_levizhang_base_url(mut self, value: impl Into<String>) -> Self {
        self.levizhang_base_url = value.into();
        self
    }

    pub fn with_wencai_base_url(mut self, value: impl Into<String>) -> Self {
        self.wencai_base_url = value.into();
        self
    }

    pub fn with_min_interval(mut self, value: Duration) -> Self {
        self.min_interval = value;
        self
    }

    pub fn with_jitter_percent(mut self, value: u8) -> Self {
        self.jitter_percent = value;
        self
    }

    pub fn with_max_retries(mut self, value: u32) -> Self {
        self.max_retries = value;
        self
    }

    pub fn with_retry_base_delay(mut self, value: Duration) -> Self {
        self.retry_base_delay = value;
        self
    }

    pub fn with_cooldown(mut self, value: Duration) -> Self {
        self.cooldown = value;
        self
    }

    pub fn with_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_timeout(value);
        self
    }

    pub fn with_tls(mut self, value: TlsPolicy) -> Self {
        self.f10 = self.f10.with_tls(value);
        self
    }

    pub fn with_resolver(mut self, value: ResolverPolicy) -> Self {
        self.f10 = self.f10.with_resolver(value);
        self
    }

    pub fn with_proxy(mut self, value: Option<ProxyUrl>) -> Self {
        self.f10 = self.f10.with_proxy(value);
        self
    }

    pub fn with_prefer_ipv4(mut self, value: bool) -> Self {
        self.f10 = self.f10.with_prefer_ipv4(value);
        self
    }

    pub fn with_max_redirects(mut self, value: u8) -> Self {
        self.f10 = self.f10.with_max_redirects(value);
        self
    }

    pub fn build(self) -> Result<MarketClient> {
        if self.min_interval.is_zero() || Instant::now().checked_add(self.min_interval).is_none() {
            return Err(invalid(
                "market request interval must be positive and fit the monotonic clock",
            ));
        }
        if self.jitter_percent > 50 {
            return Err(invalid("market jitter_percent must be between 0 and 50"));
        }
        if self.max_retries > 5 {
            return Err(invalid("market max_retries must be between 0 and 5"));
        }
        if self.retry_base_delay.is_zero()
            || Instant::now().checked_add(self.retry_base_delay).is_none()
        {
            return Err(invalid(
                "market retry delay must be positive and fit the monotonic clock",
            ));
        }
        if self.cooldown.is_zero() || Instant::now().checked_add(self.cooldown).is_none() {
            return Err(invalid(
                "market cooldown must be positive and fit the monotonic clock",
            ));
        }
        let policy = MarketPolicy {
            min_interval: self.min_interval,
            jitter_percent: self.jitter_percent,
            max_retries: self.max_retries,
            retry_base_delay: self.retry_base_delay,
            cooldown: self.cooldown,
        };
        let rate_limit = Arc::new(RateLimiter::new(self.min_interval, self.jitter_percent));
        let wencai_builder = self.f10.clone();
        let wencai_base_url = self.wencai_base_url.clone();
        let cls = self
            .f10
            .clone()
            .with_base_url(self.cls_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new("User-Agent", "okhttp/4.9.0")?,
                Header::new("Cls-Uuid", "3728ab7e99d850a0")?,
                Header::new("Referer", "https://www.cls.cn/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let cls_api = self
            .f10
            .clone()
            .with_base_url(self.cls_api_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new("User-Agent", "okhttp/4.9.0")?,
                Header::new("Cls-Uuid", "3728ab7e99d850a0")?,
                Header::new("Referer", "https://www.cls.cn/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let eastmoney = self
            .f10
            .clone()
            .with_base_url(self.eastmoney_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                )?,
                Header::new("Referer", "https://quote.eastmoney.com/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let eastmoney_delay = self
            .f10
            .clone()
            .with_base_url(self.eastmoney_delay_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                )?,
                Header::new("Referer", "https://quote.eastmoney.com/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let eastmoney_push2 = self
            .f10
            .clone()
            .with_base_url(self.eastmoney_push2_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                )?,
                Header::new("Referer", "https://quote.eastmoney.com/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let eastmoney_his = self
            .f10
            .clone()
            .with_base_url(self.eastmoney_his_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                )?,
                Header::new("Referer", "https://quote.eastmoney.com/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let ths = self
            .f10
            .clone()
            .with_base_url(self.ths_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                )?,
                Header::new("Referer", "https://www.10jqka.com.cn/")?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        let kph_realtime = self
            .f10
            .clone()
            .with_base_url(self.kph_realtime_base_url)
            .with_headers(vec![
                Header::new(
                    "Content-Type",
                    "application/x-www-form-urlencoded; charset=UTF-8",
                )?,
                Header::new(
                    "User-Agent",
                    "Dalvik/2.1.0 (Linux; U; Android 12; 2206123SC Build/c069a49.2)",
                )?,
                Header::new("Accept-Encoding", "gzip")?,
            ])
            .build()?;
        let kph_history = self
            .f10
            .clone()
            .with_base_url(self.kph_history_base_url)
            .with_headers(vec![
                Header::new(
                    "Content-Type",
                    "application/x-www-form-urlencoded; charset=UTF-8",
                )?,
                Header::new(
                    "User-Agent",
                    "Dalvik/2.1.0 (Linux; U; Android 12; 2206123SC Build/c069a49.2)",
                )?,
                Header::new("Accept-Encoding", "gzip")?,
            ])
            .build()?;
        let levizhang = self
            .f10
            .clone()
            .with_base_url(self.levizhang_base_url)
            .with_headers(vec![
                Header::new("Accept", "application/json, text/plain, */*")?,
                Header::new(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
                )?,
                Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            ])
            .build()?;
        Ok(MarketClient {
            cls,
            cls_api,
            eastmoney,
            eastmoney_delay,
            eastmoney_push2,
            eastmoney_his,
            ths,
            kph_realtime,
            kph_history,
            levizhang,
            wencai_builder,
            wencai_base_url,
            policy,
            rate_limit,
            state: Arc::new(Mutex::new(MarketState::default())),
        })
    }
}

fn cls_android_params() -> Vec<(&'static str, String)> {
    vec![
        ("app", "cailianpress".to_owned()),
        ("sv", CLS_ANDROID_SV.to_owned()),
        ("os", "android".to_owned()),
        ("mb", "Xiaomi-2206123SC".to_owned()),
        ("ov", "32".to_owned()),
        ("channel", "8".to_owned()),
        ("motif", "0".to_owned()),
        ("net", String::new()),
        ("province_code", "3205".to_owned()),
        ("token", String::new()),
        ("uid", String::new()),
    ]
}

fn signed_params(
    base: Vec<(&'static str, String)>,
    extra: &[(&'static str, String)],
) -> Result<Vec<(String, String)>> {
    let mut pairs: Vec<(String, String)> = base
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    for (key, value) in extra {
        pairs.push(((*key).to_owned(), value.clone()));
    }
    let sign = sign_params(&pairs);
    pairs.push(("sign".to_owned(), sign));
    Ok(pairs)
}

fn em_pool_params(sort: &str, date: &str) -> Vec<(String, String)> {
    vec![
        (
            "ut".to_owned(),
            "7eea3edcaed734bea9cbfc24409ed989".to_owned(),
        ),
        ("dpt".to_owned(), "wz.ztzt".to_owned()),
        ("Pageindex".to_owned(), "0".to_owned()),
        ("pagesize".to_owned(), "3000".to_owned()),
        ("sort".to_owned(), sort.to_owned()),
        ("date".to_owned(), date.to_owned()),
    ]
}

fn endpoint_url(base: &str, path: &str, params: &[(String, String)]) -> Result<Url> {
    let mut url =
        Url::parse(base).map_err(|error| invalid("invalid market base URL").with_source(error))?;
    let mut base_path = url.path().trim_end_matches('/').to_owned();
    base_path.push_str(path);
    url.set_path(&base_path);
    if params.is_empty() {
        url.set_query(None);
    } else {
        let query = {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            for (key, value) in params {
                serializer.append_pair(key, value);
            }
            serializer.finish()
        };
        url.set_query(Some(&query));
    }
    Ok(url)
}

fn form_body(params: &[(String, String)]) -> Vec<u8> {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in params {
        serializer.append_pair(key, value);
    }
    serializer.finish().into_bytes()
}

fn kph_params(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut params = vec![
        ("PhoneOSNew".to_owned(), "1".to_owned()),
        ("DeviceID".to_owned(), KPH_DEVICE_ID.to_owned()),
        ("VerSion".to_owned(), "6.0.6".to_owned()),
        ("Token".to_owned(), "0".to_owned()),
        ("UserID".to_owned(), "0".to_owned()),
        ("Red".to_owned(), "1".to_owned()),
        ("apiv".to_owned(), "w45".to_owned()),
    ];
    for (key, value) in extra {
        params.push(((*key).to_owned(), (*value).to_owned()));
    }
    params
}

fn shanghai_today() -> Result<NaiveDate> {
    let offset =
        FixedOffset::east_opt(8 * 3600).ok_or_else(|| invalid("cannot build Shanghai timezone"))?;
    Ok(Utc::now().with_timezone(&offset).date_naive())
}

fn parse_market_date(raw: &str) -> Result<NaiveDate> {
    let normalized = raw.trim().replace('-', "");
    if normalized.len() != 8 || !normalized.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid("date must be YYYYMMDD or YYYY-MM-DD"));
    }
    NaiveDate::parse_from_str(&normalized, "%Y%m%d")
        .map_err(|_| invalid("date is not a valid calendar date"))
}

fn kph_date_route(date: Option<&str>) -> Result<(String, bool)> {
    let today = shanghai_today()?;
    let parsed = match date.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => parse_market_date(raw)?,
        None => today,
    };
    if parsed > today {
        return Err(invalid("date cannot be in the future"));
    }
    Ok((parsed.format("%Y-%m-%d").to_string(), parsed == today))
}

fn require_past_date(date: Option<&str>, label: &str) -> Result<String> {
    let today = shanghai_today()?;
    let raw = date
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid(format!("{label} requires a date")))?;
    let parsed = parse_market_date(raw)?;
    if parsed >= today {
        return Err(invalid(format!(
            "{label} date must be before today (Shanghai)"
        )));
    }
    Ok(parsed.format("%Y-%m-%d").to_string())
}

fn normalize_zs_type(value: Option<&str>) -> Result<(&'static str, &'static str, &'static str)> {
    match value
        .unwrap_or("industry")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "industry" | "4" => Ok(("industry", "4", "2")),
        "region" | "6" => Ok(("region", "6", "2")),
        "selected" | "7" => Ok(("selected", "7", "1")),
        _ => Err(invalid("zs_type must be industry, region or selected")),
    }
}

fn normalize_limit_kind(value: Option<&str>) -> Result<(&'static str, &'static str)> {
    match value
        .unwrap_or("limit_up")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "limit_up" | "up" | "zt" => Ok(("limit_up", "4")),
        "limit_down" | "down" | "dt" => Ok(("limit_down", "3")),
        "wind_vane" | "wind" | "fb" => Ok(("wind_vane", "6")),
        _ => Err(invalid("kind must be limit_up, limit_down or wind_vane")),
    }
}

fn is_known_change_type(code: &str) -> bool {
    matches!(
        code,
        "8201"
            | "8202"
            | "8203"
            | "8204"
            | "8193"
            | "8194"
            | "8205"
            | "8206"
            | "8207"
            | "8208"
            | "64"
            | "128"
            | "8209"
            | "8210"
            | "8211"
            | "8212"
            | "8213"
            | "8214"
            | "8215"
            | "8216"
            | "8217"
            | "8218"
    )
}

fn change_type_name_for(code: &str) -> String {
    match code {
        "8201" => "火箭发射",
        "8202" => "快速反弹",
        "8203" => "加速下跌",
        "8204" => "高台跳水",
        "8193" => "大笔买入",
        "8194" => "大笔卖出",
        "8205" => "封涨停板",
        "8206" => "封跌停板",
        "8207" => "打开跌停板",
        "8208" => "打开涨停板",
        "64" => "有大买盘",
        "128" => "有大卖盘",
        "8209" => "竞价上涨",
        "8210" => "竞价下跌",
        "8211" => "高开5日线",
        "8212" => "低开5日线",
        "8213" => "向上缺口",
        "8214" => "向下缺口",
        "8215" => "60日新高",
        "8216" => "60日新低",
        "8217" => "60日大幅上涨",
        "8218" => "60日大幅下跌",
        other => return other.to_owned(),
    }
    .to_owned()
}

fn normalize_change_type(value: Option<&str>) -> Result<(String, String)> {
    let code = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("8201");
    if !is_known_change_type(code) {
        return Err(invalid("unknown Eastmoney change_type"));
    }
    Ok((code.to_owned(), change_type_name_for(code)))
}

fn normalize_change_time(value: Option<&Value>) -> Value {
    let text = value.map(value_text).unwrap_or_default();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Value::Null
    } else if trimmed.len() == 5 && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        json!(format!("0{trimmed}"))
    } else {
        json!(trimmed)
    }
}

fn map_text(item: &Map<String, Value>, key: &str) -> String {
    item.get(key).map(value_text).unwrap_or_default()
}

fn array_at(row: &Value, index: usize) -> Value {
    row.as_array()
        .and_then(|items| items.get(index))
        .cloned()
        .unwrap_or(Value::Null)
}

fn em_index_params() -> Vec<(String, String)> {
    vec![
        ("np".to_owned(), "1".to_owned()),
        ("fltt".to_owned(), "1".to_owned()),
        ("invt".to_owned(), "2".to_owned()),
        ("fs".to_owned(), "b:MK0010".to_owned()),
        (
            "fields".to_owned(),
            "f12,f14,f2,f3,f4,f5,f6,f15,f16,f17,f18".to_owned(),
        ),
        ("fid".to_owned(), String::new()),
        ("pn".to_owned(), "1".to_owned()),
        ("pz".to_owned(), "100".to_owned()),
        ("po".to_owned(), "1".to_owned()),
        (
            "ut".to_owned(),
            "fa5fd1943c7b386f172d6893dbfba10b".to_owned(),
        ),
        ("dect".to_owned(), "1".to_owned()),
    ]
}

fn em_sector_list_params(fs: &str, page: u32, fid: &str, fields: &str) -> Vec<(String, String)> {
    vec![
        ("pn".to_owned(), page.to_string()),
        ("pz".to_owned(), "200".to_owned()),
        ("po".to_owned(), "1".to_owned()),
        ("np".to_owned(), "1".to_owned()),
        (
            "ut".to_owned(),
            "bd1d9ddb04089700cf9c27f6f7426281".to_owned(),
        ),
        ("fltt".to_owned(), "2".to_owned()),
        ("invt".to_owned(), "2".to_owned()),
        ("fid".to_owned(), fid.to_owned()),
        ("fs".to_owned(), fs.to_owned()),
        ("fields".to_owned(), fields.to_owned()),
    ]
}

fn normalize_em_sector_type(value: Option<&str>) -> Result<(&'static str, &'static str)> {
    match value
        .unwrap_or("industry")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "industry" => Ok(("industry", "m:90+t:2+f:!50")),
        "concept" => Ok(("concept", "m:90+t:3+f:!50")),
        "industry_l1" => Ok(("industry_l1", "m:90+s:2+f:!50")),
        "industry_l2" => Ok(("industry_l2", "m:90+s:4+f:!50")),
        "industry_l3" => Ok(("industry_l3", "m:90+s:8+f:!50")),
        _ => Err(invalid(
            "sector_type must be industry, concept, industry_l1, industry_l2 or industry_l3",
        )),
    }
}

fn build_em_secids(raw: &str) -> Result<String> {
    let mut seen = std::collections::HashSet::new();
    let mut secids = Vec::new();
    let mut count = 0_usize;
    for part in raw.split(|character: char| character == ',' || character.is_whitespace()) {
        let code = part.trim();
        if code.is_empty() {
            continue;
        }
        count += 1;
        if count > 50 {
            return Err(invalid("Eastmoney stock_codes supports at most 50 codes"));
        }
        if !seen.insert(code.to_owned()) {
            continue;
        }
        if code.starts_with('6') {
            secids.push(format!("1.{code}"));
        } else if code.starts_with("920") || code.starts_with('0') || code.starts_with('3') {
            secids.push(format!("0.{code}"));
        }
    }
    if secids.is_empty() {
        return Err(invalid("Eastmoney stock_codes has no valid A-share codes"));
    }
    Ok(secids.join(","))
}

fn em_clist_rows(root: &Value) -> Vec<Value> {
    match root.get("data").and_then(|data| data.get("diff")) {
        Some(Value::Array(rows)) => rows.clone(),
        Some(Value::Object(map)) => map.values().cloned().collect(),
        _ => Vec::new(),
    }
}

fn em_ulist_rows(root: &Value) -> Vec<Value> {
    let Some(data) = root.get("data") else {
        return Vec::new();
    };
    if let Some(rows) = data.get("diff").and_then(Value::as_array) {
        return rows.clone();
    }
    data.get("data")
        .and_then(|inner| inner.get("diff"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn parse_em_index_row(item: &Map<String, Value>) -> Value {
    json!({
        "name": map_text(item, "f14"),
        "code": map_text(item, "f12"),
        "price": scaled_field(item, "f2", 100.0),
        "change_pct": scaled_field(item, "f3", 100.0),
        "change_amt": scaled_field(item, "f4", 100.0),
        "volume": field_or_null(item, "f5"),
        "amount": field_or_null(item, "f6"),
        "high": scaled_field(item, "f15", 100.0),
        "low": scaled_field(item, "f16", 100.0),
        "open": scaled_field(item, "f17", 100.0),
        "pre_close": scaled_field(item, "f18", 100.0),
    })
}

fn parse_em_sector_row(item: &Map<String, Value>) -> Value {
    json!({
        "sector_code": map_text(item, "f12"),
        "sector_name": map_text(item, "f14"),
        "price": field_or_null(item, "f2"),
        "change_pct": field_or_null(item, "f3"),
        "change_amt": field_or_null(item, "f4"),
        "volume": field_or_null(item, "f5"),
        "amount": field_or_null(item, "f6"),
        "amplitude": field_or_null(item, "f7"),
        "turnover_rate": field_or_null(item, "f8"),
        "total_market": field_or_null(item, "f20"),
        "main_inflow": field_or_null(item, "f62"),
        "lead_stock_name": map_text(item, "f128"),
        "lead_stock_code": map_text(item, "f140"),
        "lead_stock_chg": field_or_null(item, "f136"),
        "up_count": field_or_null(item, "f104"),
        "down_count": field_or_null(item, "f105"),
        "top_drop_name": map_text(item, "f207"),
        "top_drop_code": map_text(item, "f208"),
    })
}

fn normalize_em_sector_code(raw: &str) -> Result<String> {
    let code = raw.trim();
    if code.is_empty()
        || code.len() > 16
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(invalid(
            "Eastmoney sector_code must be a non-empty alphanumeric code",
        ));
    }
    Ok(code.to_ascii_uppercase())
}

fn em_kline_rows(root: &Value) -> Vec<Value> {
    root.pointer("/data/klines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn parse_csv_number(parts: &[&str], index: usize) -> Option<f64> {
    parts
        .get(index)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn parse_em_sector_flow_kline(raw: &str) -> Option<Value> {
    let parts = raw.split(',').collect::<Vec<_>>();
    let trade_date = parts.first()?.trim();
    if trade_date.is_empty() {
        return None;
    }
    Some(json!({
        "trade_date": trade_date,
        "main_net": parse_csv_number(&parts, 1),
        "small_net": parse_csv_number(&parts, 2),
        "medium_net": parse_csv_number(&parts, 3),
        "large_net": parse_csv_number(&parts, 4),
        "super_large_net": parse_csv_number(&parts, 5),
        "main_net_ratio": parse_csv_number(&parts, 6),
        "small_net_ratio": parse_csv_number(&parts, 7),
        "medium_net_ratio": parse_csv_number(&parts, 8),
        "large_net_ratio": parse_csv_number(&parts, 9),
        "super_large_net_ratio": parse_csv_number(&parts, 10),
        "close": parse_csv_number(&parts, 11),
        "change_pct": parse_csv_number(&parts, 12),
        "raw": raw,
    }))
}

fn parse_em_sector_kline(raw: &str) -> Option<Value> {
    let parts = raw.split(',').collect::<Vec<_>>();
    let trade_date = parts.first()?.trim();
    if trade_date.is_empty() {
        return None;
    }
    Some(json!({
        "trade_date": trade_date,
        "open": parse_csv_number(&parts, 1),
        "close": parse_csv_number(&parts, 2),
        "high": parse_csv_number(&parts, 3),
        "low": parse_csv_number(&parts, 4),
        "volume": parse_csv_number(&parts, 5),
        "amount": parse_csv_number(&parts, 6),
        "amplitude": parse_csv_number(&parts, 7),
        "change_pct": parse_csv_number(&parts, 8),
        "change": parse_csv_number(&parts, 9),
        "turnover_rate": parse_csv_number(&parts, 10),
        "raw": raw,
    }))
}

fn parse_em_sector_stock_row(item: &Map<String, Value>) -> Value {
    json!({
        "stock_code": map_text(item, "f12"),
        "stock_name": map_text(item, "f14"),
    })
}

fn parse_em_belong_row(item: &Map<String, Value>) -> Value {
    let sector_name = item
        .get("f100")
        .map(value_text)
        .unwrap_or_else(|| "-".to_owned());
    json!({
        "stock_code": map_text(item, "f12"),
        "stock_name": map_text(item, "f14"),
        "sector_name": sector_name,
    })
}

fn parse_cls_plate_row(item: &Map<String, Value>) -> Value {
    let first_stock = item
        .get("first_stock")
        .cloned()
        .unwrap_or_else(|| json!({}));
    json!({
        "secu_name": field_or_null(item, "secu_name"),
        "secu_code": field_or_null(item, "secu_code"),
        "change": field_or_null(item, "change"),
        "main_fund_diff": field_or_null(item, "main_fund_diff"),
        "limit_up": field_or_null(item, "limit_up"),
        "limit_down": field_or_null(item, "limit_down"),
        "limit_up_num": field_or_null(item, "limit_up_num"),
        "limit_down_num": field_or_null(item, "limit_down_num"),
        "trade_status": field_or_null(item, "trade_status"),
        "first_stock": first_stock,
    })
}

fn normalize_cls_secu_code(raw: &str) -> Result<String> {
    let code = raw.trim();
    if code.is_empty() {
        return Err(invalid("CLS stock_code is required"));
    }
    if code.starts_with("sh") || code.starts_with("sz") || code.starts_with("bj") {
        return Ok(code.to_owned());
    }
    if code.starts_with('6') {
        return Ok(format!("sh{code}"));
    }
    if code.starts_with("920") {
        return Ok(format!("bj{code}"));
    }
    if code.starts_with('0') || code.starts_with('3') {
        return Ok(format!("sz{code}"));
    }
    Err(invalid(
        "CLS stock_code must start with 6, 0, 3 or 920 (or already be prefixed)",
    ))
}

fn normalize_cls_kline_type(value: Option<&str>) -> Result<(&'static str, &'static str)> {
    match value
        .unwrap_or("daily")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "daily" | "fd1" => Ok(("daily", "fd1")),
        "weekly" | "fw" => Ok(("weekly", "fw")),
        "monthly" | "fm" => Ok(("monthly", "fm")),
        "yearly" | "fy" => Ok(("yearly", "fy")),
        _ => Err(invalid(
            "kline_type must be daily, weekly, monthly or yearly",
        )),
    }
}

fn parse_raw_fields(row: &Value, fields: &[&str]) -> Value {
    let mut out = Map::new();
    for field in fields {
        out.insert((*field).to_owned(), field_or_null(row, field));
    }
    Value::Object(out)
}

fn parse_wencai_result(value: Option<&Value>) -> (Vec<Value>, Vec<Value>) {
    match value {
        Some(Value::Object(map)) if map.is_empty() => (Vec::new(), Vec::new()),
        Some(Value::Object(map)) => {
            let title = map
                .get("title")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let items = map
                .get("result")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            (title, items)
        }
        Some(Value::Array(items)) => (Vec::new(), items.clone()),
        _ => (Vec::new(), Vec::new()),
    }
}

fn parse_kph_sector_row(row: &Value) -> Value {
    json!({
        "plate_id": array_at(row, 0),
        "plate_name": array_at(row, 1),
        "amount": array_at(row, 2),
        "change_pct": array_at(row, 3),
        "amplitude": array_at(row, 4),
        "net_inflow": array_at(row, 5),
        "net_inflow_5d": array_at(row, 6),
        "buy_amount": array_at(row, 7),
        "sell_amount": array_at(row, 8),
        "turnover_rate": array_at(row, 9),
        "market_cap": array_at(row, 10),
        "avg_change": array_at(row, 11),
        "stock_count": array_at(row, 17),
        "change_pct2": array_at(row, 18),
    })
}

fn parse_kph_sector_stock_row(row: &Value) -> Value {
    json!({
        "code": array_at(row, 0),
        "name": array_at(row, 1),
        "tags": array_at(row, 4),
        "price": array_at(row, 5),
        "change_pct": array_at(row, 6),
        "amount": array_at(row, 7),
        "turnover_rate": array_at(row, 8),
        "float_amount": array_at(row, 10),
        "main_buy": array_at(row, 11),
        "main_sell": array_at(row, 12),
        "main_net": array_at(row, 13),
        "buy_ratio": array_at(row, 14),
        "sell_ratio": array_at(row, 15),
        "net_ratio": array_at(row, 16),
        "limit_tag": array_at(row, 23),
        "rank_tag": array_at(row, 24),
        "recent_chg": array_at(row, 33),
        "limit_count": array_at(row, 40),
        "chg_1d": array_at(row, 62),
        "chg_5d": array_at(row, 63),
        "chg_20d": array_at(row, 64),
    })
}

fn parse_kph_limit_row(row: &Value, include_extra: bool) -> Value {
    let mut value = json!({
        "code": array_at(row, 0),
        "name": array_at(row, 1),
        "limit_time": array_at(row, 6),
        "open_time": array_at(row, 7),
        "seal_amount": array_at(row, 8),
        "themes": array_at(row, 11),
        "net_inflow": array_at(row, 12),
        "turnover": array_at(row, 13),
        "turnover_rate": array_at(row, 14),
        "market_cap": array_at(row, 15),
        "seal_money": array_at(row, 23),
        "industry_id": array_at(row, 26),
    });
    if include_extra {
        if let Some(map) = value.as_object_mut() {
            map.insert("limit_tag".to_owned(), array_at(row, 9));
            map.insert("limit_count".to_owned(), array_at(row, 10));
            map.insert("reason".to_owned(), array_at(row, 16));
            map.insert("industry_zt".to_owned(), array_at(row, 27));
        }
    }
    value
}

fn parse_kph_ladder_row(row: &Value) -> Value {
    json!({
        "code": array_at(row, 0),
        "name": array_at(row, 1),
        "continuous": array_at(row, 2),
        "limit_time_seconds": array_at(row, 3),
        "sector_code": array_at(row, 4),
        "sector_name": array_at(row, 5),
        "big_order_seal": array_at(row, 6),
        "popularity": array_at(row, 7),
        "sector_limit_up_count": array_at(row, 8),
        "turnover": array_at(row, 9),
        "sector_turnover": array_at(row, 10),
    })
}

fn parse_kph_stock_list(value: Option<&Value>) -> Vec<Value> {
    value
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_array)
                .map(|row| {
                    json!({
                        "code": row.first().cloned().unwrap_or(Value::Null),
                        "name": row.get(1).cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_kph_review_row(item: &Map<String, Value>) -> Value {
    json!({
        "time_min": field_or_null(item, "TimeMin"),
        "tag_id": field_or_null(item, "TagID"),
        "tag_name": field_or_null(item, "TagName"),
        "tag_shuxing": field_or_null(item, "TagShuXing"),
        "sector_code": field_or_null(item, "ZSCode"),
        "sector_name": field_or_null(item, "ZSName"),
        "detail": field_or_null(item, "Detail"),
        "stocks": parse_kph_stock_list(item.get("StockList")),
    })
}

fn parse_kph_resumption_group(item: &Map<String, Value>) -> Value {
    let stocks: Vec<Value> = item
        .get("StockList")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_array)
                .map(|row| {
                    json!({
                        "code": row.first().cloned().unwrap_or(Value::Null),
                        "name": row.get(1).cloned().unwrap_or(Value::Null),
                        "continuous_desc": row.get(9).cloned().unwrap_or(Value::Null),
                        "continuous_count": row.get(10).cloned().unwrap_or(Value::Null),
                        "concept": row.get(11).cloned().unwrap_or(Value::Null),
                        "reason_tag": row.get(16).cloned().unwrap_or(Value::Null),
                        "reason_detail": row.get(17).cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "sector_code": field_or_null(item, "ZSCode"),
        "sector_name": field_or_null(item, "ZSName"),
        "stocks": stocks,
    })
}

fn parse_em_changes(
    root: &Value,
    change_type: &str,
    change_type_name: &str,
    filter_st: bool,
    limit: usize,
) -> (Vec<Value>, bool) {
    let rows = root
        .get("data")
        .and_then(|data| data.get("allstock"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    let mut truncated = false;
    for row in &rows {
        let Some(item) = row.as_object() else {
            continue;
        };
        let code = map_text(item, "c");
        let name = map_text(item, "n");
        if filter_st && (code.starts_with('4') || name.starts_with("ST") || name.starts_with("*ST"))
        {
            continue;
        }
        if items.len() >= limit {
            truncated = true;
            break;
        }
        items.push(json!({
            "stock_code": code,
            "stock_name": name,
            "market": field_or_null(item, "m"),
            "time": normalize_change_time(item.get("tm")),
            "change_pct": field_or_null(item, "i"),
            "change_type": change_type,
            "change_type_name": change_type_name,
        }));
    }
    (items, truncated)
}

fn parse_em_change_detail(root: &Value) -> Vec<Value> {
    root.get("data")
        .and_then(|data| data.get("data"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_object)
                .map(|item| {
                    let type_code = map_text(item, "t");
                    json!({
                        "time": normalize_change_time(item.get("tm")),
                        "type": type_code,
                        "type_name": change_type_name_for(&type_code),
                        "price": scaled_field(item, "p", 100.0),
                        "change_pct": field_or_null(item, "u"),
                        "volume": field_or_null(item, "v"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn ensure_kph_success(root: &Value, label: &str) -> Result<()> {
    match int_field(root, "errcode") {
        Some(0) => Ok(()),
        Some(code) => {
            let message = {
                let errmsg = text_field(root, "errmsg");
                if errmsg.is_empty() {
                    text_field(root, "msg")
                } else {
                    errmsg
                }
            };
            Err(api_error(format!(
                "{label} returned errcode {code}: {message}"
            )))
        }
        None => Err(protocol(format!("{label} is missing errcode"))),
    }
}

fn parse_json(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|error| {
        Error::new(ErrorKind::Protocol, "market API returned invalid JSON").with_source(error)
    })
}

fn normalize_trade_date(date: Option<&str>) -> Result<String> {
    match date.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => {
            let normalized = raw.replace('-', "");
            if normalized.len() != 8 || !normalized.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(invalid("date must be YYYYMMDD or YYYY-MM-DD"));
            }
            NaiveDate::parse_from_str(&normalized, "%Y%m%d")
                .map_err(|_| invalid("date is not a valid calendar date"))?;
            Ok(normalized)
        }
        None => {
            let offset = FixedOffset::east_opt(8 * 3600)
                .ok_or_else(|| invalid("cannot build Shanghai timezone"))?;
            let now = Utc::now().with_timezone(&offset);
            Ok(now.format("%Y%m%d").to_string())
        }
    }
}

fn ensure_cls_success(root: &Value, label: &str) -> Result<()> {
    if let Some(code) = int_field(root, "code") {
        if code != 200 {
            return Err(api_error(format!(
                "{label} returned code {code}: {}",
                text_field(root, "msg")
            )));
        }
    }
    if let Some(errno) = int_field(root, "errno") {
        if errno != 0 {
            return Err(api_error(format!(
                "{label} returned errno {errno}: {}",
                text_field(root, "msg")
            )));
        }
    }
    Ok(())
}

fn ensure_em_success(root: &Value, label: &str) -> Result<()> {
    let rc = int_field(root, "rc").unwrap_or(0);
    if rc != 0 {
        return Err(api_error(format!("{label} returned rc {rc}")));
    }
    Ok(())
}

fn em_pool_rows(root: &Value) -> Vec<Value> {
    root.get("data")
        .and_then(|data| data.get("pool"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn parse_limit_up_board(data: &Value) -> Vec<Value> {
    let Some(board) = data.get("limit_up_board") else {
        return Vec::new();
    };
    let row1 = board
        .get("row1")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let row2 = board
        .get("row2")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let row3 = board
        .get("row3")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    row1.iter()
        .enumerate()
        .map(|(index, name)| {
            json!({
                "name": value_text(name),
                "count": row2.get(index).cloned().unwrap_or(Value::Null),
                "continuous_rate": row3.get(index + 1).cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

fn parse_sector_heat_row(item: &Map<String, Value>) -> Value {
    json!({
        "plate_code": field_or_null(item, "plate_code"),
        "plate_name": field_or_null(item, "plate_name"),
        "rank": field_or_null(item, "rank"),
        "cur_heat": field_or_null(item, "cur_heat"),
        "rank_change": field_or_null(item, "rank_change"),
        "is_new": field_or_null(item, "is_new"),
    })
}

fn parse_sector_rotation_row(item: &Map<String, Value>) -> Value {
    let plates = item
        .get("plates")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.as_object())
                .map(|plate| {
                    json!({
                        "plate_code": field_or_null(plate, "plate_code"),
                        "plate_name": field_or_null(plate, "plate_name"),
                        "change": field_or_null(plate, "change"),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({
        "trade_date": field_or_null(item, "trade_date"),
        "plates": plates,
    })
}

fn parse_limit_up_row(date: &str, item: &Map<String, Value>) -> Value {
    let zttj = item.get("zttj").and_then(Value::as_object);
    json!({
        "date": date,
        "stock_code": value_text(item.get("c").unwrap_or(&Value::Null)),
        "stock_name": value_text(item.get("n").unwrap_or(&Value::Null)),
        "market": value_text(item.get("m").unwrap_or(&Value::Null)),
        "price": scaled_field(item, "p", 1000.0),
        "change_pct": field_or_null(item, "zdp"),
        "amount": field_or_null(item, "amount"),
        "circ_market": field_or_null(item, "ltsz"),
        "circ_share": field_or_null(item, "tshare"),
        "turnover_rate": field_or_null(item, "hs"),
        "continuous": field_or_null(item, "lbc"),
        "first_zt_time": time_field(item, "fbt"),
        "last_zt_time": time_field(item, "lbt"),
        "main_inflow": field_or_null(item, "fund"),
        "open_times": field_or_null(item, "zbc"),
        "sector": value_text(item.get("hybk").unwrap_or(&Value::Null)),
        "zt_days": zttj.and_then(|value| value.get("days")).cloned().unwrap_or(Value::Null),
        "zt_count": zttj.and_then(|value| value.get("ct")).cloned().unwrap_or(Value::Null),
    })
}

fn parse_limit_down_row(date: &str, item: &Map<String, Value>) -> Value {
    json!({
        "date": date,
        "stock_code": value_text(item.get("c").unwrap_or(&Value::Null)),
        "stock_name": value_text(item.get("n").unwrap_or(&Value::Null)),
        "market": value_text(item.get("m").unwrap_or(&Value::Null)),
        "price": scaled_field(item, "p", 1000.0),
        "change_pct": field_or_null(item, "zdp"),
        "amount": field_or_null(item, "amount"),
        "circ_market": field_or_null(item, "ltsz"),
        "circ_share": field_or_null(item, "tshare"),
        "turnover_rate": field_or_null(item, "hs"),
        "days": field_or_null(item, "days"),
        "last_dt_time": time_field(item, "lbt"),
        "seal_amount": field_or_null(item, "fba"),
        "main_inflow": field_or_null(item, "fund"),
        "sector": value_text(item.get("hybk").unwrap_or(&Value::Null)),
    })
}

fn parse_yesterday_limit_up_row(date: &str, item: &Map<String, Value>) -> Value {
    let zttj = item.get("zttj").and_then(Value::as_object);
    json!({
        "date": date,
        "stock_code": value_text(item.get("c").unwrap_or(&Value::Null)),
        "stock_name": value_text(item.get("n").unwrap_or(&Value::Null)),
        "market": value_text(item.get("m").unwrap_or(&Value::Null)),
        "price": scaled_field(item, "p", 1000.0),
        "zt_price": scaled_field(item, "ztp", 1000.0),
        "change_pct": field_or_null(item, "zdp"),
        "amount": field_or_null(item, "amount"),
        "circ_market": field_or_null(item, "ltsz"),
        "turnover_rate": field_or_null(item, "hs"),
        "amplitude": field_or_null(item, "zf"),
        "open_ratio": field_or_null(item, "zs"),
        "yesterday_time": time_field(item, "yfbt"),
        "yesterday_cont": field_or_null(item, "ylbc"),
        "sector": value_text(item.get("hybk").unwrap_or(&Value::Null)),
        "zt_days": zttj.and_then(|value| value.get("days")).cloned().unwrap_or(Value::Null),
        "zt_count": zttj.and_then(|value| value.get("ct")).cloned().unwrap_or(Value::Null),
    })
}

fn parse_hot_rank_row(rank: usize, item: &Map<String, Value>) -> Value {
    json!({
        "rank": rank,
        "code": value_text(item.get("code").unwrap_or(&Value::Null)),
        "name": value_text(item.get("name").unwrap_or(&Value::Null)),
        "price": Value::Null,
        "change_pct": Value::Null,
        "change_amt": Value::Null,
        "tag": item.get("tag").cloned().unwrap_or_else(|| json!({})),
    })
}

fn parse_zt_reason_row(item: &Map<String, Value>) -> Value {
    json!({
        "secu_code": value_text(item.get("secu_code").unwrap_or(&Value::Null)),
        "secu_name": value_text(item.get("secu_name").unwrap_or(&Value::Null)),
        "last_px": field_or_null(item, "last_px"),
        "change": field_or_null(item, "change"),
        "up_reason": value_text(item.get("up_reason").unwrap_or(&Value::Null)),
    })
}

fn field_or_null<T: FieldAccess>(item: &T, key: &str) -> Value {
    item.field(key).cloned().unwrap_or(Value::Null)
}

trait FieldAccess {
    fn field(&self, key: &str) -> Option<&Value>;
}

impl FieldAccess for Map<String, Value> {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

impl FieldAccess for Value {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

fn scaled_field<T: FieldAccess>(item: &T, key: &str, divisor: f64) -> Value {
    match item.field(key).and_then(number_value) {
        Some(value) => {
            let rounded = (value / divisor * 100.0).round() / 100.0;
            json!(rounded)
        }
        None => Value::Null,
    }
}

fn time_field<T: FieldAccess>(item: &T, key: &str) -> Value {
    match item.field(key) {
        Some(Value::Number(number)) => match number.as_i64() {
            Some(value) => json!(format!("{value:06}")),
            None => Value::Null,
        },
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Value::Null
            } else if trimmed.len() == 5 && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
                json!(format!("0{trimmed}"))
            } else {
                json!(trimmed)
            }
        }
        _ => Value::Null,
    }
}

fn number_value(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => String::new(),
    }
}

fn text_field(value: &Value, key: &str) -> String {
    value.get(key).map(value_text).unwrap_or_default()
}

fn int_field(value: &Value, key: &str) -> Option<i64> {
    let field = value.get(key)?;
    field
        .as_i64()
        .or_else(|| field.as_str().and_then(|text| text.trim().parse().ok()))
}

fn unix_now() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
}

fn error_context<'a>(error: &'a Error, key: &str) -> Option<&'a str> {
    error
        .context()
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn http_status(error: &Error) -> Option<u16> {
    error_context(error, "http_status").and_then(|value| value.parse().ok())
}

fn retry_after(error: &Error) -> Option<Duration> {
    let seconds = error_context(error, "retry_after")?
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(Duration::from_secs(seconds))
}

fn is_permanent_failure(error: &Error) -> bool {
    if error_context(error, "api_error") == Some("true") {
        return true;
    }
    if error_context(error, "pace_cooldown") == Some("true") {
        return true;
    }
    if let Some(status) = http_status(error) {
        return matches!(status, 400 | 401 | 403 | 404 | 405 | 410 | 422);
    }
    false
}

fn is_retryable_failure(error: &Error) -> bool {
    if let Some(status) = http_status(error) {
        return status == 429 || status >= 500;
    }
    matches!(
        error.kind(),
        ErrorKind::Timeout | ErrorKind::Connection | ErrorKind::PoolBusy
    )
}

fn retry_delay(base: Duration, attempt: u32, retry_after: Option<Duration>) -> Duration {
    let multiplier = 1_u32.checked_shl(attempt.min(5)).unwrap_or(32);
    let mut delay = base.saturating_mul(multiplier).min(Duration::from_secs(30));
    if let Some(retry_after) = retry_after {
        delay = delay.max(retry_after.min(Duration::from_secs(300)));
    }
    delay
}

fn describe_error(error: &Error) -> String {
    let message = if let Some(status) = http_status(error) {
        format!("{} (http {status})", error.message())
    } else {
        error.message().to_owned()
    };
    let mut details = Vec::new();
    if let Some(upstream) = error_context(error, "upstream") {
        details.push(upstream.to_owned());
    }
    if let Some(path) = error_context(error, "request_path") {
        details.push(path.to_owned());
    }
    if let Some(phase) = error_context(error, "phase") {
        details.push(format!("phase={phase}"));
    }
    if details.is_empty() {
        message
    } else {
        format!("{message} [{}]", details.join(" "))
    }
}

fn transient_cooldown(configured: Duration) -> Duration {
    configured.min(TRANSIENT_FAILURE_COOLDOWN_CAP)
}

fn with_cooldown_context(error: Error, duration: Duration) -> Error {
    error.with_context("cooldown_ms", duration.as_millis().to_string())
}

fn cooldown_error(remaining: Duration) -> Error {
    let seconds = remaining.as_secs().max(1);
    Error::new(
        ErrorKind::Connection,
        format!("market API cooldown active; retry in {seconds}s"),
    )
    .with_context("cooldown_remaining_ms", remaining.as_millis().to_string())
}

fn protocol(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Protocol, message)
}

fn api_error(message: impl Into<String>) -> Error {
    protocol(message).with_context("api_error", "true")
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidArgument, message)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn sample_emotion() -> Value {
        json!({
            "code": 200,
            "data": {
                "market_degree": "59",
                "shsz_balance": "3.14万亿",
                "shsz_balance_change_px": "-829亿",
                "preview_balance": "3.14万亿",
                "preview_balance_change_px": "-829亿",
                "up_ratio": "76.00%",
                "up_ratio_num": "100",
                "up_open_num": "31",
                "performance": "3.81%",
                "up_open_ratio": "73%",
                "profit_ratio": "82%",
                "up_down_dis": { "rise_num": 3520, "fall_num": 1832, "up_num": 127, "down_num": 54 },
                "limit_up_board": {
                    "row1": ["一板", "二板", "三板"],
                    "row2": [50, 30, 20],
                    "row3": ["连板率", "20%", "30%", "40%"]
                }
            }
        })
    }

    #[test]
    fn parses_emotion_and_ladder() {
        let root = sample_emotion();
        ensure_cls_success(&root, "test").unwrap();
        let data = root.get("data").unwrap();
        let board = parse_limit_up_board(data);
        assert_eq!(board.len(), 3);
        assert_eq!(board[0]["name"], "一板");
        assert_eq!(board[0]["count"], 50);
        assert_eq!(board[0]["continuous_rate"], "20%");
        assert_eq!(board[2]["continuous_rate"], "40%");
    }

    #[test]
    fn parses_sector_heat_and_rotation() {
        let heat = json!({"plate_code": "cls80195", "plate_name": "半导体芯片", "rank": 1, "cur_heat": 99.5, "rank_change": 3, "is_new": 1});
        let parsed = parse_sector_heat_row(heat.as_object().unwrap());
        assert_eq!(parsed["plate_name"], "半导体芯片");
        assert_eq!(parsed["rank_change"], 3);
        let rotation = json!({
            "trade_date": "2026-05-22",
            "plates": [{"plate_code": "cls80424", "plate_name": "MLCC", "change": 3.2}]
        });
        let parsed = parse_sector_rotation_row(rotation.as_object().unwrap());
        assert_eq!(parsed["trade_date"], "2026-05-22");
        assert_eq!(parsed["plates"][0]["change"], 3.2);
    }

    #[test]
    fn parses_limit_pools_and_normalizes_price_and_time() {
        let row = json!({
            "c": "000001", "n": "平安银行", "m": 0, "p": 11500, "zdp": 10.01,
            "amount": 123456789.0, "ltsz": 223000000000.0, "tshare": 100000000.0,
            "hs": 5.21, "lbc": 2, "fbt": 93000, "lbt": "145209", "fund": 123.0,
            "zbc": 1, "hybk": "银行", "zttj": {"days": 2, "ct": 3}
        });
        let parsed = parse_limit_up_row("20260514", row.as_object().unwrap());
        assert_eq!(parsed["price"], 11.5);
        assert_eq!(parsed["first_zt_time"], "093000");
        assert_eq!(parsed["last_zt_time"], "145209");
        assert_eq!(parsed["zt_days"], 2);
        assert_eq!(parsed["zt_count"], 3);

        let down = json!({"c": "603126", "n": "中材节能", "p": 8920, "lbt": 145209, "fba": 36950208.0, "days": 1, "hybk": "环保设备"});
        let parsed = parse_limit_down_row("20260514", down.as_object().unwrap());
        assert_eq!(parsed["price"], 8.92);
        assert_eq!(parsed["last_dt_time"], "145209");

        let yesterday = json!({"c": "600172", "n": "黄河旋风", "p": 11830, "ztp": 13020, "zs": 0.94, "ylbc": 2, "yfbt": 93000, "zttj": {"days": 1, "ct": 2}});
        let parsed = parse_yesterday_limit_up_row("20260514", yesterday.as_object().unwrap());
        assert_eq!(parsed["price"], 11.83);
        assert_eq!(parsed["zt_price"], 13.02);
        assert_eq!(parsed["yesterday_time"], "093000");
    }

    #[test]
    fn parses_hot_rank_and_zt_reasons_without_faking_quotes() {
        let hot = json!({"code": "000001", "name": "平安银行", "tag": {"market_topic": "AI"}});
        let parsed = parse_hot_rank_row(1, hot.as_object().unwrap());
        assert_eq!(parsed["rank"], 1);
        assert_eq!(parsed["price"], Value::Null);
        assert_eq!(parsed["tag"]["market_topic"], "AI");
        let reason = json!({"secu_code": "sh603929", "secu_name": "亚翔集成", "last_px": 11.5, "change": 0.1, "up_reason": "芯片"});
        let parsed = parse_zt_reason_row(reason.as_object().unwrap());
        assert_eq!(parsed["up_reason"], "芯片");
    }

    #[test]
    fn validates_dates_and_signing() {
        assert_eq!(
            normalize_trade_date(Some("2026-05-14")).unwrap(),
            "20260514"
        );
        assert_eq!(normalize_trade_date(Some("20260514")).unwrap(), "20260514");
        assert!(normalize_trade_date(Some("2026-02-30")).is_err());
        assert!(normalize_trade_date(Some("bad")).is_err());
        let params = signed_params(
            vec![
                ("app", "CailianpressWeb".to_owned()),
                ("os", "web".to_owned()),
                ("sv", CLS_WEB_SV.to_owned()),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(
            params
                .iter()
                .find(|(key, _)| key == "sign")
                .map(|(_, value)| value.as_str()),
            Some("9f8797a1f4de66c2370f7a03990d2737")
        );
        let params = signed_params(
            vec![
                ("app", "CailianpressWeb".to_owned()),
                ("os", "web".to_owned()),
                ("rever", "1".to_owned()),
                ("sv", CLS_WEB_SV.to_owned()),
                ("type", "up_pool".to_owned()),
                ("way", "last_px".to_owned()),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(
            params
                .iter()
                .find(|(key, _)| key == "sign")
                .map(|(_, value)| value.as_str()),
            Some("a6ab28604a6dbe891cdbd7764799eda1")
        );
    }

    #[test]
    fn rejects_bad_builder_settings() {
        assert!(MarketClient::builder()
            .with_min_interval(Duration::ZERO)
            .build()
            .is_err());
        assert!(MarketClient::builder()
            .with_jitter_percent(51)
            .build()
            .is_err());
        assert!(MarketClient::builder().with_max_retries(6).build().is_err());
        assert!(MarketClient::builder()
            .with_cooldown(Duration::ZERO)
            .build()
            .is_err());
    }

    fn sparse_row(pairs: &[(usize, Value)]) -> Value {
        let len = pairs.iter().map(|(index, _)| index + 1).max().unwrap_or(0);
        let mut row = vec![Value::Null; len];
        for (index, value) in pairs {
            row[*index] = value.clone();
        }
        Value::Array(row)
    }

    #[test]
    fn parses_kph_sector_stock_limit_and_fupanla_shapes() {
        let sector = sparse_row(&[
            (0, json!("BK001")),
            (1, json!("半导体")),
            (2, json!(1000)),
            (3, json!(2.35)),
            (17, json!(88)),
        ]);
        let parsed = parse_kph_sector_row(&sector);
        assert_eq!(parsed["plate_name"], "半导体");
        assert_eq!(parsed["change_pct"], 2.35);
        assert_eq!(parsed["stock_count"], 88);

        let stock = sparse_row(&[
            (0, json!("603929")),
            (1, json!("亚翔集成")),
            (4, json!("芯片")),
            (5, json!(11.5)),
            (6, json!(10.05)),
            (13, json!(1000)),
            (40, json!(2)),
            (62, json!(5.5)),
        ]);
        let parsed = parse_kph_sector_stock_row(&stock);
        assert_eq!(parsed["code"], "603929");
        assert_eq!(parsed["main_net"], 1000);
        assert_eq!(parsed["limit_count"], 2);
        assert_eq!(parsed["chg_1d"], 5.5);

        let limit = sparse_row(&[
            (0, json!("603929")),
            (1, json!("亚翔集成")),
            (6, json!("09:30")),
            (8, json!(100000)),
            (9, json!("首板")),
            (10, json!(1)),
            (16, json!("芯片洁净室")),
        ]);
        let parsed = parse_kph_limit_row(&limit, true);
        assert_eq!(parsed["limit_tag"], "首板");
        assert_eq!(parsed["reason"], "芯片洁净室");
        let parsed = parse_kph_limit_row(&limit, false);
        assert!(parsed.get("reason").is_none());
        assert!(parsed.get("limit_tag").is_none());

        let ladder = sparse_row(&[
            (0, json!("603929")),
            (1, json!("亚翔集成")),
            (2, json!(2)),
            (3, json!(34200)),
            (4, json!("BK001")),
            (5, json!("半导体")),
        ]);
        let parsed = parse_kph_ladder_row(&ladder);
        assert_eq!(parsed["continuous"], 2);
        assert_eq!(parsed["sector_name"], "半导体");

        let review = json!({
            "TimeMin": "09:30",
            "TagID": "1",
            "TagName": "涨停",
            "TagShuXing": "题材",
            "ZSCode": "BK001",
            "ZSName": "半导体",
            "Detail": "涨停潮",
            "StockList": [["603929", "亚翔集成"]]
        });
        let parsed = parse_kph_review_row(review.as_object().unwrap());
        assert_eq!(parsed["tag_name"], "涨停");
        assert_eq!(parsed["stocks"][0]["code"], "603929");

        let group = json!({
            "ZSCode": "BK001",
            "ZSName": "半导体",
            "StockList": [[
                "603929", "亚翔集成", null, null, null, null, null, null, null,
                "2连板", 2, "芯片", null, null, null, null, "洁净室", "芯片洁净室"
            ]]
        });
        let parsed = parse_kph_resumption_group(group.as_object().unwrap());
        assert_eq!(parsed["stocks"][0]["continuous_count"], 2);
        assert_eq!(parsed["stocks"][0]["reason_detail"], "芯片洁净室");
    }

    #[test]
    fn parses_eastmoney_changes_and_filters_st() {
        let root = json!({
            "rc": 0,
            "data": {
                "allstock": [
                    {"c": "603929", "n": "亚翔集成", "m": 1, "tm": "93000", "i": "10.05"},
                    {"c": "430001", "n": "北交样本", "m": 0, "tm": "93100", "i": "2.00"},
                    {"c": "000002", "n": "ST样本", "m": 0, "tm": "93200", "i": "1.00"},
                    {"c": "000001", "n": "平安银行", "m": 0, "tm": "145209", "i": "1.20"}
                ]
            }
        });
        let (items, truncated) = parse_em_changes(&root, "8201", "火箭发射", true, 10);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["stock_code"], "603929");
        assert_eq!(items[0]["time"], "093000");
        assert_eq!(items[1]["stock_code"], "000001");
        assert!(!truncated);

        let (items, truncated) = parse_em_changes(&root, "8201", "火箭发射", true, 1);
        assert_eq!(items.len(), 1);
        assert!(truncated);

        let detail = json!({
            "rc": 0,
            "data": {
                "data": [
                    {"p": 1150, "tm": "93015", "t": 8201, "u": "10.05", "v": 1000}
                ]
            }
        });
        let items = parse_em_change_detail(&detail);
        assert_eq!(items[0]["time"], "093015");
        assert_eq!(items[0]["type_name"], "火箭发射");
        assert_eq!(items[0]["price"], 11.5);
    }

    #[test]
    fn validates_kph_and_eastmoney_inputs() {
        assert_eq!(normalize_zs_type(None).unwrap().0, "industry");
        assert_eq!(normalize_zs_type(Some("selected")).unwrap().1, "7");
        assert!(normalize_zs_type(Some("other")).is_err());
        assert_eq!(normalize_limit_kind(Some("limit_down")).unwrap().1, "3");
        assert_eq!(normalize_limit_kind(Some("wind_vane")).unwrap().1, "6");
        assert!(normalize_limit_kind(Some("other")).is_err());
        assert_eq!(normalize_change_type(None).unwrap().0, "8201");
        assert_eq!(normalize_change_type(Some("8205")).unwrap().1, "封涨停板");
        assert!(normalize_change_type(Some("9999")).is_err());
        assert_eq!(normalize_change_time(Some(&json!(93000))), json!("093000"));
        assert_eq!(
            normalize_change_time(Some(&json!("145209"))),
            json!("145209")
        );
        let today = shanghai_today().unwrap().format("%Y-%m-%d").to_string();
        assert!(require_past_date(Some(&today), "test").is_err());
        assert!(kph_date_route(Some("2099-01-01")).is_err());
        assert_eq!(
            kph_date_route(Some("2026-05-13")).unwrap(),
            ("2026-05-13".to_owned(), false)
        );
        let root = json!({"errcode": "0", "list": []});
        ensure_kph_success(&root, "test").unwrap();
        assert!(ensure_kph_success(&json!({"errcode": "1"}), "test").is_err());
    }

    fn read_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read as _;
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..read]);
            if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..position]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if bytes.len() >= position + 4 + content_length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[test]
    fn emotion_kph_posts_form_and_routes_realtime_and_history() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                captured.lock().unwrap().push(read_request(&mut stream));
                let body = r#"{"errcode":"0","info":{"ZT":112,"DT":2,"SJZT":95,"SJDT":2,"STZT":17,"STDT":0,"SZJS":3036,"XDJS":2008,"sign":"题材炒作热度高","0":139,"1":500,"-1":300,"szln":12345,"qscln":45678,"s_zrcs":10000,"q_zrcs":20000}}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let client = MarketClient::builder()
            .with_kph_realtime_base_url(format!("http://{address}/"))
            .with_kph_history_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let options = OperationOptions::default();

        let realtime = client.emotion_kph(None, &options).unwrap();
        assert_eq!(realtime["realtime"], true);
        assert_eq!(realtime["zt"], 112);
        assert_eq!(realtime["rise_dist"]["1"], 500);
        assert_eq!(realtime["fall_dist"]["-1"], 300);
        assert_eq!(realtime["sign"], "题材炒作热度高");

        let history = client.emotion_kph(Some("2026-05-13"), &options).unwrap();
        assert_eq!(history["realtime"], false);
        assert_eq!(history["date"], "2026-05-13");
        assert!(client.emotion_kph(Some("2099-01-01"), &options).is_err());

        server.join().unwrap();
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("POST /w1/api/index.php HTTP/1.1"));
        assert!(requests[0].contains("a=ZhangFuDetail"));
        assert!(requests[0].contains("c=HomeDingPan"));
        assert!(requests[0].contains("DeviceID=1a609dd6-b2b8-3bf9-ac40-a77581551454"));
        assert!(requests[0]
            .to_ascii_lowercase()
            .contains("content-type: application/x-www-form-urlencoded"));
        assert!(requests[1].contains("a=HisZhangFuDetail"));
        assert!(requests[1].contains("Day=2026-05-13"));
    }
    #[test]
    fn parses_em_indices_sectors_and_belongs() {
        let index = json!({
            "f12": "000001",
            "f14": "上证指数",
            "f2": 312345,
            "f3": 123,
            "f4": 380,
            "f5": 123456,
            "f6": 789012,
            "f15": 313000,
            "f16": 311000,
            "f17": 312000,
            "f18": 311965
        });
        let parsed = parse_em_index_row(index.as_object().unwrap());
        assert_eq!(parsed["name"], "上证指数");
        assert_eq!(parsed["price"], 3123.45);
        assert_eq!(parsed["change_pct"], 1.23);
        assert_eq!(parsed["pre_close"], 3119.65);

        let sector = json!({
            "f12": "BK001",
            "f14": "半导体",
            "f2": 1234.5,
            "f3": 2.35,
            "f4": 28.1,
            "f5": 1000,
            "f6": 2000,
            "f7": 3.1,
            "f8": 4.2,
            "f20": 900000,
            "f62": 120000,
            "f128": "中微公司",
            "f140": "688012",
            "f136": 3.2,
            "f104": 80,
            "f105": 8,
            "f207": "某股",
            "f208": "000001"
        });
        let parsed = parse_em_sector_row(sector.as_object().unwrap());
        assert_eq!(parsed["sector_name"], "半导体");
        assert_eq!(parsed["lead_stock_code"], "688012");
        assert_eq!(parsed["up_count"], 80);

        let belong = json!({"f12": "600000", "f14": "浦发银行", "f100": "银行"});
        let parsed = parse_em_belong_row(belong.as_object().unwrap());
        assert_eq!(parsed["sector_name"], "银行");
        let parsed = parse_em_belong_row(json!({"f12": "600000"}).as_object().unwrap());
        assert_eq!(parsed["sector_name"], "-");
    }

    #[test]
    fn parses_cls_plates_kline_timeline_and_wencai() {
        let plate = json!({
            "secu_name": "半导体",
            "secu_code": "cls80195",
            "change": 2.3,
            "main_fund_diff": 1000,
            "limit_up": 5,
            "limit_down": 0,
            "limit_up_num": 10,
            "limit_down_num": 0,
            "trade_status": "open",
            "first_stock": {"secu_name": "中微公司", "secu_code": "sh688012"}
        });
        let parsed = parse_cls_plate_row(plate.as_object().unwrap());
        assert_eq!(parsed["secu_name"], "半导体");
        assert_eq!(parsed["first_stock"]["secu_name"], "中微公司");

        let kline = json!({
            "date": "2026-05-14",
            "open": 10.0,
            "close": 10.5,
            "high": 10.8,
            "low": 9.9,
            "volume": 1000,
            "amount": 2000,
            "change": 0.5,
            "change_rate": 5.0
        });
        let parsed = parse_raw_fields(
            &kline,
            &[
                "date",
                "open",
                "close",
                "high",
                "low",
                "volume",
                "amount",
                "change",
                "change_rate",
            ],
        );
        assert_eq!(parsed["close"], 10.5);
        assert_eq!(parsed["change_rate"], 5.0);

        let timeline = json!({"date": "2026-05-14", "minute": "09:30", "last_px": 10.5});
        let parsed = parse_raw_fields(&timeline, &["date", "minute", "last_px", "av_px"]);
        assert_eq!(parsed["minute"], "09:30");
        assert_eq!(parsed["av_px"], Value::Null);

        let (title, items) = parse_wencai_result(Some(&json!({
            "title": ["股票代码", "股票简称"],
            "result": [["600000", "浦发银行"]]
        })));
        assert_eq!(title.len(), 2);
        assert_eq!(items[0][0], "600000");
        let (title, items) = parse_wencai_result(Some(&json!({})));
        assert!(title.is_empty() && items.is_empty());

        assert_eq!(normalize_cls_secu_code("600000").unwrap(), "sh600000");
        assert_eq!(normalize_cls_secu_code("000001").unwrap(), "sz000001");
        assert_eq!(normalize_cls_secu_code("920001").unwrap(), "bj920001");
        assert_eq!(normalize_cls_secu_code("sz000001").unwrap(), "sz000001");
        assert!(normalize_cls_secu_code("bad").is_err());
        assert_eq!(normalize_cls_kline_type(Some("weekly")).unwrap().1, "fw");
        assert!(normalize_cls_kline_type(Some("bad")).is_err());
        assert_eq!(
            normalize_em_sector_type(Some("concept")).unwrap().1,
            "m:90+t:3+f:!50"
        );
        assert!(normalize_em_sector_type(Some("bad")).is_err());
        assert_eq!(
            build_em_secids("600000,000001,920001,bad").unwrap(),
            "1.600000,0.000001,0.920001"
        );
        assert!(build_em_secids("bad").is_err());
    }

    #[test]
    fn em_push2delay_requests_filter_default_indices_and_map_sectors() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let server = thread::spawn(move || {
            let bodies = [
                r#"{"rc":0,"data":{"total":2,"diff":[{"f12":"000001","f14":"上证指数","f2":312345,"f3":123,"f4":380,"f5":1,"f6":2,"f15":313000,"f16":311000,"f17":312000,"f18":311965},{"f12":"000016","f14":"上证50","f2":250000,"f3":10,"f4":1,"f5":1,"f6":2,"f15":251000,"f16":249000,"f17":250000,"f18":249900}]}}"#,
                r#"{"rc":0,"data":{"total":1,"diff":[{"f12":"BK001","f14":"半导体","f2":1234.5,"f3":2.35,"f4":28.1,"f5":1000,"f6":2000,"f7":3.1,"f8":4.2,"f20":900000,"f62":120000,"f128":"中微公司","f140":"688012","f136":3.2,"f104":80,"f105":8,"f207":"某股","f208":"000001"}]}}"#,
                r#"{"rc":0,"data":{"diff":[{"f12":"600000","f14":"浦发银行","f100":"银行"}]}}"#,
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().unwrap();
                captured.lock().unwrap().push(read_request(&mut stream));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let client = MarketClient::builder()
            .with_eastmoney_delay_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let options = OperationOptions::default();

        let indices = client.em_index_quotes(false, &options).unwrap();
        assert_eq!(indices["items"].as_array().unwrap().len(), 1);
        assert_eq!(indices["items"][0]["name"], "上证指数");
        assert_eq!(indices["items"][0]["price"], 3123.45);

        let sectors = client.em_sectors(Some("concept"), &options).unwrap();
        assert_eq!(sectors["sector_type"], "concept");
        assert_eq!(sectors["items"][0]["sector_name"], "半导体");
        assert_eq!(sectors["items"][0]["lead_stock_code"], "688012");

        let belongs = client.em_stock_belongs("600000,000001", &options).unwrap();
        assert_eq!(belongs["items"][0]["sector_name"], "银行");
        assert!(client.em_stock_belongs("bad", &options).is_err());
        assert!(client.em_sector_stocks("  ", &options).is_err());

        server.join().unwrap();
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].starts_with("GET /api/qt/clist/get?"));
        assert!(requests[0].contains("fs=b%3AMK0010"));
        assert!(requests[0].contains("ut=fa5fd1943c7b386f172d6893dbfba10b"));
        assert!(requests[1].contains("fs=m%3A90%2Bt%3A3%2Bf%3A%2150"));
        assert!(requests[1].contains("ut=bd1d9ddb04089700cf9c27f6f7426281"));
        assert!(requests[2].starts_with("GET /api/qt/ulist.np/get?"));
        assert!(requests[2].contains("secids=1.600000%2C0.000001"));
        assert!(requests[2].contains("wbp2u=%7C0%7C0%7C0%7Cweb"));
    }

    #[test]
    fn cls_plate_kline_and_timeline_requests_use_x_quote() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let server = thread::spawn(move || {
            let bodies = [
                r#"{"code":200,"data":{"plate_data":[{"secu_name":"半导体","secu_code":"cls80195","change":2.3,"main_fund_diff":1000,"limit_up":5,"limit_down":0,"limit_up_num":10,"limit_down_num":0,"trade_status":"open","first_stock":{"secu_name":"中微公司"}}]}}"#,
                r#"{"code":200,"data":[{"date":"2026-05-14","open":10.0,"close":10.5,"high":10.8,"low":9.9,"volume":1000,"amount":2000,"change":0.5,"change_rate":5.0}]}"#,
                r#"{"code":200,"data":{"line":[{"date":"2026-05-14","minute":"09:30","last_px":10.5,"business_balance":100,"business_amount":10,"open_px":10.0,"preclose_px":9.9,"av_px":10.2}]}}"#,
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().unwrap();
                captured.lock().unwrap().push(read_request(&mut stream));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let client = MarketClient::builder()
            .with_cls_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let options = OperationOptions::default();

        let plates = client.cls_sector_industry(&options).unwrap();
        assert_eq!(plates["items"][0]["secu_name"], "半导体");
        let kline = client
            .cls_stock_kline("600000", Some("daily"), 50, 0, &options)
            .unwrap();
        assert_eq!(kline["stock_code"], "sh600000");
        assert_eq!(kline["items"][0]["close"], 10.5);
        let timeline = client.cls_stock_timeline("000001", &options).unwrap();
        assert_eq!(timeline["stock_code"], "sz000001");
        assert_eq!(timeline["items"][0]["minute"], "09:30");
        assert!(client
            .cls_stock_kline("600000", Some("bad"), 50, 0, &options)
            .is_err());
        assert!(client
            .cls_stock_kline("600000", None, 0, 0, &options)
            .is_err());

        server.join().unwrap();
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].starts_with("GET /web_quote/plate/plate_list?"));
        assert!(requests[0].contains("type=industry"));
        assert!(requests[0].contains("sign=ef1ec7886be706a0b722d7e7bf3c0054"));
        assert!(requests[1].starts_with("GET /quote/stock/kline?"));
        assert!(requests[1].contains("secu_code=sh600000"));
        assert!(requests[1].contains("type=fd1"));
        assert!(requests[1].contains("sign=d2656d0d3fdc1d489f6f316ea820cc17"));
        assert!(requests[2].starts_with("GET /quote/stock/tline?"));
        assert!(requests[2].contains("secu_code=sz000001"));
        assert!(requests[2].contains("sign=afad7ec0475a1b9854313502389f3346"));
    }

    #[test]
    fn wencai_fetches_cookie_then_queries_with_dynamic_headers() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let server = thread::spawn(move || {
            let bodies = [
                r#"{"code":"000000","data":"test-cookie"}"#,
                r#"{"success":true,"data":{"result":{"title":["股票代码","股票简称"],"result":[["600000","浦发银行"]]}}}"#,
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().unwrap();
                captured.lock().unwrap().push(read_request(&mut stream));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let client = MarketClient::builder()
            .with_levizhang_base_url(format!("http://{address}/"))
            .with_wencai_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(1))
            .build()
            .unwrap();
        let options = OperationOptions::default();

        let result = client
            .wencai_query("市盈率小于20", 1, 50, &options)
            .unwrap();
        assert_eq!(result["title"][0], "股票代码");
        assert_eq!(result["items"][0][0], "600000");
        assert_eq!(client.diagnostics().unwrap().completed_requests, 2);
        assert!(client.wencai_query("  ", 1, 50, &options).is_err());
        assert!(client.wencai_query("x", 0, 50, &options).is_err());
        assert!(client.wencai_query("x", 1, 101, &options).is_err());

        server.join().unwrap();
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("GET /getCookie HTTP/1.1"));
        assert!(requests[1].starts_with("GET /stockpick/load-data?"));
        let lower = requests[1].to_ascii_lowercase();
        assert!(lower.contains("cookie: v=test-cookie"));
        assert!(lower.contains("hexin-v: test-cookie"));
        assert!(lower.contains("x-requested-with: xmlhttprequest"));
        assert!(requests[1].contains("w=%E5%B8%82%E7%9B%88%E7%8E%87%E5%B0%8F%E4%BA%8E20"));
    }

    #[test]
    fn transient_failure_cooldown_is_short_and_isolated_per_upstream() {
        use std::io::Write as _;
        use std::net::TcpListener;
        use std::thread;

        let failing = TcpListener::bind("127.0.0.1:0").unwrap();
        let failing_address = failing.local_addr().unwrap();
        let failing_server = thread::spawn(move || {
            let (mut stream, _) = failing.accept().unwrap();
            let _ = read_request(&mut stream);
            let body = "upstream unavailable";
            let response = format!(
                "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let live = TcpListener::bind("127.0.0.1:0").unwrap();
        let live_address = live.local_addr().unwrap();
        let live_server = thread::spawn(move || {
            let (mut stream, _) = live.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /v2/quote/a/plate/plate_heat_list?"));
            let body = r#"{"code":200,"data":[]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let client = MarketClient::builder()
            .with_cls_base_url(format!("http://{live_address}/"))
            .with_eastmoney_delay_base_url(format!("http://{failing_address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_secs(900))
            .build()
            .unwrap();
        let options = OperationOptions::default();

        let error = client.em_index_quotes(false, &options).unwrap_err();
        assert!(error
            .context()
            .iter()
            .any(|(key, value)| key == "upstream" && value == "eastmoney_delay"));
        failing_server.join().unwrap();
        let diagnostics = client.diagnostics().unwrap();
        assert!(diagnostics.cooldown_remaining_ms > 0);
        assert!(diagnostics.cooldown_remaining_ms <= 60_000);
        assert_eq!(diagnostics.global_cooldown_remaining_ms, 0);
        assert_eq!(diagnostics.upstream_cooldowns.len(), 1);
        assert_eq!(
            diagnostics.upstream_cooldowns[0].upstream,
            "eastmoney_delay"
        );
        assert!(diagnostics.upstream_cooldowns[0].remaining_ms <= 60_000);
        assert_eq!(diagnostics.cooldown_ms, 900_000);
        assert_eq!(
            diagnostics.last_error.as_deref(),
            Some("F10 HTTP status failure (http 500) [eastmoney_delay /api/qt/clist/get phase=response]")
        );

        // Another upstream remains usable while eastmoney_delay is cooling.
        let heat = client.sector_heat(&options).unwrap();
        assert_eq!(heat["items"].as_array().unwrap().len(), 0);
        live_server.join().unwrap();
        let recovered = client.diagnostics().unwrap();
        assert_eq!(recovered.completed_requests, 1);
        assert_eq!(recovered.last_error, None);
        assert_eq!(recovered.last_error_at, None);
        assert_eq!(recovered.upstream_cooldowns.len(), 1);

        let blocked = client.em_index_quotes(false, &options).unwrap_err();
        assert!(blocked.message().contains("cooldown"));
        assert!(blocked
            .context()
            .iter()
            .any(|(key, value)| key == "upstream" && value == "eastmoney_delay"));
        assert!(client.diagnostics().unwrap().cooldown_remaining_ms > 0);
        client.close().unwrap();
    }
}
