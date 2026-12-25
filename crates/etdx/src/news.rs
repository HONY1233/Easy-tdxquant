//! Cailianshe (财联社) 7×24 telegraph API client.
//!
//! The client reuses the F10 HTTP/TLS/DNS/proxy stack from [`crate::f10`] but
//! talks to the public web telegraph endpoint. The API is undocumented and may
//! change without notice; callers should keep raw `content` for provenance and
//! respect the provider's terms of use.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{FixedOffset, TimeZone};
use md5::{Digest as _, Md5};
use sha1::Sha1;
use url::Url;

use crate::f10::{
    F10Client, F10ClientBuilder, F10Diagnostics, Header, JsonValue, ProxyUrl, ResolverPolicy,
    TlsPolicy,
};
use crate::{Error, ErrorKind, OperationOptions, Result};

pub const CLS_BASE_URL: &str = "https://www.cls.cn/";
pub const CLS_TELEGRAPH_PATH: &str = "/v1/roll/get_roll_list";
/// Maximum size of one cached Cailianshe telegraph image.
pub const CLS_MEDIA_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Maximum accepted media URL length.
pub const CLS_MEDIA_MAX_URL_BYTES: usize = 2048;
const CLS_MEDIA_MIN_INTERVAL: Duration = Duration::from_millis(250);
const CLS_MEDIA_JITTER_PERCENT: u8 = 20;

/// Website telegraph categories: `(wire value, display label)`.
pub const CLS_TELEGRAPH_CATEGORIES: &[(&str, &str)] = &[
    ("", "全部"),
    ("red", "加红"),
    ("announcement", "公司"),
    ("watch", "看盘"),
    ("hk_us", "港美股"),
    ("fund", "基金"),
    ("remind", "提醒"),
];

/// Query for one page of Cailianshe 7×24 telegraphs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClsTelegraphQuery {
    category: String,
    last_time: Option<i64>,
    rn: u32,
}

impl Default for ClsTelegraphQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl ClsTelegraphQuery {
    pub fn new() -> Self {
        Self {
            category: String::new(),
            last_time: None,
            rn: 20,
        }
    }
    pub fn with_category(mut self, value: impl Into<String>) -> Self {
        self.category = value.into();
        self
    }
    /// Unix timestamp in seconds. Omit it for the latest page; pass the
    /// previous page's `next_last_time` to continue backwards.
    pub fn with_last_time(mut self, value: i64) -> Self {
        self.last_time = Some(value);
        self
    }
    pub fn with_rn(mut self, value: u32) -> Self {
        self.rn = value;
        self
    }
    pub fn category(&self) -> &str {
        &self.category
    }
    pub fn last_time(&self) -> Option<i64> {
        self.last_time
    }
    pub fn rn(&self) -> u32 {
        self.rn
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClsStock {
    pub code: String,
    pub name: String,
    pub change_percent: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClsTelegraphItem {
    pub id: String,
    pub title: String,
    pub brief: String,
    pub content: String,
    /// Shanghai-local `YYYY-MM-DD HH:MM:SS`, derived from `ctime`.
    pub published_at: String,
    pub timestamp: i64,
    pub level: String,
    pub category: String,
    pub item_type: Option<i64>,
    pub share_url: String,
    pub url: String,
    pub is_top: bool,
    pub is_ad: bool,
    pub is_important: bool,
    pub reading_num: Option<i64>,
    pub share_num: Option<i64>,
    pub stocks: Vec<ClsStock>,
    pub subjects: Vec<String>,
    pub images: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClsTelegraphPage {
    pub items: Vec<ClsTelegraphItem>,
    pub next_last_time: Option<i64>,
}

const TRANSIENT_FAILURE_COOLDOWN_CAP: Duration = Duration::from_secs(60);

/// Runtime rate-limit, retry and cooldown policy. Clones of a client share the
/// limiter and diagnostic state, so concurrent callers cannot bypass it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewsRatePolicy {
    pub(crate) min_interval: Duration,
    pub(crate) jitter_percent: u8,
    pub(crate) max_retries: u32,
    pub(crate) retry_base_delay: Duration,
    pub(crate) cooldown: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClsDiagnostics {
    pub min_interval_ms: u64,
    pub jitter_percent: u8,
    pub max_retries: u32,
    pub retry_base_delay_ms: u64,
    pub cooldown_ms: u64,
    pub completed_requests: u64,
    pub retries: u64,
    pub consecutive_failures: u32,
    pub cooldown_remaining_ms: u64,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
    pub last_error: Option<String>,
}

pub type NewsDiagnostics = ClsDiagnostics;

#[derive(Debug, Default)]
struct NewsRateState {
    completed_requests: u64,
    retries: u64,
    consecutive_failures: u32,
    cooldown_until: Option<Instant>,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_error: Option<String>,
}

/// Synchronous Cailianshe telegraph client. Clones share the underlying F10
/// owner, rate limiter and diagnostic state.
#[derive(Clone, Debug)]
pub struct ClsClient {
    f10: F10Client,
    /// Separate transport for image CDN GETs: no redirects and image headers.
    media_f10: F10Client,
    rate: Arc<NewsRateControl>,
    media_rate_limit: Arc<RateLimiter>,
}

/// Minimum spacing between outgoing requests, shared by every clone of a
/// client. Reserving the next slot under the lock keeps concurrent callers
/// staggered while sleeping without holding the lock.
#[derive(Debug)]
pub(crate) struct RateLimiter {
    min_interval: Duration,
    jitter_percent: u8,
    state: Mutex<RateLimitState>,
}

#[derive(Debug)]
struct RateLimitState {
    next_allowed: Instant,
    rng: u64,
}

impl RateLimiter {
    pub(crate) fn new(min_interval: Duration, jitter_percent: u8) -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15)
            ^ 0x9e37_79b9_7f4a_7c15;
        Self {
            min_interval,
            jitter_percent,
            state: Mutex::new(RateLimitState {
                next_allowed: Instant::now(),
                rng: seed.max(1),
            }),
        }
    }

    pub(crate) fn wait(&self) -> Result<()> {
        let now = Instant::now();
        let scheduled = {
            let mut state = self.rate_limit_lock()?;
            let scheduled = if state.next_allowed > now {
                state.next_allowed
            } else {
                now
            };
            let interval = self.next_interval(&mut state.rng);
            state.next_allowed = scheduled.checked_add(interval).ok_or_else(|| {
                invalid("public API rate limit interval overflows the monotonic clock")
            })?;
            scheduled
        };
        let delay = scheduled.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        Ok(())
    }

    /// Returns an interval in `[min_interval, min_interval * (1 + jitter%)]`.
    /// Jitter never shortens the configured floor.
    fn next_interval(&self, rng: &mut u64) -> Duration {
        if self.jitter_percent == 0 {
            return self.min_interval;
        }
        let mut value = *rng;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        *rng = value.max(1);
        let max_extra_ms = (self.min_interval.as_millis() * u128::from(self.jitter_percent) / 100)
            .min(u128::from(u64::MAX)) as u64;
        let extra_ms = if max_extra_ms == 0 {
            0
        } else {
            value % max_extra_ms.saturating_add(1)
        };
        self.min_interval
            .saturating_add(Duration::from_millis(extra_ms))
    }

    fn rate_limit_lock(&self) -> Result<std::sync::MutexGuard<'_, RateLimitState>> {
        self.state.lock().map_err(|_| {
            Error::new(
                ErrorKind::Internal,
                "public API rate limit lock is poisoned",
            )
        })
    }
}

#[derive(Debug)]
pub(crate) struct NewsRateControl {
    policy: NewsRatePolicy,
    rate_limit: RateLimiter,
    state: Mutex<NewsRateState>,
    /// Serializes the whole request attempt loop. The spacing limiter only
    /// schedules start times; without this guard concurrent callers could
    /// still overlap while a request is in flight, violating the one-at-a-time
    /// public-source contract and bypassing shared cooldown observation.
    in_flight: Mutex<()>,
}

impl NewsRateControl {
    pub(crate) fn new(policy: NewsRatePolicy, rate_limit: RateLimiter) -> Self {
        Self {
            policy,
            rate_limit,
            state: Mutex::new(NewsRateState::default()),
            in_flight: Mutex::new(()),
        }
    }

    /// Run one request attempt loop with shared pacing, retries and cooldown.
    /// `label` is only used in operator-facing cooldown messages.
    pub(crate) fn run<T>(&self, label: &str, mut request: impl FnMut() -> Result<T>) -> Result<T> {
        let _serial = self.in_flight.lock().map_err(|_| {
            Error::new(
                ErrorKind::Internal,
                "public API serial request lock is poisoned",
            )
        })?;
        for attempt in 0..=self.policy.max_retries {
            if let Some(remaining) = self.cooldown_remaining()? {
                return Err(cooldown_error_with_label(remaining, label));
            }
            self.rate_limit.wait()?;
            match request() {
                Ok(value) => {
                    self.record_success()?;
                    return Ok(value);
                }
                Err(error) => {
                    let error = if error.context().iter().any(|(key, _)| key == "upstream") {
                        error
                    } else {
                        error.with_context("upstream", label)
                    };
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
                    if !is_retryable_failure(&error) {
                        self.record_failure(&error)?;
                        return Err(error);
                    }
                    self.record_failure(&error)?;
                    if attempt == self.policy.max_retries {
                        let cooldown = self.policy.cooldown.min(TRANSIENT_FAILURE_COOLDOWN_CAP);
                        self.start_cooldown(cooldown)?;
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
            format!("{label} retry loop exited unexpectedly"),
        ))
    }

    pub(crate) fn diagnostics(&self) -> Result<NewsDiagnostics> {
        let state = self.state_lock()?;
        let now = Instant::now();
        let cooldown_remaining_ms = state
            .cooldown_until
            .map(|until| until.saturating_duration_since(now).as_millis())
            .unwrap_or(0)
            .min(u128::from(u64::MAX)) as u64;
        Ok(NewsDiagnostics {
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
            last_success_at: state.last_success_at,
            last_error_at: state.last_error_at,
            last_error: state.last_error.clone(),
        })
    }

    fn state_lock(&self) -> Result<std::sync::MutexGuard<'_, NewsRateState>> {
        self.state
            .lock()
            .map_err(|_| Error::new(ErrorKind::Internal, "news rate limiter lock is poisoned"))
    }

    fn cooldown_remaining(&self) -> Result<Option<Duration>> {
        let state = self.state_lock()?;
        let Some(until) = state.cooldown_until else {
            return Ok(None);
        };
        let remaining = until.saturating_duration_since(Instant::now());
        Ok((!remaining.is_zero()).then_some(remaining))
    }

    fn start_cooldown(&self, duration: Duration) -> Result<()> {
        let until = Instant::now()
            .checked_add(duration)
            .ok_or_else(|| invalid("news cooldown duration overflows the monotonic clock"))?;
        let mut state = self.state_lock()?;
        state.cooldown_until = Some(until);
        Ok(())
    }

    fn record_success(&self) -> Result<()> {
        let mut state = self.state_lock()?;
        state.completed_requests = state
            .completed_requests
            .checked_add(1)
            .ok_or_else(|| Error::new(ErrorKind::LimitExceeded, "news request counter overflow"))?;
        state.consecutive_failures = 0;
        state.cooldown_until = None;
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
            .ok_or_else(|| Error::new(ErrorKind::LimitExceeded, "news retry counter overflow"))?;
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

impl ClsClient {
    pub fn builder() -> ClsClientBuilder {
        ClsClientBuilder::new()
    }

    pub fn telegraph_list(
        &self,
        query: &ClsTelegraphQuery,
        options: &OperationOptions,
    ) -> Result<ClsTelegraphPage> {
        let url = telegraph_url(self.f10.config().base_url(), query)?;
        self.rate.run("Cailianshe", || {
            self.f10
                .get_bytes(url.clone(), options)
                .and_then(|body| parse_telegraph_page(&body))
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })
    }

    pub fn diagnostics(&self) -> Result<ClsDiagnostics> {
        self.rate.diagnostics()
    }

    pub fn transport_diagnostics(&self) -> Result<F10Diagnostics> {
        self.f10.diagnostics()
    }

    /// Fetch one image referenced by a Cailianshe telegraph.
    ///
    /// Only HTTPS URLs on `cls.cn` (or its subdomains) are accepted; redirects
    /// are disabled so an allowed URL cannot bounce to an internal address.
    /// Image CDN requests have their own 250 ms minimum interval with jitter so
    /// they never bypass the polite pacing of the public feed.
    pub fn fetch_media(&self, raw_url: &str, options: &OperationOptions) -> Result<Vec<u8>> {
        let url = parse_cls_media_url(raw_url)?;
        self.fetch_media_url(url, options)
    }

    fn fetch_media_url(&self, url: Url, options: &OperationOptions) -> Result<Vec<u8>> {
        self.media_rate_limit.wait()?;
        let body = self.media_f10.get_bytes(url, options)?;
        if body.len() > CLS_MEDIA_MAX_BYTES {
            return Err(Error::new(
                ErrorKind::LimitExceeded,
                "Cailianshe media response exceeds size limit",
            )
            .with_context("max_bytes", CLS_MEDIA_MAX_BYTES.to_string()));
        }
        if body.is_empty() {
            return Err(Error::new(
                ErrorKind::Protocol,
                "Cailianshe media response is empty",
            ));
        }
        Ok(body)
    }

    pub fn close(&self) -> Result<()> {
        let api = self.f10.close();
        let media = self.media_f10.close();
        api.and(media)
    }
}

/// Configuration assembly only. `build` does not resolve DNS or open sockets.
#[derive(Clone, Debug)]
pub struct ClsClientBuilder {
    base_url: String,
    min_interval: Duration,
    jitter_percent: u8,
    max_retries: u32,
    retry_base_delay: Duration,
    cooldown: Duration,
    f10: F10ClientBuilder,
}

impl Default for ClsClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ClsClientBuilder {
    pub fn new() -> Self {
        Self {
            base_url: CLS_BASE_URL.to_owned(),
            min_interval: Duration::from_millis(1_200),
            jitter_percent: 15,
            max_retries: 2,
            retry_base_delay: Duration::from_secs(2),
            cooldown: Duration::from_secs(900),
            f10: F10ClientBuilder::new().with_max_redirects(2),
        }
    }
    pub fn with_base_url(mut self, value: impl Into<String>) -> Self {
        self.base_url = value.into();
        self
    }
    /// Minimum spacing between requests. Defaults to 1.2 s; jitter can only
    /// lengthen this floor, never shorten it.
    pub fn with_min_interval(mut self, value: Duration) -> Self {
        self.min_interval = value;
        self
    }
    /// Random extra spacing in `[0, jitter_percent]` percent of the interval.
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
    /// Cooldown entered after signature/auth failures, exhausted retries or a
    /// rate-limit response.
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
    pub fn with_max_response_bytes(mut self, value: std::num::NonZeroU64) -> Self {
        self.f10 = self.f10.with_max_response_bytes(value);
        self
    }
    pub fn with_max_encoded_bytes(mut self, value: std::num::NonZeroU64) -> Self {
        self.f10 = self.f10.with_max_encoded_bytes(value);
        self
    }
    pub fn with_max_header_bytes(mut self, value: std::num::NonZeroUsize) -> Self {
        self.f10 = self.f10.with_max_header_bytes(value);
        self
    }
    pub fn with_close_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_close_timeout(value);
        self
    }
    pub fn with_cleanup_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_cleanup_timeout(value);
        self
    }

    pub fn build(self) -> Result<ClsClient> {
        if self.min_interval.is_zero() || Instant::now().checked_add(self.min_interval).is_none() {
            return Err(invalid(
                "Cailianshe request interval must be positive and fit the monotonic clock",
            ));
        }
        if self.jitter_percent > 50 {
            return Err(invalid(
                "Cailianshe jitter_percent must be between 0 and 50",
            ));
        }
        if self.max_retries > 5 {
            return Err(invalid("Cailianshe max_retries must be between 0 and 5"));
        }
        if self.retry_base_delay.is_zero()
            || Instant::now().checked_add(self.retry_base_delay).is_none()
        {
            return Err(invalid(
                "Cailianshe retry delay must be positive and fit the monotonic clock",
            ));
        }
        if self.cooldown.is_zero() || Instant::now().checked_add(self.cooldown).is_none() {
            return Err(invalid(
                "Cailianshe cooldown must be positive and fit the monotonic clock",
            ));
        }
        let policy = NewsRatePolicy {
            min_interval: self.min_interval,
            jitter_percent: self.jitter_percent,
            max_retries: self.max_retries,
            retry_base_delay: self.retry_base_delay,
            cooldown: self.cooldown,
        };
        let rate = Arc::new(NewsRateControl::new(
            policy,
            RateLimiter::new(self.min_interval, self.jitter_percent),
        ));
        let media_rate_limit = Arc::new(RateLimiter::new(
            CLS_MEDIA_MIN_INTERVAL,
            CLS_MEDIA_JITTER_PERCENT,
        ));
        let media_headers = vec![
            Header::new(
                "Accept",
                "image/avif,image/webp,image/apng,image/*,*/*;q=0.8",
            )?,
            Header::new(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            )?,
            Header::new("Referer", "https://www.cls.cn/telegraph")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
        ];
        let media_f10 = self
            .f10
            .clone()
            .with_base_url(self.base_url.clone())
            .with_max_redirects(0)
            .with_headers(media_headers)
            .build()?;
        let headers = vec![
            Header::new("Accept", "application/json, text/plain, */*")?,
            Header::new(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36                  (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            )?,
            Header::new("Referer", "https://www.cls.cn/telegraph")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
        ];
        let f10 = self
            .f10
            .with_base_url(self.base_url)
            .with_headers(headers)
            .build()?;
        Ok(ClsClient {
            f10,
            media_f10,
            rate,
            media_rate_limit,
        })
    }
}

/// Normalize and validate a Cailianshe media URL.
///
/// Returns the canonical absolute URL string, or an `InvalidArgument` error.
/// Only `https://cls.cn` and its subdomains are allowed.
pub fn normalize_cls_media_url(raw: &str) -> Result<String> {
    Ok(parse_cls_media_url(raw)?.to_string())
}

fn parse_cls_media_url(raw: &str) -> Result<Url> {
    if raw.is_empty() || raw.len() > CLS_MEDIA_MAX_URL_BYTES {
        return Err(invalid("Cailianshe media URL is empty or too long"));
    }
    if raw.chars().any(char::is_control) {
        return Err(invalid("Cailianshe media URL contains a control character"));
    }
    let mut url = Url::parse(raw.trim())
        .map_err(|error| invalid("invalid Cailianshe media URL").with_source(error))?;
    if url.scheme() != "https" {
        return Err(invalid("Cailianshe media URL must use https"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("Cailianshe media URL must not contain credentials"));
    }
    if url.port().is_some() {
        return Err(invalid("Cailianshe media URL must not set a custom port"));
    }
    let Some(host) = url.host_str() else {
        return Err(invalid("Cailianshe media URL is missing a host"));
    };
    let host = host.to_ascii_lowercase();
    if host != "cls.cn" && !host.ends_with(".cls.cn") {
        return Err(invalid(
            "Cailianshe media URL must point at cls.cn or a subdomain",
        ));
    }
    url.set_fragment(None);
    Ok(url)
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

fn cls_errno(error: &Error) -> Option<&str> {
    error_context(error, "errno")
}

fn is_permanent_failure(error: &Error) -> bool {
    if let Some(status) = http_status(error) {
        return matches!(status, 400 | 401 | 403 | 404 | 405 | 410 | 422);
    }
    cls_errno(error).is_some()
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
    } else if let Some(errno) = cls_errno(error) {
        format!("{} (errno {errno})", error.message())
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

fn with_cooldown_context(error: Error, duration: Duration) -> Error {
    error.with_context("cooldown_ms", duration.as_millis().to_string())
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidArgument, message)
}

fn validate_query(query: &ClsTelegraphQuery) -> Result<()> {
    if !CLS_TELEGRAPH_CATEGORIES
        .iter()
        .any(|(value, _)| *value == query.category)
    {
        return Err(invalid("unknown Cailianshe telegraph category")
            .with_context("category", query.category.clone()));
    }
    if !(1..=50).contains(&query.rn) {
        return Err(invalid("Cailianshe telegraph rn must be between 1 and 50"));
    }
    if query.last_time.is_some_and(|value| value <= 0) {
        return Err(invalid(
            "Cailianshe telegraph last_time must be a positive Unix timestamp",
        ));
    }
    Ok(())
}

/// Compute the web API signature: lowercase hex MD5 of the lowercase hex SHA1
/// of the raw, key-sorted `key=value` pairs joined with `&` (without `sign`).
pub(crate) fn sign_params(params: &[(String, String)]) -> String {
    let mut ordered = params.to_vec();
    ordered.sort_by(|left, right| left.0.cmp(&right.0));
    let raw = ordered
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    let sha1 = format!("{:x}", Sha1::digest(raw.as_bytes()));
    format!("{:x}", Md5::digest(sha1.as_bytes()))
}

fn telegraph_url(base_url: &str, query: &ClsTelegraphQuery) -> Result<Url> {
    validate_query(query)?;
    let mut url = Url::parse(base_url)
        .map_err(|error| invalid("invalid Cailianshe base URL").with_source(error))?;
    let mut path = url.path().trim_end_matches('/').to_owned();
    path.push_str(CLS_TELEGRAPH_PATH);
    url.set_path(&path);
    let last_time = query
        .last_time
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    let mut params = vec![
        ("app".to_owned(), "CailianpressWeb".to_owned()),
        ("category".to_owned(), query.category.clone()),
        ("last_time".to_owned(), last_time.to_string()),
        ("os".to_owned(), "web".to_owned()),
        ("refresh_type".to_owned(), "1".to_owned()),
        ("rn".to_owned(), query.rn.to_string()),
        ("sv".to_owned(), "8.7.9".to_owned()),
    ];
    let sign = sign_params(&params);
    params.push(("sign".to_owned(), sign));
    let query_string = {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in &params {
            serializer.append_pair(key, value);
        }
        serializer.finish()
    };
    url.set_query(Some(&query_string));
    Ok(url)
}

fn parse_telegraph_page(bytes: &[u8]) -> Result<ClsTelegraphPage> {
    let root = JsonValue::parse(bytes)?;
    let errno = root
        .get("errno")
        .and_then(|value| {
            value
                .as_number()
                .and_then(|number| number.as_i64())
                .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
        })
        .unwrap_or(0);
    if errno != 0 {
        let message = string_field(&root, "msg");
        return Err(Error::new(
            ErrorKind::Protocol,
            format!("Cailianshe API returned errno {errno}"),
        )
        .with_context("errno", errno.to_string())
        .with_context("msg", message));
    }
    let rows = root
        .get("data")
        .and_then(|data| data.get("roll_data"))
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Protocol,
                "Cailianshe response is missing data.roll_data",
            )
        })?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(item) = parse_item(row)? {
            items.push(item);
        }
    }
    let next_last_time = items
        .iter()
        .map(|item| item.timestamp)
        .filter(|timestamp| *timestamp > 0)
        .min();
    Ok(ClsTelegraphPage {
        items,
        next_last_time,
    })
}

fn parse_item(value: &JsonValue) -> Result<Option<ClsTelegraphItem>> {
    let id = string_or_number_field(value, "id");
    if id.is_empty() {
        return Ok(None);
    }
    let timestamp = i64_field(value, "ctime").unwrap_or(0);
    let brief = string_field(value, "brief").trim().to_owned();
    let content = string_field(value, "content").trim().to_owned();
    let fallback_text = if brief.is_empty() { &content } else { &brief };
    let raw_title = string_field(value, "title").trim().to_owned();
    let title = if raw_title.is_empty() {
        derive_title(fallback_text)
    } else {
        raw_title
    };
    let share_url = string_field(value, "shareurl");
    let url = format!("https://www.cls.cn/detail/{id}");
    let level = string_field(value, "level");
    let stocks = parse_stocks(value);
    let subjects = parse_subjects(value);
    let images = parse_images(value);
    Ok(Some(ClsTelegraphItem {
        id,
        title,
        brief,
        content,
        published_at: format_shanghai_time(timestamp),
        timestamp,
        level: level.clone(),
        category: string_field(value, "category"),
        item_type: i64_field(value, "type"),
        share_url,
        url,
        is_top: bool_field(value, "is_top"),
        is_ad: bool_field(value, "is_ad") || bool_field(value, "is_fad"),
        is_important: bool_field(value, "bold")
            || bool_field(value, "is_fad")
            || level.eq_ignore_ascii_case("A"),
        reading_num: i64_field(value, "reading_num"),
        share_num: i64_field(value, "share_num"),
        stocks,
        subjects,
        images,
    }))
}

fn derive_title(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix('【') {
        if let Some(index) = rest.find('】') {
            let title = rest[..index].trim();
            if !title.is_empty() {
                return title.to_owned();
            }
        }
    }
    let line = trimmed.lines().next().unwrap_or("").trim();
    let mut title = line.chars().take(80).collect::<String>();
    if line.chars().count() > 80 {
        title.push('…');
    }
    title
}

fn format_shanghai_time(timestamp: i64) -> String {
    if timestamp <= 0 {
        return String::new();
    }
    let Some(offset) = FixedOffset::east_opt(8 * 3600) else {
        return timestamp.to_string();
    };
    match chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|value| value.with_timezone(&offset))
        .and_then(|value| offset.from_local_datetime(&value.naive_local()).single())
    {
        Some(value) => value.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => timestamp.to_string(),
    }
}

fn string_field(value: &JsonValue, key: &str) -> String {
    value
        .get(key)
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_owned()
}

fn string_or_number_field(value: &JsonValue, key: &str) -> String {
    let Some(field) = value.get(key) else {
        return String::new();
    };
    if let Some(text) = field.as_str() {
        return text.to_owned();
    }
    field
        .as_number()
        .map(|number| number.lexeme().to_owned())
        .unwrap_or_default()
}

fn i64_field(value: &JsonValue, key: &str) -> Option<i64> {
    let field = value.get(key)?;
    field
        .as_number()
        .and_then(|number| number.as_i64())
        .or_else(|| field.as_str().and_then(|text| text.trim().parse().ok()))
}

fn bool_field(value: &JsonValue, key: &str) -> bool {
    let Some(field) = value.get(key) else {
        return false;
    };
    match field {
        JsonValue::Bool(value) => *value,
        JsonValue::Number(number) => number.as_i64().is_some_and(|value| value != 0),
        JsonValue::String(text) => {
            let text = text.trim();
            text == "1" || text.eq_ignore_ascii_case("true")
        }
        _ => false,
    }
}

fn parse_stocks(value: &JsonValue) -> Vec<ClsStock> {
    let mut stocks = Vec::new();
    if let Some(rows) = value.get("stock_list").and_then(JsonValue::as_array) {
        for row in rows {
            let code = first_string_field(row, &["StockID", "stock_id", "code", "secu_code"]);
            if code.is_empty() {
                continue;
            }
            let name = first_string_field(row, &["name", "stock_name", "secu_name"]);
            let change_percent = first_f64_field(
                row,
                &["RiseRange", "rise_range", "change_percent", "changeRange"],
            );
            push_stock(
                &mut stocks,
                ClsStock {
                    code,
                    name,
                    change_percent,
                },
            );
        }
    }
    if stocks.is_empty() {
        let extends = string_field(value, "author_extends");
        for entry in extends.split("##") {
            let mut parts = entry.split("@@");
            let code = parts.next().unwrap_or("").trim();
            let name = parts.next().unwrap_or("").trim();
            if !code.is_empty() {
                push_stock(
                    &mut stocks,
                    ClsStock {
                        code: code.to_owned(),
                        name: name.to_owned(),
                        change_percent: None,
                    },
                );
            }
        }
    }
    stocks
}

fn push_stock(stocks: &mut Vec<ClsStock>, stock: ClsStock) {
    if !stocks
        .iter()
        .any(|existing| existing.code.eq_ignore_ascii_case(&stock.code))
    {
        stocks.push(stock);
    }
}

fn first_string_field(value: &JsonValue, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| string_or_number_field(value, key))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

fn first_f64_field(value: &JsonValue, keys: &[&str]) -> Option<f64> {
    for key in keys {
        let Some(field) = value.get(key) else {
            continue;
        };
        if let Some(number) = field.as_number().and_then(|number| number.as_f64()) {
            return Some(number);
        }
        if let Some(text) = field.as_str() {
            if let Ok(number) = text.trim().parse::<f64>() {
                if number.is_finite() {
                    return Some(number);
                }
            }
        }
    }
    None
}

fn parse_subjects(value: &JsonValue) -> Vec<String> {
    let mut subjects = Vec::new();
    let Some(rows) = value.get("subjects").and_then(JsonValue::as_array) else {
        return subjects;
    };
    for row in rows {
        let name = if let Some(text) = row.as_str() {
            text.trim().to_owned()
        } else {
            string_field(row, "subject_name")
        };
        if !name.is_empty() && !subjects.contains(&name) {
            subjects.push(name);
        }
    }
    subjects
}

fn parse_images(value: &JsonValue) -> Vec<String> {
    let mut images = Vec::new();
    let Some(rows) = value.get("images").and_then(JsonValue::as_array) else {
        return images;
    };
    for row in rows {
        let url = if let Some(text) = row.as_str() {
            text.trim().to_owned()
        } else {
            first_string_field(row, &["url", "img", "image"])
        };
        if !url.is_empty() && !images.contains(&url) {
            images.push(url);
        }
    }
    images
}

// —— Sina Finance 7×24 live feed ——
//
// A second public feed source. It has no request signing, but shares the same
// rate-limit, retry and cooldown discipline as the Cailianshe client. The
// endpoint is also undocumented and may change without notice.

pub const SINA_BASE_URL: &str = "https://zhibo.sina.com.cn/";
pub const SINA_LIVE_PATH: &str = "/api/zhibo/feed";

/// Query for one page of Sina Finance 7×24 live items.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SinaLiveQuery {
    page: u32,
    rn: u32,
}

impl Default for SinaLiveQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl SinaLiveQuery {
    pub fn new() -> Self {
        Self { page: 1, rn: 20 }
    }
    pub fn with_page(mut self, value: u32) -> Self {
        self.page = value;
        self
    }
    pub fn with_rn(mut self, value: u32) -> Self {
        self.rn = value;
        self
    }
    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn rn(&self) -> u32 {
        self.rn
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SinaLiveItem {
    pub id: String,
    pub title: String,
    pub brief: String,
    pub content: String,
    /// Shanghai-local `YYYY-MM-DD HH:MM:SS` from the feed's `create_time`.
    pub published_at: String,
    pub url: String,
    pub stocks: Vec<ClsStock>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SinaLivePage {
    pub items: Vec<SinaLiveItem>,
    pub next_page: Option<u32>,
}

/// Synchronous Sina 7×24 live-feed client. Clones share the F10 owner, rate
/// limiter and diagnostic state.
#[derive(Clone, Debug)]
pub struct SinaClient {
    f10: F10Client,
    rate: Arc<NewsRateControl>,
}

impl SinaClient {
    pub fn builder() -> SinaClientBuilder {
        SinaClientBuilder::new()
    }

    pub fn live_list(
        &self,
        query: &SinaLiveQuery,
        options: &OperationOptions,
    ) -> Result<SinaLivePage> {
        let url = sina_url(self.f10.config().base_url(), query)?;
        let mut page = self.rate.run("Sina", || {
            self.f10
                .get_bytes(url.clone(), options)
                .and_then(|body| parse_sina_page(&body))
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })?;
        if !page.items.is_empty() {
            page.next_page = query.page.checked_add(1);
        }
        Ok(page)
    }

    pub fn diagnostics(&self) -> Result<NewsDiagnostics> {
        self.rate.diagnostics()
    }

    pub fn transport_diagnostics(&self) -> Result<F10Diagnostics> {
        self.f10.diagnostics()
    }

    pub fn close(&self) -> Result<()> {
        self.f10.close()
    }
}

/// Configuration assembly only. `build` does not resolve DNS or open sockets.
#[derive(Clone, Debug)]
pub struct SinaClientBuilder {
    base_url: String,
    min_interval: Duration,
    jitter_percent: u8,
    max_retries: u32,
    retry_base_delay: Duration,
    cooldown: Duration,
    f10: F10ClientBuilder,
}

impl Default for SinaClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl SinaClientBuilder {
    pub fn new() -> Self {
        Self {
            base_url: SINA_BASE_URL.to_owned(),
            min_interval: Duration::from_millis(1_200),
            jitter_percent: 15,
            max_retries: 2,
            retry_base_delay: Duration::from_secs(2),
            cooldown: Duration::from_secs(900),
            f10: F10ClientBuilder::new().with_max_redirects(2),
        }
    }
    pub fn with_base_url(mut self, value: impl Into<String>) -> Self {
        self.base_url = value.into();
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
    pub fn with_max_response_bytes(mut self, value: std::num::NonZeroU64) -> Self {
        self.f10 = self.f10.with_max_response_bytes(value);
        self
    }
    pub fn with_max_encoded_bytes(mut self, value: std::num::NonZeroU64) -> Self {
        self.f10 = self.f10.with_max_encoded_bytes(value);
        self
    }
    pub fn with_max_header_bytes(mut self, value: std::num::NonZeroUsize) -> Self {
        self.f10 = self.f10.with_max_header_bytes(value);
        self
    }
    pub fn with_close_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_close_timeout(value);
        self
    }
    pub fn with_cleanup_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_cleanup_timeout(value);
        self
    }

    pub fn build(self) -> Result<SinaClient> {
        if self.min_interval.is_zero() || Instant::now().checked_add(self.min_interval).is_none() {
            return Err(invalid(
                "Sina request interval must be positive and fit the monotonic clock",
            ));
        }
        if self.jitter_percent > 50 {
            return Err(invalid("Sina jitter_percent must be between 0 and 50"));
        }
        if self.max_retries > 5 {
            return Err(invalid("Sina max_retries must be between 0 and 5"));
        }
        if self.retry_base_delay.is_zero()
            || Instant::now().checked_add(self.retry_base_delay).is_none()
        {
            return Err(invalid(
                "Sina retry delay must be positive and fit the monotonic clock",
            ));
        }
        if self.cooldown.is_zero() || Instant::now().checked_add(self.cooldown).is_none() {
            return Err(invalid(
                "Sina cooldown must be positive and fit the monotonic clock",
            ));
        }
        let policy = NewsRatePolicy {
            min_interval: self.min_interval,
            jitter_percent: self.jitter_percent,
            max_retries: self.max_retries,
            retry_base_delay: self.retry_base_delay,
            cooldown: self.cooldown,
        };
        let rate = Arc::new(NewsRateControl::new(
            policy,
            RateLimiter::new(self.min_interval, self.jitter_percent),
        ));
        let headers = vec![
            Header::new("Accept", "application/json, text/plain, */*")?,
            Header::new(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            )?,
            Header::new("Referer", "https://finance.sina.com.cn/7x24/")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
        ];
        let f10 = self
            .f10
            .with_base_url(self.base_url)
            .with_headers(headers)
            .build()?;
        Ok(SinaClient { f10, rate })
    }
}

fn cooldown_error_with_label(remaining: Duration, label: &str) -> Error {
    let seconds = remaining.as_secs().max(1);
    Error::new(
        ErrorKind::Connection,
        format!("{label} API cooldown active; retry in {seconds}s"),
    )
    .with_context("cooldown_remaining_ms", remaining.as_millis().to_string())
}

fn validate_sina_query(query: &SinaLiveQuery) -> Result<()> {
    if !(1..=100).contains(&query.page) {
        return Err(invalid("Sina live page must be between 1 and 100"));
    }
    if !(1..=50).contains(&query.rn) {
        return Err(invalid("Sina live rn must be between 1 and 50"));
    }
    Ok(())
}

fn sina_url(base_url: &str, query: &SinaLiveQuery) -> Result<Url> {
    validate_sina_query(query)?;
    let mut url = Url::parse(base_url)
        .map_err(|error| invalid("invalid Sina base URL").with_source(error))?;
    let mut path = url.path().trim_end_matches('/').to_owned();
    path.push_str(SINA_LIVE_PATH);
    url.set_path(&path);
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("page", &query.page.to_string());
        pairs.append_pair("page_size", &query.rn.to_string());
        pairs.append_pair("zhibo_id", "152");
        pairs.append_pair("tag_id", "0");
        pairs.append_pair("dire", "f");
        pairs.append_pair("dpc", "1");
    }
    Ok(url)
}

fn parse_sina_page(bytes: &[u8]) -> Result<SinaLivePage> {
    let root = JsonValue::parse(bytes)?;
    let status = root.get("result").and_then(|value| value.get("status"));
    let code = status
        .and_then(|value| i64_field(value, "code"))
        .unwrap_or(-1);
    if code != 0 {
        let message = status
            .map(|value| string_field(value, "msg"))
            .unwrap_or_default();
        return Err(Error::new(
            ErrorKind::Protocol,
            format!("Sina live API returned status {code}"),
        )
        .with_context("code", code.to_string())
        .with_context("msg", message));
    }
    let rows = root
        .get("result")
        .and_then(|value| value.get("data"))
        .and_then(|value| value.get("feed"))
        .and_then(|value| value.get("list"))
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Protocol,
                "Sina live response is missing result.data.feed.list",
            )
        })?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(item) = parse_sina_item(row)? {
            items.push(item);
        }
    }
    Ok(SinaLivePage {
        items,
        next_page: None,
    })
}

fn parse_sina_item(value: &JsonValue) -> Result<Option<SinaLiveItem>> {
    let id = string_or_number_field(value, "id");
    if id.is_empty() {
        return Ok(None);
    }
    let content = string_field(value, "rich_text").trim().to_owned();
    let title = derive_title(&content);
    if title.is_empty() {
        return Ok(None);
    }
    let mut brief = content.chars().take(300).collect::<String>();
    if content.chars().count() > 300 {
        brief.push('…');
    }
    let published_at = string_field(value, "create_time").trim().to_owned();
    let ext_raw = string_field(value, "ext");
    let ext = if ext_raw.trim().is_empty() {
        None
    } else {
        JsonValue::parse(ext_raw.as_bytes()).ok()
    };
    let mut url = string_field(value, "docurl").trim().to_owned();
    if url.is_empty() {
        if let Some(ext) = ext.as_ref() {
            url = string_field(ext, "docurl").trim().to_owned();
        }
    }
    if url.is_empty() {
        url = "https://finance.sina.com.cn/7x24/".to_owned();
    }
    let mut stocks = Vec::new();
    if let Some(rows) = ext
        .as_ref()
        .and_then(|ext| ext.get("stocks"))
        .and_then(JsonValue::as_array)
    {
        for row in rows {
            let code = first_string_field(row, &["symbol", "code"]);
            if code.is_empty() {
                continue;
            }
            let name = first_string_field(row, &["key", "name"]);
            push_stock(
                &mut stocks,
                ClsStock {
                    code,
                    name,
                    change_percent: None,
                },
            );
        }
    }
    let mut tags = Vec::new();
    if let Some(rows) = value.get("tag").and_then(JsonValue::as_array) {
        for row in rows {
            let tag = string_field(row, "name").trim().to_owned();
            if !tag.is_empty() && !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    Ok(Some(SinaLiveItem {
        id,
        title,
        brief,
        content,
        published_at,
        url,
        stocks,
        tags,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn signature_matches_web_algorithm_vector() {
        let params = vec![
            ("app".to_owned(), "CailianpressWeb".to_owned()),
            ("category".to_owned(), String::new()),
            ("last_time".to_owned(), "1700000000".to_owned()),
            ("os".to_owned(), "web".to_owned()),
            ("refresh_type".to_owned(), "1".to_owned()),
            ("rn".to_owned(), "20".to_owned()),
            ("sv".to_owned(), "8.7.9".to_owned()),
        ];
        assert_eq!(sign_params(&params), "8e476cdabc6198aec33b21b7b74a1428");
    }

    #[test]
    fn url_rejects_unknown_category_and_encodes_signed_query() {
        let error = telegraph_url(CLS_BASE_URL, &ClsTelegraphQuery::new().with_category("bad"))
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let url = telegraph_url(
            CLS_BASE_URL,
            &ClsTelegraphQuery::new()
                .with_category("red")
                .with_last_time(1_700_000_000)
                .with_rn(20),
        )
        .unwrap();
        assert_eq!(url.path(), CLS_TELEGRAPH_PATH);
        let pairs: Vec<_> = url.query_pairs().collect();
        assert!(pairs
            .iter()
            .any(|(key, value)| key == "category" && value == "red"));
        assert!(pairs
            .iter()
            .any(|(key, value)| key == "last_time" && value == "1700000000"));
        assert!(pairs
            .iter()
            .any(|(key, value)| key == "sign" && !value.is_empty()));
    }

    #[test]
    fn parses_normalized_item_and_derives_title_and_stocks() {
        let payload = r#"{
            "errno": 0,
            "msg": "",
            "data": {"roll_data": [{
                "id": 2568465,
                "ctime": 1700000000,
                "title": "",
                "brief": "【半导体板块拉升】财联社12月22日电，测试内容。",
                "content": "【半导体板块拉升】财联社12月22日电，测试内容。",
                "level": "B",
                "category": "red",
                "type": -1,
                "bold": 1,
                "shareurl": "https://api3.cls.cn/share/article/2568465?os=web",
                "author_extends": "sz003026@@中晶科技##sh688432@@有研硅",
                "subjects": [{"subject_name": "盘面直播"}],
                "images": [{"url": "https://img.cls.cn/a.png"}],
                "reading_num": 123,
                "share_num": 4
            }]}
        }"#;
        let page = parse_telegraph_page(payload.as_bytes()).unwrap();
        assert_eq!(page.next_last_time, Some(1_700_000_000));
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item.id, "2568465");
        assert_eq!(item.title, "半导体板块拉升");
        assert_eq!(item.published_at, "2023-11-15 06:13:20");
        assert!(item.is_important);
        assert_eq!(item.url, "https://www.cls.cn/detail/2568465");
        assert_eq!(item.stocks.len(), 2);
        assert_eq!(item.stocks[0].code, "sz003026");
        assert_eq!(item.stocks[0].name, "中晶科技");
        assert_eq!(item.subjects, vec!["盘面直播".to_owned()]);
        assert_eq!(item.images, vec!["https://img.cls.cn/a.png".to_owned()]);
    }

    #[test]
    fn surfaces_api_errno_and_rejects_missing_rows() {
        let error =
            parse_telegraph_page(r#"{"errno":"10012","msg":"签名错误"}"#.as_bytes()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Protocol);
        assert!(error.to_string().contains("10012"));
        let error = parse_telegraph_page(br#"{"errno":0,"data":{}}"#).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Protocol);
    }

    #[test]
    fn client_sends_signed_get_to_local_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let body = r#"{"errno":0,"msg":"","data":{"roll_data":[{"id":7,"ctime":1700000000,"title":"标题","brief":"摘要","content":"正文","level":"C","shareurl":""}]}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
            request
        });
        let client = ClsClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let page = client
            .telegraph_list(
                &ClsTelegraphQuery::new()
                    .with_category("red")
                    .with_last_time(1_700_000_000)
                    .with_rn(20),
                &OperationOptions::default(),
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, "7");
        let request = server.join().unwrap();
        let request_line = request.lines().next().unwrap_or("");
        assert!(request_line.starts_with("GET /v1/roll/get_roll_list?"));
        assert!(request_line.contains("category=red"));
        assert!(request_line.contains("last_time=1700000000"));
        assert!(request_line.contains("sign="));
        assert!(request
            .to_ascii_lowercase()
            .contains("referer: https://www.cls.cn/telegraph"));
        client.close().unwrap();
    }

    #[test]
    fn rate_limiter_spaces_consecutive_calls() {
        let limiter = RateLimiter::new(Duration::from_millis(80), 0);
        let started = Instant::now();
        limiter.wait().unwrap();
        limiter.wait().unwrap();
        assert!(started.elapsed() >= Duration::from_millis(60));
    }

    #[test]
    fn builder_rejects_zero_request_interval() {
        let error = ClsClient::builder()
            .with_min_interval(Duration::ZERO)
            .build()
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    #[ignore = "requires live Cailianshe network access; makes 2 spaced requests"]
    fn live_latest_page_roundtrip() {
        let client = ClsClient::builder().build().unwrap();
        let started = Instant::now();
        let page = client
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap();
        assert!(!page.items.is_empty());
        let next = page.next_last_time.expect("first page cursor");
        let older = client
            .telegraph_list(
                &ClsTelegraphQuery::new().with_last_time(next),
                &OperationOptions::default(),
            )
            .unwrap();
        assert!(!older.items.is_empty());
        assert!(started.elapsed() >= Duration::from_millis(1_000));
        client.close().unwrap();
    }
    fn read_request(stream: &mut std::net::TcpStream) -> String {
        let mut request = Vec::new();
        let mut buffer = [0_u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..read]);
        }
        String::from_utf8_lossy(&request).into_owned()
    }

    fn send_response(stream: &mut std::net::TcpStream, status: &str, headers: &str, body: &str) {
        let response = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    }

    #[test]
    fn client_retries_transient_500_then_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for index in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = read_request(&mut stream);
                if index == 0 {
                    send_response(&mut stream, "500 Internal Server Error", "", "");
                } else {
                    send_response(
                        &mut stream,
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        r#"{"errno":0,"msg":"","data":{"roll_data":[{"id":8,"ctime":1700000000,"title":"重试成功","brief":"摘要","content":"正文"}]}}"#,
                    );
                }
            }
        });
        let client = ClsClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_retry_base_delay(Duration::from_millis(5))
            .with_max_retries(1)
            .with_cooldown(Duration::from_millis(500))
            .build()
            .unwrap();
        let page = client
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap();
        assert_eq!(page.items[0].title, "重试成功");
        let diagnostics = client.diagnostics().unwrap();
        assert_eq!(diagnostics.completed_requests, 1);
        assert_eq!(diagnostics.retries, 1);
        assert_eq!(diagnostics.consecutive_failures, 0);
        assert_eq!(diagnostics.cooldown_remaining_ms, 0);
        assert_eq!(diagnostics.last_error, None);
        assert_eq!(diagnostics.last_error_at, None);
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn signature_error_enters_cooldown_and_blocks_next_request() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_request(&mut stream);
            send_response(
                &mut stream,
                "200 OK",
                "Content-Type: application/json\r\n",
                r#"{"errno":"10012","msg":"签名错误"}"#,
            );
        });
        let client = ClsClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(2)
            .with_cooldown(Duration::from_millis(800))
            .build()
            .unwrap();
        let error = client
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Protocol);
        let diagnostics = client.diagnostics().unwrap();
        assert!(diagnostics.cooldown_remaining_ms > 0);
        assert_eq!(diagnostics.consecutive_failures, 1);
        assert_eq!(diagnostics.completed_requests, 0);
        let blocked = client
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(blocked.kind(), ErrorKind::Connection);
        assert!(blocked.message().contains("cooldown"));
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn rate_limit_response_uses_retry_after_cooldown() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_request(&mut stream);
            send_response(
                &mut stream,
                "429 Too Many Requests",
                "Retry-After: 1\r\n",
                "",
            );
        });
        let client = ClsClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(2)
            .with_cooldown(Duration::from_millis(500))
            .build()
            .unwrap();
        let error = client
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(http_status(&error), Some(429));
        assert!(error.context().iter().any(|(key, _)| key == "cooldown_ms"));
        let diagnostics = client.diagnostics().unwrap();
        assert!(diagnostics.cooldown_remaining_ms >= 500);
        let blocked = client
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert!(blocked.message().contains("cooldown"));
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn sina_live_client_parses_feed_and_advances_pages() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.contains("page=2"));
            assert!(request.contains("page_size=20"));
            assert!(request.contains("zhibo_id=152"));
            let body = r#"{"result":{"status":{"code":0,"msg":"OK"},"data":{"feed":{"list":[{"id":5295554,"rich_text":"【测试标题】正文内容","create_time":"2026-12-22 11:57:50","docurl":"https://finance.sina.com.cn/7x24/doc-1.shtml","ext":"{\"stocks\":[{\"market\":\"us\",\"symbol\":\"tsla\",\"key\":\"特斯拉\"}]}","tag":[{"id":"3","name":"公司"}]}]}}}}"#;
            send_response(
                &mut stream,
                "200 OK",
                "Content-Type: application/json\r\n",
                body,
            );
        });
        let client = SinaClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .build()
            .unwrap();
        let page = client
            .live_list(
                &SinaLiveQuery::new().with_page(2).with_rn(20),
                &OperationOptions::default(),
            )
            .unwrap();
        assert_eq!(page.next_page, Some(3));
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item.id, "5295554");
        assert_eq!(item.title, "测试标题");
        assert_eq!(item.published_at, "2026-12-22 11:57:50");
        assert_eq!(item.url, "https://finance.sina.com.cn/7x24/doc-1.shtml");
        assert_eq!(item.stocks[0].code, "tsla");
        assert_eq!(item.stocks[0].name, "特斯拉");
        assert_eq!(item.tags, vec!["公司"]);
        let diagnostics = client.diagnostics().unwrap();
        assert_eq!(diagnostics.completed_requests, 1);
        assert_eq!(diagnostics.min_interval_ms, 1);
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn sina_cooldown_state_is_independent_from_cls() {
        let cls_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cls_address = cls_listener.local_addr().unwrap();
        let cls_server = thread::spawn(move || {
            let (mut stream, _) = cls_listener.accept().unwrap();
            let _ = read_request(&mut stream);
            send_response(
                &mut stream,
                "200 OK",
                "Content-Type: application/json\r\n",
                r#"{"errno":"10012","msg":"签名错误"}"#,
            );
        });
        let sina_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sina_address = sina_listener.local_addr().unwrap();
        let sina_server = thread::spawn(move || {
            let (mut stream, _) = sina_listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.contains("zhibo_id=152"));
            let body = r#"{"result":{"status":{"code":0,"msg":"OK"},"data":{"feed":{"list":[{"id":5295554,"rich_text":"【测试标题】正文内容","create_time":"2026-12-22 11:57:50","docurl":"https://finance.sina.com.cn/7x24/doc-1.shtml","ext":"{}","tag":[]}]}}}}"#;
            send_response(
                &mut stream,
                "200 OK",
                "Content-Type: application/json\r\n",
                body,
            );
        });
        let cls = ClsClient::builder()
            .with_base_url(format!("http://{cls_address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_cooldown(Duration::from_secs(5))
            .build()
            .unwrap();
        let sina = SinaClient::builder()
            .with_base_url(format!("http://{sina_address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_cooldown(Duration::from_secs(5))
            .build()
            .unwrap();
        let cls_error = cls
            .telegraph_list(&ClsTelegraphQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(cls_error.kind(), ErrorKind::Protocol);
        assert!(cls.diagnostics().unwrap().cooldown_remaining_ms > 0);

        let page = sina
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap();
        assert_eq!(page.items.len(), 1);
        let diagnostics = sina.diagnostics().unwrap();
        assert_eq!(diagnostics.completed_requests, 1);
        assert_eq!(diagnostics.cooldown_remaining_ms, 0);
        cls_server.join().unwrap();
        sina_server.join().unwrap();
        cls.close().unwrap();
        sina.close().unwrap();
    }

    #[test]
    fn sina_builder_validates_policy_and_defaults_to_1200ms() {
        let client = SinaClient::builder().build().unwrap();
        assert_eq!(client.diagnostics().unwrap().min_interval_ms, 1_200);
        client.close().unwrap();
        assert!(SinaClient::builder()
            .with_min_interval(Duration::ZERO)
            .build()
            .is_err());
        assert!(SinaClient::builder()
            .with_jitter_percent(51)
            .build()
            .is_err());
        assert!(SinaClient::builder().with_max_retries(6).build().is_err());
        assert!(SinaClient::builder()
            .with_retry_base_delay(Duration::ZERO)
            .build()
            .is_err());
        assert!(SinaClient::builder()
            .with_cooldown(Duration::ZERO)
            .build()
            .is_err());
    }

    #[test]
    fn sina_429_uses_retry_after_and_blocks_clones() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_request(&mut stream);
            send_response(
                &mut stream,
                "429 Too Many Requests",
                "Retry-After: 1\r\n",
                "",
            );
        });
        let client = SinaClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(2)
            .with_cooldown(Duration::from_millis(500))
            .build()
            .unwrap();
        let clone = client.clone();
        let error = client
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(http_status(&error), Some(429));
        assert!(error.context().iter().any(|(key, _)| key == "cooldown_ms"));
        let diagnostics = client.diagnostics().unwrap();
        assert!(diagnostics.cooldown_remaining_ms >= 900);
        let blocked = clone
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(blocked.kind(), ErrorKind::Connection);
        assert!(blocked.message().contains("cooldown"));
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn sina_500_retries_then_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = read_request(&mut stream);
                if attempt == 0 {
                    send_response(
                        &mut stream,
                        "500 Internal Server Error",
                        "Content-Type: text/plain\r\n",
                        "temporary",
                    );
                } else {
                    let body = r#"{"result":{"status":{"code":0,"msg":"OK"},"data":{"feed":{"list":[{"id":5295554,"rich_text":"【测试标题】正文内容","create_time":"2026-12-22 11:57:50","docurl":"https://finance.sina.com.cn/7x24/doc-1.shtml","ext":"{}","tag":[]}]}}}}"#;
                    send_response(
                        &mut stream,
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        body,
                    );
                }
            }
        });
        let client = SinaClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(1)
            .with_retry_base_delay(Duration::from_millis(1))
            .with_cooldown(Duration::from_millis(200))
            .build()
            .unwrap();
        let page = client
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap();
        assert_eq!(page.items.len(), 1);
        let diagnostics = client.diagnostics().unwrap();
        assert_eq!(diagnostics.completed_requests, 1);
        assert_eq!(diagnostics.retries, 1);
        assert_eq!(diagnostics.consecutive_failures, 0);
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn sina_403_cools_down_then_recovers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = read_request(&mut stream);
                if attempt == 0 {
                    send_response(&mut stream, "403 Forbidden", "", "");
                } else {
                    let body = r#"{"result":{"status":{"code":0,"msg":"OK"},"data":{"feed":{"list":[{"id":5295554,"rich_text":"【测试标题】正文内容","create_time":"2026-12-22 11:57:50","docurl":"https://finance.sina.com.cn/7x24/doc-1.shtml","ext":"{}","tag":[]}]}}}}"#;
                    send_response(
                        &mut stream,
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        body,
                    );
                }
            }
        });
        let client = SinaClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_cooldown(Duration::from_millis(50))
            .build()
            .unwrap();
        let error = client
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(http_status(&error), Some(403));
        assert!(client.diagnostics().unwrap().cooldown_remaining_ms > 0);
        std::thread::sleep(Duration::from_millis(80));
        let page = client
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap();
        assert_eq!(page.items.len(), 1);
        let diagnostics = client.diagnostics().unwrap();
        assert_eq!(diagnostics.completed_requests, 1);
        assert_eq!(diagnostics.cooldown_remaining_ms, 0);
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn sina_timeout_is_reported_as_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_request(&mut stream);
            std::thread::sleep(Duration::from_millis(300));
            let body = r#"{"result":{"status":{"code":0,"msg":"OK"},"data":{"feed":{"list":[]}}}}"#;
            send_response(
                &mut stream,
                "200 OK",
                "Content-Type: application/json\r\n",
                body,
            );
        });
        let client = SinaClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_timeout(Duration::from_millis(80))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .build()
            .unwrap();
        let error = client
            .live_list(&SinaLiveQuery::new(), &OperationOptions::default())
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Timeout);
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn media_url_validation_accepts_only_https_cls_hosts() {
        assert_eq!(
            normalize_cls_media_url("https://img.cls.cn/a.png#fragment").unwrap(),
            "https://img.cls.cn/a.png"
        );
        assert_eq!(
            normalize_cls_media_url("https://www.cls.cn/a.png?x=1").unwrap(),
            "https://www.cls.cn/a.png?x=1"
        );
        assert!(normalize_cls_media_url("https://cls.cn/a.png").is_ok());
        for raw in [
            "",
            "http://img.cls.cn/a.png",
            "https://evil.example/a.png",
            "https://img.cls.cn.evil.example/a.png",
            "https://evilcls.cn/a.png",
            "https://user:pass@img.cls.cn/a.png",
            "https://img.cls.cn:8443/a.png",
            "/relative.png",
            "https://img.cls.cn/a.png\n",
        ] {
            let error = normalize_cls_media_url(raw).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidArgument, "raw={raw:?}");
        }
    }

    #[test]
    fn media_transport_fetches_bytes_without_redirects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /a.png "));
            assert!(request.contains("Accept: image/"));
            send_response(
                &mut stream,
                "200 OK",
                "Content-Type: image/png\r\n",
                "fake-image-bytes",
            );
        });
        let client = ClsClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .build()
            .unwrap();
        let url = Url::parse(&format!("http://{address}/a.png")).unwrap();
        let bytes = client
            .fetch_media_url(url, &OperationOptions::default())
            .unwrap();
        assert_eq!(bytes, b"fake-image-bytes");
        server.join().unwrap();
        client.close().unwrap();
    }

    #[test]
    fn rate_control_serializes_concurrent_requests() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let control = Arc::new(NewsRateControl::new(
            NewsRatePolicy {
                min_interval: Duration::from_millis(5),
                jitter_percent: 0,
                max_retries: 0,
                retry_base_delay: Duration::from_millis(5),
                cooldown: Duration::from_secs(1),
            },
            RateLimiter::new(Duration::from_millis(5), 0),
        ));
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let control = Arc::clone(&control);
                let active = Arc::clone(&active);
                let max_active = Arc::clone(&max_active);
                thread::spawn(move || {
                    control
                        .run("CNINFO", || {
                            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                            max_active.fetch_max(now, Ordering::SeqCst);
                            thread::sleep(Duration::from_millis(30));
                            active.fetch_sub(1, Ordering::SeqCst);
                            Ok::<_, Error>(())
                        })
                        .unwrap();
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(max_active.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn jitter_never_shortens_minimum_interval() {
        let limiter = RateLimiter::new(Duration::from_millis(100), 20);
        let mut rng = 7_u64;
        for _ in 0..20 {
            let interval = limiter.next_interval(&mut rng);
            assert!(interval >= Duration::from_millis(100));
            assert!(interval <= Duration::from_millis(120));
        }
    }

    #[test]
    fn retry_exhaustion_uses_short_cooldown_and_records_upstream() {
        let control = NewsRateControl::new(
            NewsRatePolicy {
                min_interval: Duration::from_millis(1),
                jitter_percent: 0,
                max_retries: 0,
                retry_base_delay: Duration::from_millis(1),
                cooldown: Duration::from_secs(900),
            },
            RateLimiter::new(Duration::from_millis(1), 0),
        );
        let error = control
            .run("Cailianshe", || {
                Err::<(), _>(
                    Error::new(ErrorKind::Connection, "F10 HTTP status failure")
                        .with_context("http_status", "500")
                        .with_context("request_path", CLS_TELEGRAPH_PATH),
                )
            })
            .unwrap_err();
        assert!(error
            .context()
            .iter()
            .any(|(key, value)| key == "upstream" && value == "Cailianshe"));
        let diagnostics = control.diagnostics().unwrap();
        assert!(diagnostics.cooldown_remaining_ms > 0);
        assert!(diagnostics.cooldown_remaining_ms <= 60_000);
        assert_eq!(diagnostics.cooldown_ms, 900_000);
        assert_eq!(
            diagnostics.last_error.as_deref(),
            Some("F10 HTTP status failure (http 500) [Cailianshe /v1/roll/get_roll_list]")
        );
        let blocked = control
            .run("Cailianshe", || Ok::<_, Error>(()))
            .unwrap_err();
        assert!(blocked.message().contains("cooldown"));
    }

    #[test]
    fn describe_error_appends_upstream_path_and_failure_phase() {
        let error = Error::new(ErrorKind::Timeout, "operation deadline elapsed")
            .with_context("upstream", "Cailianshe")
            .with_context("request_path", CLS_TELEGRAPH_PATH)
            .with_context("phase", "resolve");
        assert_eq!(
            describe_error(&error),
            "operation deadline elapsed [Cailianshe /v1/roll/get_roll_list phase=resolve]"
        );
        assert_eq!(
            describe_error(&Error::new(ErrorKind::Timeout, "plain timeout")),
            "plain timeout"
        );
    }
}
