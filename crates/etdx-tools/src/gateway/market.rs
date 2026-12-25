//! Public market-radar gateway methods.

use etdx::market::MarketClient;
use etdx::OperationOptions;
use serde_json::{json, Value};

use super::{Arguments, Result, RpcError};

const SIGNATURES: &[(&str, &str)] = &[
    ("cls_mainline", ""),
    ("cls_sector_industry", ""),
    (
        "cls_stock_kline",
        "stock_code kline_type=\"daily\" limit=50 offset=0",
    ),
    ("cls_stock_timeline", "stock_code"),
    ("cls_wind", ""),
    ("cls_wind_stocks", "plate_code"),
    ("diagnostics", ""),
    ("em_change_detail", "code market date=null"),
    (
        "em_changes",
        "change_type=\"8201\" filter_st=true limit=200",
    ),
    ("em_index_quotes", "all=false"),
    ("em_sector_stocks", "sector_code"),
    ("em_sectors", "sector_type=\"industry\""),
    ("em_stock_belongs", "stock_codes"),
    ("emotion", ""),
    ("emotion_kph", "date=null"),
    ("hot_rank", "limit=100"),
    ("kph_limit_history", "date=null kind=\"limit_up\" limit=50"),
    ("kph_limit_ladder", "date=null"),
    ("kph_limit_resumption", "date=null st=100 page=1"),
    ("kph_market_review", "date=null st=30 page=1"),
    (
        "kph_sector_ranking",
        "date=null zs_type=\"industry\" limit=50",
    ),
    ("kph_sector_stocks", "plate_id date=null"),
    ("limit_down_pool", "date=null"),
    ("limit_up_pool", "date=null"),
    ("sector_heat", ""),
    ("sector_rotation", "days=4"),
    ("wencai_query", "query page=1 perpage=50"),
    ("yesterday_limit_up", "date=null"),
    ("zt_reasons", ""),
];

pub(super) fn methods() -> impl Iterator<Item = &'static str> {
    SIGNATURES
        .iter()
        .flat_map(|(names, _)| names.split_whitespace())
}

pub(super) fn call(market: Option<&MarketClient>, method: &str, params: Value) -> Result<Value> {
    let client =
        market.ok_or_else(|| RpcError::internal("market radar client is not configured"))?;
    let options = OperationOptions::default();
    match method {
        "diagnostics" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(diagnostics_json(&client.diagnostics()?))
        }
        "em_index_quotes" => {
            let args = Arguments::bind(params, &["all"])?;
            let all = args.default::<bool>("all", false)?;
            Ok(client.em_index_quotes(all, &options)?)
        }
        "em_sector_stocks" => {
            let args = Arguments::bind(params, &["sector_code"])?;
            let sector_code = args.get::<String>("sector_code")?;
            Ok(client.em_sector_stocks(&sector_code, &options)?)
        }
        "em_sectors" => {
            let args = Arguments::bind(params, &["sector_type"])?;
            let sector_type = args.optional::<String>("sector_type")?;
            Ok(client.em_sectors(sector_type.as_deref(), &options)?)
        }
        "em_stock_belongs" => {
            let args = Arguments::bind(params, &["stock_codes"])?;
            let stock_codes = args.get::<String>("stock_codes")?;
            Ok(client.em_stock_belongs(&stock_codes, &options)?)
        }
        "emotion" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(client.emotion(&options)?)
        }
        "sector_heat" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(client.sector_heat(&options)?)
        }
        "sector_rotation" => {
            let args = Arguments::bind(params, &["days"])?;
            let days = args.optional::<u32>("days")?.unwrap_or(4);
            Ok(client.sector_rotation(days, &options)?)
        }
        "limit_up_pool" => {
            let args = Arguments::bind(params, &["date"])?;
            let date = args.optional::<String>("date")?;
            Ok(client.limit_up_pool(date.as_deref(), &options)?)
        }
        "limit_down_pool" => {
            let args = Arguments::bind(params, &["date"])?;
            let date = args.optional::<String>("date")?;
            Ok(client.limit_down_pool(date.as_deref(), &options)?)
        }
        "yesterday_limit_up" => {
            let args = Arguments::bind(params, &["date"])?;
            let date = args.optional::<String>("date")?;
            Ok(client.yesterday_limit_up(date.as_deref(), &options)?)
        }
        "hot_rank" => {
            let args = Arguments::bind(params, &["limit"])?;
            let limit = args.optional::<u32>("limit")?.unwrap_or(100);
            Ok(client.hot_rank(limit, &options)?)
        }
        "zt_reasons" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(client.zt_reasons(&options)?)
        }
        "emotion_kph" => {
            let args = Arguments::bind(params, &["date"])?;
            let date = args.optional::<String>("date")?;
            Ok(client.emotion_kph(date.as_deref(), &options)?)
        }
        "kph_sector_ranking" => {
            let args = Arguments::bind(params, &["date", "zs_type", "limit"])?;
            let date = args.optional::<String>("date")?;
            let zs_type = args.optional::<String>("zs_type")?;
            let limit = args.default::<u32>("limit", 50)?;
            Ok(client.kph_sector_ranking(date.as_deref(), zs_type.as_deref(), limit, &options)?)
        }
        "kph_sector_stocks" => {
            let args = Arguments::bind(params, &["plate_id", "date"])?;
            let plate_id = args.get::<String>("plate_id")?;
            let date = args.optional::<String>("date")?;
            Ok(client.kph_sector_stocks(&plate_id, date.as_deref(), &options)?)
        }
        "kph_limit_history" => {
            let args = Arguments::bind(params, &["date", "kind", "limit"])?;
            let date = args.optional::<String>("date")?;
            let kind = args.optional::<String>("kind")?;
            let limit = args.default::<u32>("limit", 50)?;
            Ok(client.kph_limit_history(date.as_deref(), kind.as_deref(), limit, &options)?)
        }
        "kph_limit_ladder" => {
            let args = Arguments::bind(params, &["date"])?;
            let date = args.optional::<String>("date")?;
            Ok(client.kph_limit_ladder(date.as_deref(), &options)?)
        }
        "kph_market_review" => {
            let args = Arguments::bind(params, &["date", "st", "page"])?;
            let date = args.optional::<String>("date")?;
            let st = args.default::<u32>("st", 30)?;
            let page = args.default::<u32>("page", 1)?;
            Ok(client.kph_market_review(date.as_deref(), st, page, &options)?)
        }
        "kph_limit_resumption" => {
            let args = Arguments::bind(params, &["date", "st", "page"])?;
            let date = args.optional::<String>("date")?;
            let st = args.default::<u32>("st", 100)?;
            let page = args.default::<u32>("page", 1)?;
            Ok(client.kph_limit_resumption(date.as_deref(), st, page, &options)?)
        }
        "cls_sector_industry" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(client.cls_sector_industry(&options)?)
        }
        "cls_stock_kline" => {
            let args = Arguments::bind(params, &["stock_code", "kline_type", "limit", "offset"])?;
            let stock_code = args.get::<String>("stock_code")?;
            let kline_type = args.optional::<String>("kline_type")?;
            let limit = args.default::<u32>("limit", 50)?;
            let offset = args.default::<u32>("offset", 0)?;
            Ok(client.cls_stock_kline(
                &stock_code,
                kline_type.as_deref(),
                limit,
                offset,
                &options,
            )?)
        }
        "cls_stock_timeline" => {
            let args = Arguments::bind(params, &["stock_code"])?;
            let stock_code = args.get::<String>("stock_code")?;
            Ok(client.cls_stock_timeline(&stock_code, &options)?)
        }
        "cls_wind" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(client.cls_wind(&options)?)
        }
        "cls_wind_stocks" => {
            let args = Arguments::bind(params, &["plate_code"])?;
            let plate_code = args.get::<String>("plate_code")?;
            Ok(client.cls_wind_stocks(&plate_code, &options)?)
        }
        "cls_mainline" => {
            let _ = Arguments::bind(params, &[])?;
            Ok(client.cls_mainline(&options)?)
        }
        "em_changes" => {
            let args = Arguments::bind(params, &["change_type", "filter_st", "limit"])?;
            let change_type = args.optional::<String>("change_type")?;
            let filter_st = args.default::<bool>("filter_st", true)?;
            let limit = args.default::<u32>("limit", 200)?;
            Ok(client.em_changes(change_type.as_deref(), filter_st, limit, &options)?)
        }
        "em_change_detail" => {
            let args = Arguments::bind(params, &["code", "market", "date"])?;
            let code = args.get::<String>("code")?;
            let market = args.get::<String>("market")?;
            let date = args.optional::<String>("date")?;
            Ok(client.em_change_detail(&code, &market, date.as_deref(), &options)?)
        }
        "wencai_query" => {
            let args = Arguments::bind(params, &["query", "page", "perpage"])?;
            let query = args.get::<String>("query")?;
            let page = args.default::<u32>("page", 1)?;
            let perpage = args.default::<u32>("perpage", 50)?;
            Ok(client.wencai_query(&query, page, perpage, &options)?)
        }

        _ => Err(RpcError::unknown(&format!("market.{method}"))),
    }
}

fn diagnostics_json(diagnostics: &etdx::market::MarketDiagnostics) -> Value {
    json!({
        "min_interval_ms": diagnostics.min_interval_ms,
        "jitter_percent": diagnostics.jitter_percent,
        "max_retries": diagnostics.max_retries,
        "retry_base_delay_ms": diagnostics.retry_base_delay_ms,
        "cooldown_ms": diagnostics.cooldown_ms,
        "completed_requests": diagnostics.completed_requests,
        "retries": diagnostics.retries,
        "consecutive_failures": diagnostics.consecutive_failures,
        "cooldown_remaining_ms": diagnostics.cooldown_remaining_ms,
        "global_cooldown_remaining_ms": diagnostics.global_cooldown_remaining_ms,
        "upstream_cooldowns": diagnostics
            .upstream_cooldowns
            .iter()
            .map(|item| {
                json!({
                    "upstream": item.upstream,
                    "remaining_ms": item.remaining_ms,
                })
            })
            .collect::<Vec<_>>(),
        "last_success_at": diagnostics.last_success_at,
        "last_error_at": diagnostics.last_error_at,
        "last_error": diagnostics.last_error,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn rejects_unknown_method_and_missing_client() {
        let error = call(None, "emotion", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let client = MarketClient::builder().build().unwrap();
        let error = call(Some(&client), "other", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::NOT_FOUND);
    }
}
