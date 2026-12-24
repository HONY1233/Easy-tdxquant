//! Optional OpenAI-compatible model adapter for the decision console.
//!
//! The local console is deterministic by default. When an operator explicitly
//! enables `decision.llm.enabled` and configures a compatible endpoint, this
//! module can call that endpoint for research drafts and read-only Q&A. The
//! API key is never stored in SQLite or returned by the console: it is read
//! from `ETDX_LLM_API_KEY` (or the process environment supplied by the
//! operator's ignored `.env`).
//!
//! Every call is paced by [`LlmRateLimiter`] and reuses the F10 transport's
//! bounded TLS/DNS/proxy/timeout stack. Model output is only accepted after
//! the caller validates citations and policy; this module never mutates facts,
//! rules, parameters, gates or orders.

use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use etdx::f10::{F10Client, Header, ProxyUrl};
use etdx::{Error, ErrorKind, OperationOptions};
use etdx_store::{LlmUsage, NewLlmCallLog, Store};
use serde_json::{json, Value};

use crate::clock::{format_iso_utc, now_epoch, shanghai_day_start};
use crate::server::ApiError;

pub const PROVIDER: &str = "openai_compatible";
pub const API_KEY_ENV: &str = "ETDX_LLM_API_KEY";
pub const BASE_URL_ENV: &str = "ETDX_LLM_BASE_URL";
pub const MODEL_ENV: &str = "ETDX_LLM_MODEL";
pub const PROMPT_VERSION: &str = "2026-12-23.1";

const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct LlmConfig {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub timeout: Duration,
    pub max_tokens: u32,
    pub min_interval: Duration,
    pub max_retries: u32,
    pub proxy: Option<String>,
    pub api_key: Option<String>,
    pub daily_call_limit: i64,
    pub daily_token_limit: i64,
    pub cooldown_seconds: u64,
    pub context_max_chars: usize,
    pub news_max_items: usize,
}

impl LlmConfig {
    pub fn from_store(store: &Store) -> Self {
        let setting = |key: &str| {
            store
                .get_setting(key)
                .ok()
                .flatten()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let env_value = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let base_url = setting("decision.llm.base_url")
            .or_else(|| env_value(BASE_URL_ENV))
            .unwrap_or_default();
        let model = setting("decision.llm.model")
            .or_else(|| env_value(MODEL_ENV))
            .unwrap_or_default();
        let timeout_ms = store
            .get_setting("decision.llm.timeout_ms")
            .ok()
            .flatten()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(120_000)
            .clamp(3_000, 120_000);
        let max_tokens = store
            .get_setting("decision.llm.max_tokens")
            .ok()
            .flatten()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(8192)
            .clamp(128, 16_384);
        let min_interval_ms = store
            .get_setting("decision.llm.min_interval_ms")
            .ok()
            .flatten()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(1200)
            .clamp(500, 60_000);
        let max_retries = store
            .get_setting("decision.llm.max_retries")
            .ok()
            .flatten()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .min(3);
        let proxy = setting("decision.llm.proxy");
        let enabled = store
            .get_setting("decision.llm.enabled")
            .ok()
            .flatten()
            .is_some_and(|value| value == "true");
        let int_setting = |key: &str, default: i64| {
            store
                .get_setting(key)
                .ok()
                .flatten()
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(default)
        };
        let daily_call_limit = int_setting("decision.llm.daily_call_limit", 100).clamp(1, 10_000);
        let daily_token_limit =
            int_setting("decision.llm.daily_token_limit", 1_000_000).clamp(1, 100_000_000);
        let cooldown_seconds =
            int_setting("decision.llm.cooldown_seconds", 60).clamp(5, 3_600) as u64;
        let context_max_chars =
            int_setting("decision.llm.context_max_chars", 6_000).clamp(500, 20_000) as usize;
        let news_max_items = int_setting("decision.llm.news_max_items", 8).clamp(1, 30) as usize;
        Self {
            enabled,
            base_url,
            model,
            timeout: Duration::from_millis(timeout_ms),
            max_tokens,
            min_interval: Duration::from_millis(min_interval_ms),
            max_retries,
            proxy,
            api_key: env_value(API_KEY_ENV),
            daily_call_limit,
            daily_token_limit,
            cooldown_seconds,
            context_max_chars,
            news_max_items,
        }
    }

    pub fn readiness(&self) -> Result<(), LlmError> {
        if !self.enabled {
            return Err(LlmError::Disabled);
        }
        if self.base_url.is_empty() {
            return Err(LlmError::NotConfigured(
                "未配置 decision.llm.base_url".to_owned(),
            ));
        }
        if self.model.is_empty() {
            return Err(LlmError::NotConfigured(
                "未配置 decision.llm.model".to_owned(),
            ));
        }
        if self.api_key.is_none() {
            return Err(LlmError::NotConfigured(format!(
                "未配置环境变量 {API_KEY_ENV}"
            )));
        }
        etdx::f10::validate_http_url(&self.base_url)
            .map_err(|error| LlmError::InvalidConfig(format!("模型地址无效：{error}")))?;
        if let Some(proxy) = self.proxy.as_deref() {
            ProxyUrl::new(proxy)
                .map_err(|error| LlmError::InvalidConfig(format!("代理地址无效：{error}")))?;
        }
        Ok(())
    }

    pub fn status(&self) -> Value {
        let readiness = self.readiness();
        json!({
            "provider": PROVIDER,
            "enabled": self.enabled,
            "ready": readiness.is_ok(),
            "base_url": self.base_url,
            "model": self.model,
            "api_key_env": API_KEY_ENV,
            "api_key_configured": self.api_key.is_some(),
            "timeout_ms": self.timeout.as_millis() as u64,
            "max_tokens": self.max_tokens,
            "min_interval_ms": self.min_interval.as_millis() as u64,
            "max_retries": self.max_retries,
            "proxy_configured": self.proxy.is_some(),
            "daily_call_limit": self.daily_call_limit,
            "daily_token_limit": self.daily_token_limit,
            "cooldown_seconds": self.cooldown_seconds,
            "context_max_chars": self.context_max_chars,
            "news_max_items": self.news_max_items,
            "prompt_version": PROMPT_VERSION,
            "error": readiness.err().map(|error| error.message()),
            "boundary": "外部模型只用于解释/问答/简报增强；输出必须通过引用与政策校验，不改事实、规则、参数、门控，不下单。",
        })
    }

    pub fn status_with_usage(&self, usage: LlmUsage, cooldown_remaining_seconds: u64) -> Value {
        let mut status = self.status();
        if let Some(object) = status.as_object_mut() {
            object.insert(
                "usage_today".to_owned(),
                json!({
                    "calls": usage.calls,
                    "prompt_tokens": usage.prompt_tokens,
                    "completion_tokens": usage.completion_tokens,
                    "total_tokens": usage.total_tokens,
                    "daily_call_limit": self.daily_call_limit,
                    "daily_token_limit": self.daily_token_limit,
                }),
            );
            object.insert(
                "cooldown_remaining_seconds".to_owned(),
                json!(cooldown_remaining_seconds),
            );
            object.insert(
                "budget_exhausted".to_owned(),
                json!(
                    usage.calls >= self.daily_call_limit
                        || usage.total_tokens >= self.daily_token_limit
                ),
            );
        }
        status
    }
}

#[derive(Debug, Clone)]
pub enum LlmError {
    Disabled,
    NotConfigured(String),
    InvalidConfig(String),
    Cooldown {
        seconds: u64,
    },
    DailyLimit {
        kind: &'static str,
        limit: i64,
    },
    ContextRequiresExternal,
    ContextTooLarge {
        chars: usize,
        max: usize,
    },
    RateLimited {
        retry_after_seconds: Option<u64>,
    },
    Upstream {
        status: Option<u16>,
        message: String,
    },
    Timeout(String),
    Request(String),
    Cancelled(String),
    InvalidResponse(String),
    Policy(String),
}

impl LlmError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "llm_disabled",
            Self::NotConfigured(_) => "llm_not_configured",
            Self::InvalidConfig(_) => "llm_invalid_config",
            Self::Cooldown { .. } => "llm_cooldown",
            Self::DailyLimit { .. } => "llm_daily_limit",
            Self::ContextRequiresExternal => "llm_context_requires_external",
            Self::ContextTooLarge { .. } => "llm_context_too_large",
            Self::RateLimited { .. } => "llm_rate_limited",
            Self::Upstream { .. } | Self::Request(_) => "llm_upstream_error",
            Self::Timeout(_) => "llm_timeout",
            Self::Cancelled(_) => "llm_cancelled",
            Self::InvalidResponse(_) => "llm_invalid_response",
            Self::Policy(_) => "llm_policy_rejected",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Disabled => "LLM 增强未启用".to_owned(),
            Self::NotConfigured(message) | Self::InvalidConfig(message) => message.clone(),
            Self::Cooldown { seconds } => format!("模型调用冷却中，请 {seconds} 秒后再试"),
            Self::DailyLimit { kind, limit } => match *kind {
                "calls" => format!("今日模型调用次数已达上限（{limit} 次）"),
                _ => format!("今日模型 token 用量已达上限（{limit} tokens）"),
            },
            Self::ContextRequiresExternal => {
                "新闻/市场雷达/个股上下文只能与外部模型 provider 一起使用".to_owned()
            }
            Self::ContextTooLarge { chars, max } => {
                format!(
                    "模型上下文过长（{chars} 字符，上限 {max}）；请减少新闻条数或关闭部分上下文"
                )
            }
            Self::RateLimited {
                retry_after_seconds,
            } => retry_after_seconds.map_or_else(
                || "模型服务返回限流（429），请稍后再试".to_owned(),
                |seconds| format!("模型服务返回限流（429），请 {seconds} 秒后再试"),
            ),
            Self::Upstream { status, message } => match status {
                Some(status) => format!("模型服务返回 HTTP {status}：{message}"),
                None => format!("模型服务调用失败：{message}"),
            },
            Self::Timeout(message) => format!("模型服务请求超时：{message}"),
            Self::Request(message) => format!("模型服务请求失败：{message}"),
            Self::Cancelled(message) => format!("模型流式调用已取消：{message}"),
            Self::InvalidResponse(message) => format!("模型返回内容无法解析：{message}"),
            Self::Policy(message) => format!("模型输出未通过引用或政策校验：{message}"),
        }
    }

    pub fn into_api_error(self) -> ApiError {
        match self {
            Self::Disabled => {
                ApiError::new(StatusCode::BAD_REQUEST, "llm_disabled", self.message())
                    .with_hint("请在「设置 → LLM 增强」开启并配置 OpenAI 兼容端点")
            }
            Self::NotConfigured(_) => ApiError::new(
                StatusCode::BAD_REQUEST,
                "llm_not_configured",
                self.message(),
            )
            .with_hint("请检查「设置 → LLM 增强」的模型地址、模型名与环境变量 ETDX_LLM_API_KEY"),
            Self::InvalidConfig(_) => ApiError::new(
                StatusCode::BAD_REQUEST,
                "llm_invalid_config",
                self.message(),
            )
            .with_hint("请检查「设置 → LLM 增强」的模型地址、模型名与代理"),
            Self::Cooldown { .. } => ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "llm_cooldown",
                self.message(),
            )
            .with_hint("模型刚返回限流或失败，控制台进入短冷却；请等待冷却结束后再试"),
            Self::DailyLimit { .. } => ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "llm_daily_limit",
                self.message(),
            )
            .with_hint("今日模型预算已用尽；可在设置中调整预算或明日再试"),
            Self::ContextRequiresExternal => ApiError::new(
                StatusCode::BAD_REQUEST,
                "llm_context_requires_external",
                self.message(),
            )
            .with_hint("本地确定性模式不读取新闻/市场雷达/个股上下文；请改用外部模型 provider"),
            Self::ContextTooLarge { .. } => ApiError::new(
                StatusCode::BAD_REQUEST,
                "llm_context_too_large",
                self.message(),
            )
            .with_hint("请减少 news_max_items、关闭部分上下文或提高 context_max_chars"),
            Self::RateLimited { .. } => ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "llm_rate_limited",
                self.message(),
            )
            .with_hint("控制台已按最小间隔限流；请等待服务端限流窗口结束后再试"),
            Self::Timeout(_) => {
                ApiError::new(StatusCode::GATEWAY_TIMEOUT, "llm_timeout", self.message())
            }
            Self::Cancelled(_) => {
                ApiError::new(StatusCode::REQUEST_TIMEOUT, "llm_cancelled", self.message())
            }
            Self::Upstream { .. } | Self::Request(_) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "llm_upstream_error",
                self.message(),
            )
            .with_hint("请检查模型地址、网络/代理与 API Key；不要把密钥写入数据库或日志"),
            Self::InvalidResponse(_) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "llm_invalid_response",
                self.message(),
            )
            .with_hint("模型需返回完整 JSON 对象；推理/多角色场景建议将最大输出 tokens 设为 8192，仍失败可更换模型"),
            Self::Policy(_) => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "llm_policy_rejected",
                self.message(),
            )
            .with_hint("模型输出含未授权引用或交易指令措辞，已拒绝落库/返回"),
        }
    }
}

/// Serializes outbound model calls with a minimum interval. Clones are not
/// independent: the console keeps one limiter for all research/Q&A calls.
#[derive(Clone, Default)]
pub struct LlmRateLimiter {
    next_allowed: Arc<Mutex<Option<Instant>>>,
}

impl LlmRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn wait(&self, interval: Duration) {
        if interval.is_zero() {
            return;
        }
        let now = Instant::now();
        let wait = {
            let mut next = self
                .next_allowed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let wait = next.map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
            let slot = now + wait;
            *next = Some(slot + interval);
            wait
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmChatResult {
    pub value: Value,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

/// Shared runtime for optional external model calls: pacing, cooldown, daily
/// call/token budgets and metadata-only usage logging.
#[derive(Clone, Default)]
pub struct LlmService {
    limiter: LlmRateLimiter,
    cooldown_until: Arc<Mutex<Option<Instant>>>,
}

impl LlmService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn limiter(&self) -> LlmRateLimiter {
        self.limiter.clone()
    }

    pub fn cooldown_remaining_seconds(&self) -> u64 {
        let Ok(guard) = self.cooldown_until.lock() else {
            return 0;
        };
        guard
            .map(|until| until.saturating_duration_since(Instant::now()).as_secs())
            .filter(|seconds| *seconds > 0)
            .unwrap_or(0)
    }

    fn set_cooldown(&self, seconds: u64) {
        if seconds == 0 {
            return;
        }
        if let Ok(mut guard) = self.cooldown_until.lock() {
            *guard = Some(Instant::now() + Duration::from_secs(seconds));
        }
    }

    fn clear_expired_cooldown(&self) {
        if let Ok(mut guard) = self.cooldown_until.lock() {
            if guard.is_some_and(|until| until <= Instant::now()) {
                *guard = None;
            }
        }
    }

    pub fn status(&self, store: &Store) -> Value {
        let config = LlmConfig::from_store(store);
        let usage = store
            .llm_usage_since(&today_start_iso())
            .unwrap_or_default();
        config.status_with_usage(usage, self.cooldown_remaining_seconds())
    }

    fn check_call(&self, store: &Store, config: &LlmConfig) -> Result<(), LlmError> {
        config.readiness()?;
        self.clear_expired_cooldown();
        let remaining = self.cooldown_remaining_seconds();
        if remaining > 0 {
            return Err(LlmError::Cooldown { seconds: remaining });
        }
        let usage = store
            .llm_usage_since(&today_start_iso())
            .unwrap_or_default();
        if usage.calls >= config.daily_call_limit {
            return Err(LlmError::DailyLimit {
                kind: "calls",
                limit: config.daily_call_limit,
            });
        }
        if usage.total_tokens >= config.daily_token_limit {
            return Err(LlmError::DailyLimit {
                kind: "tokens",
                limit: config.daily_token_limit,
            });
        }
        Ok(())
    }

    fn record_success(
        &self,
        store: &Store,
        config: &LlmConfig,
        task: &str,
        response: &LlmChatResult,
        duration_ms: i64,
    ) {
        let entry = NewLlmCallLog {
            task: task.to_owned(),
            provider: PROVIDER.to_owned(),
            model: config.model.clone(),
            prompt_version: PROMPT_VERSION.to_owned(),
            status: "ok".to_owned(),
            error_code: None,
            prompt_tokens: response.prompt_tokens,
            completion_tokens: response.completion_tokens,
            total_tokens: response.total_tokens,
            duration_ms,
            created_at: format_iso_utc(now_epoch()),
        };
        let _ = store.insert_llm_call_log(&entry);
    }

    fn record_error(
        &self,
        store: &Store,
        config: &LlmConfig,
        task: &str,
        error: &LlmError,
        duration_ms: i64,
    ) {
        let entry = NewLlmCallLog {
            task: task.to_owned(),
            provider: PROVIDER.to_owned(),
            model: config.model.clone(),
            prompt_version: PROMPT_VERSION.to_owned(),
            status: "error".to_owned(),
            error_code: Some(error.code().to_owned()),
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            duration_ms,
            created_at: format_iso_utc(now_epoch()),
        };
        let _ = store.insert_llm_call_log(&entry);
        if should_cool_down(error) {
            self.set_cooldown(config.cooldown_seconds);
        }
    }

    /// Runs one JSON-mode model call with cooldown, daily budget and logging.
    /// Logs metadata only; prompt, key and response text never touch SQLite.
    pub fn chat_json(
        &self,
        store: &Store,
        config: &LlmConfig,
        task: &str,
        system: &str,
        user: &str,
    ) -> Result<Value, LlmError> {
        self.check_call(store, config)?;
        let started = Instant::now();
        let client = LlmClient::new(config, &self.limiter);
        let result = client.chat_json_with_usage(system, user);
        let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        match result {
            Ok(response) => {
                self.record_success(store, config, task, &response, duration_ms);
                Ok(response.value)
            }
            Err(error) => {
                self.record_error(store, config, task, &error, duration_ms);
                Err(error)
            }
        }
    }

    /// Runs one streaming JSON-mode model call. `on_delta` receives raw model
    /// content chunks for an explicitly unvalidated preview; the returned
    /// value is still parsed and validated by the caller before display or
    /// persistence. Budgets, cooldown, pacing and metadata logging match
    /// [`Self::chat_json`].
    pub fn chat_json_stream(
        &self,
        store: &Store,
        config: &LlmConfig,
        task: &str,
        system: &str,
        user: &str,
        on_delta: LlmDeltaCallback,
    ) -> Result<Value, LlmError> {
        self.check_call(store, config)?;
        let started = Instant::now();
        let client = LlmClient::new(config, &self.limiter);
        let result = client.chat_json_stream_with_usage(system, user, on_delta);
        let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        match result {
            Ok(response) => {
                self.record_success(store, config, task, &response, duration_ms);
                Ok(response.value)
            }
            Err(error) => {
                self.record_error(store, config, task, &error, duration_ms);
                Err(error)
            }
        }
    }
}

fn should_cool_down(error: &LlmError) -> bool {
    match error {
        LlmError::RateLimited { .. } | LlmError::Timeout(_) | LlmError::Request(_) => true,
        LlmError::Upstream { status, .. } => status.is_none_or(|code| code == 429 || code >= 500),
        _ => false,
    }
}

fn today_start_iso() -> String {
    format_iso_utc(shanghai_day_start(now_epoch()))
}

pub type LlmDeltaCallback = Box<dyn FnMut(&str) -> bool + Send>;

pub struct LlmClient<'a> {
    config: &'a LlmConfig,
    limiter: &'a LlmRateLimiter,
}

impl<'a> LlmClient<'a> {
    pub fn new(config: &'a LlmConfig, limiter: &'a LlmRateLimiter) -> Self {
        Self { config, limiter }
    }

    pub fn model(&self) -> &str {
        &self.config.model
    }

    pub fn max_tokens(&self) -> u32 {
        self.config.max_tokens
    }

    /// Calls `/chat/completions`, expects a JSON object in the assistant
    /// message, and returns it. Retries only 429/5xx/transport failures.
    pub fn chat_json(&self, system: &str, user: &str) -> Result<Value, LlmError> {
        self.chat_json_with_usage(system, user)
            .map(|result| result.value)
    }

    /// Same as [`Self::chat_json`], also returning token usage reported by the
    /// OpenAI-compatible response when present.
    pub fn chat_json_with_usage(
        &self,
        system: &str,
        user: &str,
    ) -> Result<LlmChatResult, LlmError> {
        self.config.readiness()?;
        let endpoint = endpoint_url(&self.config.base_url)?;
        let transport = self.build_transport()?;
        let payload = json!({
            "model": self.config.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "temperature": 0.2,
            "max_tokens": self.config.max_tokens,
            "stream": false,
        });
        let body = serde_json::to_vec(&payload)
            .map_err(|error| LlmError::Request(format!("请求序列化失败：{error}")))?;
        let mut attempt = 0_u32;
        loop {
            self.limiter.wait(self.config.min_interval);
            let options = OperationOptions::default().with_timeout(self.config.timeout);
            match transport.post_http(&endpoint, body.clone(), &options) {
                Ok(bytes) => {
                    let value: Value = serde_json::from_slice(&bytes).map_err(|error| {
                        LlmError::InvalidResponse(format!("响应不是 JSON：{error}"))
                    })?;
                    let usage = extract_usage(&value);
                    let truncated = finish_reason(&value) == Some("length");
                    let content = extract_content(&value);
                    let parsed = match content {
                        Some(content) if !content.trim().is_empty() => {
                            match parse_json_content(&content) {
                                Ok(parsed) => parsed,
                                Err(_) if truncated => {
                                    return Err(truncated_output_error(self.config.max_tokens));
                                }
                                Err(error) => return Err(error),
                            }
                        }
                        _ if truncated => {
                            return Err(truncated_output_error(self.config.max_tokens));
                        }
                        _ if has_reasoning_content(&value) => {
                            return Err(LlmError::InvalidResponse(
                                "模型只返回了 reasoning_content，未形成最终 content；请提高 decision.llm.max_tokens（推理/多角色场景建议 8192）或更换模型"
                                    .to_owned(),
                            ));
                        }
                        Some(_) => {
                            return Err(LlmError::InvalidResponse("模型返回空内容".to_owned()));
                        }
                        None => {
                            return Err(LlmError::InvalidResponse(
                                "响应缺少 choices[0].message.content".to_owned(),
                            ));
                        }
                    };
                    return Ok(LlmChatResult {
                        value: parsed,
                        prompt_tokens: usage.0,
                        completion_tokens: usage.1,
                        total_tokens: usage.2,
                    });
                }
                Err(error) => {
                    let mapped = map_transport_error(&error);
                    if attempt >= self.config.max_retries || !retryable(&error) {
                        return Err(mapped);
                    }
                    let delay = retry_delay(&error, attempt);
                    if delay > Duration::from_secs(30) {
                        return Err(mapped);
                    }
                    attempt += 1;
                    std::thread::sleep(delay);
                }
            }
        }
    }

    /// Calls `/chat/completions` with `stream: true`, parses OpenAI-style SSE
    /// `data:` events, forwards raw content chunks to `on_delta`, and returns
    /// the accumulated JSON object plus token usage when reported.
    pub fn chat_json_stream_with_usage(
        &self,
        system: &str,
        user: &str,
        on_delta: LlmDeltaCallback,
    ) -> Result<LlmChatResult, LlmError> {
        self.config.readiness()?;
        let endpoint = endpoint_url(&self.config.base_url)?;
        let transport = self.build_transport_for_stream()?;
        let payload = json!({
            "model": self.config.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "temperature": 0.2,
            "max_tokens": self.config.max_tokens,
            "stream": true,
        });
        let body = serde_json::to_vec(&payload)
            .map_err(|error| LlmError::Request(format!("请求序列化失败：{error}")))?;
        let on_delta = Arc::new(Mutex::new(on_delta));
        let mut attempt = 0_u32;
        loop {
            self.limiter.wait(self.config.min_interval);
            let state = Arc::new(Mutex::new(StreamState::default()));
            let state_for_callback = Arc::clone(&state);
            let delta_for_callback = Arc::clone(&on_delta);
            let options = OperationOptions::default().with_timeout(self.config.timeout);
            let result =
                transport.post_http_stream(&endpoint, body.clone(), &options, move |chunk| {
                    consume_sse_chunk(&state_for_callback, &delta_for_callback, chunk)
                });
            match result {
                Ok(()) => {
                    let (content, usage, parse_error) = finalize_stream(&state);
                    if let Some(error) = parse_error {
                        return Err(error);
                    }
                    let parsed = parse_json_content(&content)?;
                    return Ok(LlmChatResult {
                        value: parsed,
                        prompt_tokens: usage.0,
                        completion_tokens: usage.1,
                        total_tokens: usage.2,
                    });
                }
                Err(error) => {
                    let (emitted, stream_error) = {
                        let guard = state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        (guard.emitted, guard.error.clone())
                    };
                    if let Some(error) = stream_error {
                        return Err(error);
                    }
                    let mapped = map_transport_error(&error);
                    if emitted || attempt >= self.config.max_retries || !retryable(&error) {
                        return Err(mapped);
                    }
                    let delay = retry_delay(&error, attempt);
                    if delay > Duration::from_secs(30) {
                        return Err(mapped);
                    }
                    attempt += 1;
                    std::thread::sleep(delay);
                }
            }
        }
    }

    fn build_transport(&self) -> Result<F10Client, LlmError> {
        self.build_transport_headers("application/json")
    }

    fn build_transport_for_stream(&self) -> Result<F10Client, LlmError> {
        self.build_transport_headers("text/event-stream")
    }

    fn build_transport_headers(&self, accept: &str) -> Result<F10Client, LlmError> {
        let mut headers = vec![
            Header::new("Content-Type", "application/json")
                .map_err(|error| LlmError::InvalidConfig(error.to_string()))?,
            Header::new("Accept", accept)
                .map_err(|error| LlmError::InvalidConfig(error.to_string()))?,
        ];
        if let Some(api_key) = self.config.api_key.as_deref() {
            headers.push(
                Header::new("Authorization", format!("Bearer {api_key}"))
                    .map_err(|error| LlmError::InvalidConfig(format!("API Key 无效：{error}")))?,
            );
        }
        let mut builder = F10Client::builder()
            .with_base_url(self.config.base_url.clone())
            .with_timeout(self.config.timeout)
            .with_max_response_bytes(NonZeroU64::new(MAX_RESPONSE_BYTES).unwrap_or(NonZeroU64::MIN))
            .with_headers(headers);
        if let Some(proxy) = self.config.proxy.as_deref() {
            builder = builder
                .with_proxy(Some(ProxyUrl::new(proxy).map_err(|error| {
                    LlmError::InvalidConfig(format!("代理地址无效：{error}"))
                })?));
        }
        builder
            .build()
            .map_err(|error| LlmError::InvalidConfig(error.to_string()))
    }
}

fn endpoint_url(base_url: &str) -> Result<String, LlmError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(LlmError::NotConfigured(
            "未配置 decision.llm.base_url".to_owned(),
        ));
    }
    let endpoint = if trimmed.ends_with("/chat/completions") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/chat/completions")
    };
    etdx::f10::validate_http_url(&endpoint)
        .map_err(|error| LlmError::InvalidConfig(format!("模型地址无效：{error}")))?;
    Ok(endpoint)
}

fn extract_usage(value: &Value) -> (i64, i64, i64) {
    let usage = value.get("usage");
    let field = |name: &str| {
        usage
            .and_then(|usage| usage.get(name))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)
    };
    let prompt = field("prompt_tokens");
    let completion = field("completion_tokens");
    let total = field("total_tokens").max(prompt + completion);
    (prompt, completion, total)
}

fn finish_reason(value: &Value) -> Option<&str> {
    value
        .get("choices")?
        .as_array()?
        .first()?
        .get("finish_reason")?
        .as_str()
}

fn has_reasoning_content(value: &Value) -> bool {
    value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("reasoning_content"))
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
}

fn truncated_output_error(max_tokens: u32) -> LlmError {
    LlmError::InvalidResponse(format!(
        "模型输出达到 max_tokens={max_tokens} 上限而被截断，未形成完整 JSON；请提高 decision.llm.max_tokens（推理/多角色场景建议 8192，上限 16384）或简化上下文"
    ))
}

fn extract_content(value: &Value) -> Option<String> {
    let choice = value.get("choices")?.as_array()?.first()?;
    let message = choice.get("message");
    let content = message.and_then(|message| message.get("content"));
    match content {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    out.push_str(text);
                }
            }
            (!out.is_empty()).then_some(out)
        }
        _ => choice
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

#[derive(Default)]
struct StreamState {
    pending: Vec<u8>,
    content: String,
    prompt_tokens: i64,
    completion_tokens: i64,
    total_tokens: i64,
    saw_data: bool,
    emitted: bool,
    error: Option<LlmError>,
}

fn consume_sse_chunk(
    state: &Arc<Mutex<StreamState>>,
    on_delta: &Arc<Mutex<LlmDeltaCallback>>,
    chunk: &[u8],
) -> bool {
    let mut deltas = Vec::new();
    let mut keep_going = true;
    {
        let Ok(mut guard) = state.lock() else {
            return false;
        };
        guard.pending.extend_from_slice(chunk);
        while let Some(position) = guard.pending.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = guard.pending.drain(..=position).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if !process_sse_line(&mut guard, &line, &mut deltas) {
                keep_going = false;
                break;
            }
        }
    }
    if !keep_going {
        return false;
    }
    for delta in deltas {
        let Ok(mut callback) = on_delta.lock() else {
            return false;
        };
        if !callback(&delta) {
            if let Ok(mut guard) = state.lock() {
                guard.error = Some(LlmError::Cancelled("流式预览连接已关闭".to_owned()));
            }
            return false;
        }
        drop(callback);
        if let Ok(mut guard) = state.lock() {
            guard.emitted = true;
        }
    }
    true
}

fn process_sse_line(state: &mut StreamState, line: &[u8], deltas: &mut Vec<String>) -> bool {
    if line.is_empty() || line[0] == b':' {
        return true;
    }
    let text = String::from_utf8_lossy(line);
    let Some((field, value)) = text.split_once(':') else {
        return true;
    };
    if field.trim() != "data" {
        return true;
    }
    let value = value.strip_prefix(' ').unwrap_or(value).trim();
    state.saw_data = true;
    if value == "[DONE]" {
        return true;
    }
    let parsed: Value = match serde_json::from_str(value) {
        Ok(parsed) => parsed,
        Err(error) => {
            state.error = Some(LlmError::InvalidResponse(format!(
                "SSE 数据不是 JSON：{error}"
            )));
            return false;
        }
    };
    let (prompt, completion, total) = extract_usage(&parsed);
    state.prompt_tokens = state.prompt_tokens.max(prompt);
    state.completion_tokens = state.completion_tokens.max(completion);
    state.total_tokens = state.total_tokens.max(total);
    if let Some(delta) = extract_stream_content(&parsed) {
        if !delta.is_empty() {
            state.content.push_str(&delta);
            deltas.push(delta);
        }
    }
    true
}

fn extract_stream_content(value: &Value) -> Option<String> {
    let choice = value.get("choices")?.as_array()?.first()?;
    let source = choice.get("delta").or_else(|| choice.get("message"))?;
    match source.get("content") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    out.push_str(text);
                }
            }
            (!out.is_empty()).then_some(out)
        }
        _ => None,
    }
}

fn finalize_stream(state: &Arc<Mutex<StreamState>>) -> (String, (i64, i64, i64), Option<LlmError>) {
    let Ok(guard) = state.lock() else {
        return (
            String::new(),
            (0, 0, 0),
            Some(LlmError::InvalidResponse("流状态锁损坏".to_owned())),
        );
    };
    if let Some(error) = guard.error.clone() {
        return (String::new(), (0, 0, 0), Some(error));
    }
    if !guard.saw_data {
        return (
            String::new(),
            (0, 0, 0),
            Some(LlmError::InvalidResponse(
                "响应不是 SSE 流或缺少 data 事件".to_owned(),
            )),
        );
    }
    let content = guard.content.trim().to_owned();
    if content.is_empty() {
        return (
            String::new(),
            (0, 0, 0),
            Some(LlmError::InvalidResponse("模型返回空内容".to_owned())),
        );
    }
    (
        content,
        (
            guard.prompt_tokens,
            guard.completion_tokens,
            guard.total_tokens,
        ),
        None,
    )
}

fn parse_json_content(content: &str) -> Result<Value, LlmError> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(LlmError::InvalidResponse("模型返回空内容".to_owned()));
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Ok(value);
    }
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed)
        .trim()
        .strip_suffix("```")
        .unwrap_or(trimmed)
        .trim();
    if let Ok(value) = serde_json::from_str::<Value>(unfenced) {
        return Ok(value);
    }
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if end > start {
            if let Ok(value) = serde_json::from_str::<Value>(&trimmed[start..=end]) {
                return Ok(value);
            }
        }
    }
    Err(LlmError::InvalidResponse(
        "模型未返回合法 JSON 对象".to_owned(),
    ))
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

fn retryable(error: &Error) -> bool {
    if let Some(status) = http_status(error) {
        return status == 429 || status >= 500;
    }
    matches!(
        error.kind(),
        ErrorKind::Timeout | ErrorKind::Connection | ErrorKind::PoolBusy
    )
}

fn retry_delay(error: &Error, attempt: u32) -> Duration {
    let base = Duration::from_millis(2000);
    let multiplier = 1_u32.checked_shl(attempt.min(5)).unwrap_or(32);
    let mut delay = base.saturating_mul(multiplier).min(Duration::from_secs(30));
    if let Some(retry_after) = retry_after(error) {
        delay = delay.max(retry_after);
    }
    delay
}

fn map_transport_error(error: &Error) -> LlmError {
    let status = http_status(error);
    let retry_after_seconds = retry_after(error).map(|duration| duration.as_secs());
    match status {
        Some(401) | Some(403) => LlmError::Upstream {
            status,
            message: "鉴权失败，请检查 ETDX_LLM_API_KEY 与模型权限".to_owned(),
        },
        Some(429) => LlmError::RateLimited {
            retry_after_seconds,
        },
        Some(404) => LlmError::Upstream {
            status,
            message: "接口或模型不存在，请检查 base_url 是否包含 /v1 以及模型名".to_owned(),
        },
        Some(_) => LlmError::Upstream {
            status,
            message: error.message().to_owned(),
        },
        None if error.kind() == ErrorKind::Timeout => LlmError::Timeout(error.message().to_owned()),
        None => LlmError::Request(error.message().to_owned()),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use serde_json::json;

    pub(crate) struct MockOpenAi {
        pub base_url: String,
        pub requests: Arc<Mutex<Vec<String>>>,
    }

    impl MockOpenAi {
        pub fn start(responses: Vec<(u16, String)>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let captured = Arc::clone(&requests);
            let index = Arc::new(AtomicUsize::new(0));
            thread::spawn(move || {
                for _ in 0..responses.len() {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    let request = read_request(&mut stream);
                    captured.lock().unwrap().push(request);
                    let position = index.fetch_add(1, Ordering::SeqCst);
                    let (status, body) = responses
                        .get(position)
                        .cloned()
                        .unwrap_or((500, "{\"error\":\"no response\"}".to_owned()));
                    write_response(&mut stream, status, &body);
                }
            });
            Self {
                base_url: format!("http://{address}/v1"),
                requests,
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> String {
        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 4096];
        let mut header_end = None;
        let mut content_length = 0_usize;
        loop {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if header_end.is_none() {
                if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                    header_end = Some(position + 4);
                    let head = String::from_utf8_lossy(&buffer[..position]);
                    for line in head.lines() {
                        if let Some((name, value)) = line.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                content_length = value.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                }
            }
            if let Some(end) = header_end {
                if buffer.len() >= end + content_length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&buffer).into_owned()
    }

    fn write_response(stream: &mut TcpStream, status: u16, body: &str) {
        let reason = match status {
            200 => "OK",
            429 => "Too Many Requests",
            500 => "Internal Server Error",
            _ => "Error",
        };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
    }

    pub(crate) fn chat_body(content: &str) -> String {
        json!({
            "choices": [{"message": {"role": "assistant", "content": content}}]
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::time::Duration;

    use super::test_support::{chat_body, MockOpenAi};
    use super::*;

    fn config(base_url: String) -> LlmConfig {
        LlmConfig {
            enabled: true,
            base_url,
            model: "test-model".to_owned(),
            timeout: Duration::from_secs(5),
            max_tokens: 256,
            min_interval: Duration::ZERO,
            max_retries: 1,
            proxy: None,
            api_key: Some("test-key".to_owned()),
            daily_call_limit: 100,
            daily_token_limit: 500_000,
            cooldown_seconds: 60,
            context_max_chars: 6_000,
            news_max_items: 8,
        }
    }

    #[test]
    fn posts_openai_compatible_request_with_bearer_and_parses_json() {
        let server = MockOpenAi::start(vec![(200, chat_body("{\"answer\":\"ok\"}"))]);
        let cfg = config(server.base_url.clone());
        let limiter = LlmRateLimiter::new();
        let client = LlmClient::new(&cfg, &limiter);
        let value = client.chat_json("system prompt", "user prompt").unwrap();
        assert_eq!(value["answer"], "ok");
        let requests = server.requests.lock().unwrap();
        let request = requests.first().unwrap();
        assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer test-key"));
        assert!(request.contains("\"model\":\"test-model\""));
        assert!(request.contains("system prompt"));
        assert!(request.contains("user prompt"));
    }

    #[test]
    fn retries_429_then_succeeds() {
        let server = MockOpenAi::start(vec![
            (429, "{\"error\":\"slow down\"}".to_owned()),
            (200, chat_body("{\"answer\":\"retried\"}")),
        ]);
        let mut cfg = config(server.base_url.clone());
        cfg.max_retries = 1;
        let limiter = LlmRateLimiter::new();
        let client = LlmClient::new(&cfg, &limiter);
        let value = client.chat_json("s", "u").unwrap();
        assert_eq!(value["answer"], "retried");
        assert_eq!(server.requests.lock().unwrap().len(), 2);
    }

    #[test]
    fn parses_fenced_json_and_rejects_non_json() {
        assert_eq!(
            parse_json_content("```json\n{\"answer\":\"ok\"}\n```").unwrap()["answer"],
            "ok"
        );
        assert!(parse_json_content("not json").is_err());
    }

    #[test]
    fn reports_truncated_output_as_actionable_invalid_response() {
        let body = json!({
            "choices": [{
                "finish_reason": "length",
                "message": {"role": "assistant", "content": "{\"title\":\"被截断"}
            }]
        })
        .to_string();
        let server = MockOpenAi::start(vec![(200, body)]);
        let cfg = config(server.base_url.clone());
        let limiter = LlmRateLimiter::new();
        let client = LlmClient::new(&cfg, &limiter);
        let error = client.chat_json("s", "u").unwrap_err();
        let message = error.message();
        assert!(message.contains("max_tokens=256"), "{message}");
        assert!(message.contains("8192"), "{message}");
        assert_eq!(server.requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn default_config_uses_reasoning_model_output_budget() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting("decision.llm.enabled", "true").unwrap();
        let cfg = LlmConfig::from_store(&store);
        assert_eq!(cfg.max_tokens, 8192);
        assert_eq!(cfg.timeout, Duration::from_secs(120));
        assert_eq!(cfg.daily_token_limit, 1_000_000);
    }

    #[test]
    fn reports_reasoning_only_response_as_actionable_invalid_response() {
        let body = json!({
            "choices": [{
                "finish_reason": "stop",
                "message": {
                    "role": "assistant",
                    "content": "",
                    "reasoning_content": "先分析规则输出，再整理证据。"
                }
            }]
        })
        .to_string();
        let server = MockOpenAi::start(vec![(200, body)]);
        let cfg = config(server.base_url.clone());
        let limiter = LlmRateLimiter::new();
        let client = LlmClient::new(&cfg, &limiter);
        let error = client.chat_json("s", "u").unwrap_err();
        let message = error.message();
        assert!(message.contains("reasoning_content"), "{message}");
        assert!(message.contains("8192"), "{message}");
        assert_eq!(server.requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn maps_auth_failure_and_does_not_retry() {
        let server = MockOpenAi::start(vec![(401, "{\"error\":\"bad key\"}".to_owned())]);
        let cfg = config(server.base_url.clone());
        let limiter = LlmRateLimiter::new();
        let client = LlmClient::new(&cfg, &limiter);
        let error = client.chat_json("s", "u").unwrap_err();
        assert!(matches!(
            error,
            LlmError::Upstream {
                status: Some(401),
                ..
            }
        ));
        assert_eq!(server.requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn readiness_requires_enabled_url_and_model() {
        let mut cfg = config(String::new());
        assert!(matches!(cfg.readiness(), Err(LlmError::NotConfigured(_))));
        cfg.enabled = false;
        assert!(matches!(cfg.readiness(), Err(LlmError::Disabled)));
        cfg.enabled = true;
        cfg.base_url = "ftp://example.com".to_owned();
        assert!(matches!(cfg.readiness(), Err(LlmError::InvalidConfig(_))));
        cfg.base_url = "http://127.0.0.1:11434/v1".to_owned();
        cfg.api_key = None;
        assert!(matches!(cfg.readiness(), Err(LlmError::NotConfigured(_))));
    }

    #[test]
    fn service_enforces_budget_logs_metadata_and_opens_cooldown_on_429() {
        let server = MockOpenAi::start(vec![
            (200, chat_body("{\"answer\":\"ok\"}")),
            (429, "{\"error\":\"slow down\"}".to_owned()),
        ]);
        let store = Store::open_in_memory().unwrap();
        let service = LlmService::new();
        let mut cfg = config(server.base_url.clone());
        cfg.cooldown_seconds = 30;
        let value = service
            .chat_json(&store, &cfg, "research.explain", "s", "u")
            .unwrap();
        assert_eq!(value["answer"], "ok");
        let usage = store.llm_usage_since(&today_start_iso()).unwrap();
        assert_eq!(usage.calls, 1);
        let logs = store.list_llm_call_logs(10).unwrap();
        assert_eq!(logs[0].task, "research.explain");
        assert_eq!(logs[0].status, "ok");

        cfg.max_retries = 0;
        let error = service
            .chat_json(&store, &cfg, "qa.ask", "s", "u")
            .unwrap_err();
        assert!(matches!(error, LlmError::RateLimited { .. }));
        assert!(service.cooldown_remaining_seconds() > 0);
        let blocked = service
            .chat_json(&store, &cfg, "qa.ask", "s", "u")
            .unwrap_err();
        assert!(matches!(blocked, LlmError::Cooldown { .. }));

        let mut tight = cfg.clone();
        tight.cooldown_seconds = 5;
        let fresh = LlmService::new();
        tight.daily_call_limit = 1;
        let limited = fresh
            .chat_json(&store, &tight, "research.explain", "s", "u")
            .unwrap_err();
        assert!(matches!(
            limited,
            LlmError::DailyLimit { kind: "calls", .. }
        ));
    }

    #[test]
    fn streams_sse_deltas_parses_json_and_logs_usage() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"answer\\\":\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"\\\"ok\\\"}\"}}],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":4,\"total_tokens\":15}}\n\n",
            "data: [DONE]\n\n",
        )
        .to_owned();
        let server = MockOpenAi::start(vec![(200, body)]);
        let store = Store::open_in_memory().unwrap();
        let service = LlmService::new();
        let cfg = config(server.base_url.clone());
        let chunks = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured = Arc::clone(&chunks);
        let value = service
            .chat_json_stream(
                &store,
                &cfg,
                "research.explain",
                "system prompt",
                "user prompt",
                Box::new(move |delta| {
                    captured.lock().unwrap().push(delta.to_owned());
                    true
                }),
            )
            .unwrap();
        assert_eq!(value["answer"], "ok");
        assert_eq!(chunks.lock().unwrap().concat(), "{\"answer\":\"ok\"}");
        let requests = server.requests.lock().unwrap();
        let request = requests.first().unwrap();
        assert!(request.contains("\"stream\":true"));
        assert!(request
            .to_ascii_lowercase()
            .contains("accept: text/event-stream"));
        let usage = store.llm_usage_since(&today_start_iso()).unwrap();
        assert_eq!(usage.total_tokens, 15);
        let logs = store.list_llm_call_logs(10).unwrap();
        assert_eq!(logs[0].task, "research.explain");
        assert_eq!(logs[0].status, "ok");
        assert_eq!(logs[0].total_tokens, 15);
    }

    #[test]
    fn service_extracts_token_usage_from_response() {
        let server = MockOpenAi::start(vec![(
            200,
            json!({
                "choices": [{"message": {"role": "assistant", "content": "{\"answer\":\"ok\"}"}}],
                "usage": {"prompt_tokens": 12, "completion_tokens": 7, "total_tokens": 19}
            })
            .to_string(),
        )]);
        let store = Store::open_in_memory().unwrap();
        let service = LlmService::new();
        let cfg = config(server.base_url.clone());
        service.chat_json(&store, &cfg, "qa.ask", "s", "u").unwrap();
        let usage = store.llm_usage_since(&today_start_iso()).unwrap();
        assert_eq!(usage.total_tokens, 19);
    }
}
