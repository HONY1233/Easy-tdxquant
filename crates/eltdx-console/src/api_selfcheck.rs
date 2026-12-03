//! 自检与一键修复。
//!
//! 只做两类事：报告“现在哪里不对劲”，以及执行安全、可回退的修复动作
//! （重连数据源、清缓存、立即备份）。不重启进程、不动采集任务，避免误点
//! 一下就把正在跑的东西打断。

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::server::{audit, require_actor, ApiError, ConsoleState};

/// 数据源探测的上限；超过就当作“连不上”，不让自检本身卡住页面。
const GATEWAY_TIMEOUT: Duration = Duration::from_secs(6);
/// 超过这个天数没有备份就提醒一次。
const BACKUP_STALE_DAYS: u64 = 7;

pub fn routes() -> Router<Arc<ConsoleState>> {
    Router::new()
        .route("/api/selfcheck", get(check))
        .route("/api/selfcheck/fix", post(fix))
}

async fn check(State(state): State<Arc<ConsoleState>>) -> Response {
    let store = state.store_handle();
    let writable = tokio::task::spawn_blocking(move || store.probe_writable()).await;

    let db = match writable {
        Ok(Ok(())) => json!({
            "id": "db",
            "label": "数据库",
            "status": "ok",
            "detail": "可读可写",
            "hint": null,
            "fix": null,
        }),
        Ok(Err(error)) => json!({
            "id": "db",
            "label": "数据库",
            "status": "fail",
            "detail": format!("不可写：{error}"),
            "hint": "检查磁盘空间与文件权限后重启控制台",
            "fix": null,
        }),
        Err(error) => json!({
            "id": "db",
            "label": "数据库",
            "status": "fail",
            "detail": format!("检查失败：{error}"),
            "hint": "重启控制台后重试",
            "fix": null,
        }),
    };

    let ping = tokio::time::timeout(GATEWAY_TIMEOUT, state.gateway().call("ping", json!({}))).await;
    let gateway = match ping {
        Ok(Ok(_)) => json!({
            "id": "gateway",
            "label": "数据源",
            "status": "ok",
            "detail": "连接正常",
            "hint": null,
            "fix": null,
        }),
        Ok(Err(error)) => json!({
            "id": "gateway",
            "label": "数据源",
            "status": "fail",
            "detail": format!("连接失败：{error}"),
            "hint": "确认网络可用后点「重试连接」",
            "fix": "gateway",
        }),
        Err(_) => json!({
            "id": "gateway",
            "label": "数据源",
            "status": "fail",
            "detail": "连接超时",
            "hint": "确认网络可用后点「重试连接」",
            "fix": "gateway",
        }),
    };

    let backup = backup_check(state.store().path());
    let items = vec![db, gateway, backup];
    let ok = items
        .iter()
        .all(|item| item["status"].as_str() != Some("fail"));

    Json(json!({
        "ok": ok,
        "checked_at": crate::clock::format_iso_utc(crate::clock::now_epoch()),
        "items": items,
    }))
    .into_response()
}

fn backup_check(db: &std::path::Path) -> serde_json::Value {
    let directory = crate::api_ops::backups_dir(db);
    let latest = std::fs::read_dir(&directory)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max();
    let Some(latest) = latest else {
        return json!({
            "id": "backup",
            "label": "备份",
            "status": "warn",
            "detail": "还没有备份",
            "hint": "先备份一份，误删或恢复时有退路",
            "fix": "backup",
        });
    };
    let age_days = SystemTime::now()
        .duration_since(latest)
        .map(|age| age.as_secs() / 86_400)
        .unwrap_or(0);
    if age_days > BACKUP_STALE_DAYS {
        json!({
            "id": "backup",
            "label": "备份",
            "status": "warn",
            "detail": format!("最近一份备份在 {age_days} 天前"),
            "hint": "点「立即备份」更新一份",
            "fix": "backup",
        })
    } else {
        let stamp = latest
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or(0);
        json!({
            "id": "backup",
            "label": "备份",
            "status": "ok",
            "detail": format!("最近备份 {age_days} 天前"),
            "hint": null,
            "fix": null,
            "modified": stamp,
        })
    }
}

#[derive(Debug, Deserialize)]
struct FixRequest {
    action: String,
}

async fn fix(State(state): State<Arc<ConsoleState>>, Json(body): Json<FixRequest>) -> Response {
    let action = body.action.trim().to_owned();
    let result = match action.as_str() {
        "gateway" => tokio::time::timeout(GATEWAY_TIMEOUT, state.gateway().call("ping", json!({})))
            .await
            .map_err(|_| {
                ApiError::new(StatusCode::BAD_GATEWAY, "gateway_timeout", "数据源连接超时")
                    .with_hint("检查网络或稍后重试")
            })
            .and_then(|value| {
                value.map_err(|error| {
                    ApiError::new(StatusCode::BAD_GATEWAY, "gateway_error", error.to_string())
                        .with_hint("检查网络或稍后重试")
                })
            })
            .map(|_| json!({ "action": "gateway", "ok": true, "message": "数据源连接正常" })),
        "clear_cache" => state
            .gateway()
            .call("clear_cache", json!({}))
            .await
            .map(|_| json!({ "action": "clear_cache", "ok": true, "message": "缓存已清除" }))
            .map_err(|error| {
                ApiError::new(StatusCode::BAD_GATEWAY, "gateway_error", error.to_string())
                    .with_hint("稍后重试；持续失败请重启控制台")
            }),
        "backup" => create_backup(&state).await,
        _ => Err(ApiError::bad_request(format!(
            "未知的自检修复动作：{action}；可用：gateway、clear_cache、backup"
        ))),
    };
    match result {
        Ok(payload) => {
            audit(
                &state,
                &require_actor(),
                "selfcheck.fix",
                &action,
                payload.clone(),
                None,
            );
            Json(payload).into_response()
        }
        Err(error) => error.into_response(),
    }
}

async fn create_backup(state: &ConsoleState) -> Result<serde_json::Value, ApiError> {
    let target = crate::api_ops::backups_dir(state.store().path())
        .join(format!("console-{}.db", crate::clock::now_epoch()));
    let store = state.store_handle();
    let write_to = target.clone();
    tokio::task::spawn_blocking(move || store.backup_to(&write_to))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(json!({
        "action": "backup",
        "ok": true,
        "message": format!("已备份 {}", target.display()),
    }))
}
