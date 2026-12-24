//! Sector Center outbound rate gates.
//!
//! * [`SectorRateGate`] is the single process-wide pacer shared by all public
//!   sector sources. It serialises requests (never more than one in flight),
//!   enforces a floor interval (default 5000ms), adds jitter without shortening
//!   the floor, records cooldowns from 403/429, and enforces an operation budget.
//! * [`F10HistoryLimiter`] is the independent TDX F10 single-sector history
//!   limiter: concurrency 1, minimum interval >= 300ms, and a configurable
//!   per-Shanghai-day call limit.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::pacing::{PaceError, PaceOutcome, PacePermit, RequestPacer, UpstreamSource};

/// Minimum spacing for F10 single-sector history scraping.
pub const F10_HISTORY_MIN_INTERVAL_MS: u64 = 300;
/// Default daily call ceiling for F10 single-sector history scraping.
pub const F10_HISTORY_DEFAULT_DAILY_CALL_LIMIT: u64 = 200;

/// Clock abstraction so tests can assert pacing without sleeping.
pub trait GateClock: Send + Sync + fmt::Debug {
    fn now(&self) -> Instant;
    fn sleep_until(&self, deadline: Instant);
}

#[derive(Debug, Default)]
pub struct SystemGateClock;

impl GateClock for SystemGateClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep_until(&self, deadline: Instant) {
        let delay = deadline.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
}

/// Deterministic clock for tests. `sleep_until` advances virtual time instead of
/// blocking.
#[derive(Debug)]
pub struct ManualGateClock {
    now: Mutex<Instant>,
}

impl ManualGateClock {
    pub fn new(start: Instant) -> Self {
        Self {
            now: Mutex::new(start),
        }
    }

    pub fn advance(&self, duration: Duration) {
        let mut guard = self
            .now
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = guard.checked_add(duration).unwrap_or(*guard);
    }

    pub fn current(&self) -> Instant {
        *self
            .now
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl GateClock for ManualGateClock {
    fn now(&self) -> Instant {
        self.current()
    }

    fn sleep_until(&self, deadline: Instant) {
        let mut guard = self
            .now
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if deadline > *guard {
            *guard = deadline;
        }
    }
}

/// Policy for the shared sector rate gate. Defaults mirror the plan's
/// `sector.*` settings; the API settings layer can clamp values through
/// [`SectorRatePolicy::clamped`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectorRatePolicy {
    pub min_interval_ms: u64,
    pub jitter_percent: u8,
    pub max_retries: u32,
    pub retry_base_delay_ms: u64,
    pub cooldown_seconds: u64,
    pub timeout_ms: u64,
    pub operation_budget_ms: u64,
    pub max_sectors_per_run: usize,
}

impl Default for SectorRatePolicy {
    fn default() -> Self {
        Self {
            min_interval_ms: 5_000,
            jitter_percent: 20,
            max_retries: 1,
            retry_base_delay_ms: 2_000,
            cooldown_seconds: 1_800,
            timeout_ms: 15_000,
            operation_budget_ms: 90_000,
            max_sectors_per_run: 20,
        }
    }
}

impl SectorRatePolicy {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clamp every field to the documented production ranges. Used after
    /// reading operator settings so an out-of-range value cannot weaken the
    /// 5s public-source floor.
    pub fn clamped(self) -> Self {
        Self {
            min_interval_ms: self.min_interval_ms.clamp(5_000, 60_000),
            jitter_percent: self.jitter_percent.clamp(0, 50),
            max_retries: self.max_retries.clamp(0, 5),
            retry_base_delay_ms: self.retry_base_delay_ms.clamp(100, 60_000),
            cooldown_seconds: self.cooldown_seconds.clamp(30, 7_200),
            timeout_ms: self.timeout_ms.clamp(1_000, 60_000),
            operation_budget_ms: self.operation_budget_ms.clamp(10_000, 300_000),
            max_sectors_per_run: self.max_sectors_per_run.clamp(1, 200),
        }
    }

    /// Zero-interval policy for unit tests; never use in production.
    pub fn for_test() -> Self {
        Self {
            min_interval_ms: 0,
            jitter_percent: 0,
            max_retries: 0,
            retry_base_delay_ms: 1,
            cooldown_seconds: 1,
            timeout_ms: 1_000,
            operation_budget_ms: 60_000,
            max_sectors_per_run: 20,
        }
    }

    pub fn min_interval(&self) -> Duration {
        Duration::from_millis(self.min_interval_ms)
    }

    pub fn cooldown(&self) -> Duration {
        Duration::from_secs(self.cooldown_seconds)
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms)
    }

    pub fn operation_budget(&self) -> Duration {
        Duration::from_millis(self.operation_budget_ms)
    }

    pub fn retry_base_delay(&self) -> Duration {
        Duration::from_millis(self.retry_base_delay_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectorGateDiagnostics {
    pub min_interval_ms: u64,
    pub jitter_percent: u8,
    pub max_retries: u32,
    pub retry_base_delay_ms: u64,
    pub cooldown_ms: u64,
    pub timeout_ms: u64,
    pub operation_budget_ms: u64,
    pub requests_started: u64,
    pub completed_requests: u64,
    pub retries: u64,
    pub consecutive_failures: u32,
    pub cooldown_remaining_ms: u64,
    pub last_success_at: Option<i64>,
    pub last_error_at: Option<i64>,
    pub last_error: Option<String>,
}

impl SectorGateDiagnostics {
    /// JSON projection used by the console API/LLM status paths.
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "min_interval_ms": self.min_interval_ms,
            "jitter_percent": self.jitter_percent,
            "max_retries": self.max_retries,
            "retry_base_delay_ms": self.retry_base_delay_ms,
            "cooldown_ms": self.cooldown_ms,
            "timeout_ms": self.timeout_ms,
            "operation_budget_ms": self.operation_budget_ms,
            "requests_started": self.requests_started,
            "completed_requests": self.completed_requests,
            "retries": self.retries,
            "consecutive_failures": self.consecutive_failures,
            "cooldown_remaining_ms": self.cooldown_remaining_ms,
            "last_success_at": self.last_success_at,
            "last_error_at": self.last_error_at,
            "last_error": self.last_error,
        })
    }
}

#[derive(Debug)]
struct GateState {
    busy: bool,
    next_allowed_at: Instant,
    cooldown_until: Option<Instant>,
    operation_started_at: Option<Instant>,
    requests_started: u64,
    completed_requests: u64,
    retries: u64,
    consecutive_failures: u32,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_error: Option<String>,
    rng: u64,
}

/// Single process-wide public-source pacer for the Sector Center.
#[derive(Clone)]
pub struct SectorRateGate {
    policy: SectorRatePolicy,
    clock: Arc<dyn GateClock>,
    state: Arc<Mutex<GateState>>,
    ready: Arc<Condvar>,
}

impl fmt::Debug for SectorRateGate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SectorRateGate")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl SectorRateGate {
    pub fn new(policy: SectorRatePolicy) -> Self {
        Self::with_clock(policy, Arc::new(SystemGateClock))
    }

    pub fn with_clock(policy: SectorRatePolicy, clock: Arc<dyn GateClock>) -> Self {
        let now = clock.now();
        Self {
            policy,
            clock,
            state: Arc::new(Mutex::new(GateState {
                busy: false,
                next_allowed_at: now,
                cooldown_until: None,
                operation_started_at: None,
                requests_started: 0,
                completed_requests: 0,
                retries: 0,
                consecutive_failures: 0,
                last_success_at: None,
                last_error_at: None,
                last_error: None,
                rng: seed(),
            })),
            ready: Arc::new(Condvar::new()),
        }
    }

    pub fn policy(&self) -> &SectorRatePolicy {
        &self.policy
    }

    pub fn clock(&self) -> &Arc<dyn GateClock> {
        &self.clock
    }

    /// Start measuring an operation (single sector refresh/task item). Further
    /// permits are refused once `now - started > operation_budget_ms`.
    pub fn begin_operation(&self, started: Instant) {
        let mut guard = self.lock();
        guard.operation_started_at = Some(started);
    }

    pub fn end_operation(&self) {
        let mut guard = self.lock();
        guard.operation_started_at = None;
    }

    /// Check the current operation budget without acquiring a permit.
    pub fn check_operation_budget(&self, started: Instant) -> Result<(), PaceError> {
        let elapsed = self.clock.now().saturating_duration_since(started);
        if elapsed > self.policy.operation_budget() {
            return Err(PaceError::budget_exceeded(
                self.policy.operation_budget_ms,
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            ));
        }
        Ok(())
    }

    pub fn record_retry(&self) {
        let mut guard = self.lock();
        guard.retries = guard.retries.saturating_add(1);
    }

    /// Record an explicit cooldown (e.g. from a parsed 429 `Retry-After`).
    pub fn start_cooldown(&self, duration: Duration) {
        let now = self.clock.now();
        let mut guard = self.lock();
        guard.cooldown_until = now.checked_add(duration);
        self.ready.notify_all();
    }

    pub fn cooldown_remaining_ms(&self) -> u64 {
        let now = self.clock.now();
        let guard = self.lock();
        guard
            .cooldown_until
            .map(|until| duration_ms(until.saturating_duration_since(now)))
            .unwrap_or(0)
    }

    /// True when a cooldown currently blocks requests (checked without
    /// acquiring a permit).
    pub fn in_cooldown(&self) -> bool {
        self.cooldown_remaining_ms() > 0
    }

    pub fn diagnostics(&self) -> SectorGateDiagnostics {
        let now = self.clock.now();
        let guard = self.lock();
        SectorGateDiagnostics {
            min_interval_ms: self.policy.min_interval_ms,
            jitter_percent: self.policy.jitter_percent,
            max_retries: self.policy.max_retries,
            retry_base_delay_ms: self.policy.retry_base_delay_ms,
            cooldown_ms: self.policy.cooldown_seconds.saturating_mul(1_000),
            timeout_ms: self.policy.timeout_ms,
            operation_budget_ms: self.policy.operation_budget_ms,
            requests_started: guard.requests_started,
            completed_requests: guard.completed_requests,
            retries: guard.retries,
            consecutive_failures: guard.consecutive_failures,
            cooldown_remaining_ms: guard
                .cooldown_until
                .map(|until| duration_ms(until.saturating_duration_since(now)))
                .unwrap_or(0),
            last_success_at: guard.last_success_at,
            last_error_at: guard.last_error_at,
            last_error: guard.last_error.clone(),
        }
    }

    /// Acquire one permit, waiting for the shared queue. Returns immediately
    /// with an error during an active cooldown or once the operation budget is
    /// exhausted; no network request may be issued after that.
    pub fn acquire(&self, source: UpstreamSource) -> Result<PacePermit, PaceError> {
        loop {
            let now = self.clock.now();
            let mut guard = self.lock();
            if let Some(until) = guard.cooldown_until {
                if now < until {
                    return Err(PaceError::cooldown(duration_ms(
                        until.saturating_duration_since(now),
                    )));
                }
                guard.cooldown_until = None;
            }
            if let Some(started) = guard.operation_started_at {
                let elapsed = now.saturating_duration_since(started);
                if elapsed > self.policy.operation_budget() {
                    return Err(PaceError::budget_exceeded(
                        self.policy.operation_budget_ms,
                        duration_ms(elapsed),
                    ));
                }
            }
            if guard.busy {
                drop(
                    self.ready
                        .wait(guard)
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                );
                continue;
            }
            if now < guard.next_allowed_at {
                let target = guard.next_allowed_at;
                drop(guard);
                self.clock.sleep_until(target);
                continue;
            }
            guard.busy = true;
            guard.requests_started = guard.requests_started.saturating_add(1);
            let state = Arc::clone(&self.state);
            let ready = Arc::clone(&self.ready);
            let clock = Arc::clone(&self.clock);
            let policy = self.policy.clone();
            return Ok(PacePermit::new(source, move |_source, outcome| {
                finish_sector(&state, &ready, &clock, &policy, outcome);
            }));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl RequestPacer for SectorRateGate {
    fn before_request(&self, source: UpstreamSource) -> Result<PacePermit, PaceError> {
        self.acquire(source)
    }
}

fn finish_sector(
    state: &Arc<Mutex<GateState>>,
    ready: &Arc<Condvar>,
    clock: &Arc<dyn GateClock>,
    policy: &SectorRatePolicy,
    outcome: PaceOutcome,
) {
    let now = clock.now();
    let mut guard = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.busy = false;
    guard.completed_requests = guard.completed_requests.saturating_add(1);
    let interval = next_interval(policy, &mut guard.rng);
    guard.next_allowed_at = now.checked_add(interval).unwrap_or(now);
    match outcome {
        PaceOutcome::Success => {
            guard.consecutive_failures = 0;
            guard.cooldown_until = None;
            guard.last_success_at = Some(unix_now());
        }
        PaceOutcome::Retryable => {
            guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
            guard.last_error_at = Some(unix_now());
            guard.last_error = Some("retryable upstream failure".to_owned());
        }
        PaceOutcome::Permanent => {
            guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
            guard.last_error_at = Some(unix_now());
            guard.last_error = Some("permanent upstream failure".to_owned());
        }
        PaceOutcome::RateLimited { retry_after_ms } => {
            guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
            guard.last_error_at = Some(unix_now());
            guard.last_error = Some("upstream rate limited".to_owned());
            let cooldown = retry_after_ms
                .map(Duration::from_millis)
                .unwrap_or_else(|| policy.cooldown());
            guard.cooldown_until = now.checked_add(cooldown);
        }
    }
    drop(guard);
    ready.notify_all();
}

fn next_interval(policy: &SectorRatePolicy, rng: &mut u64) -> Duration {
    let base = policy.min_interval();
    if policy.jitter_percent == 0 || base.is_zero() {
        return base;
    }
    let mut value = *rng;
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    *rng = value.max(1);
    let max_extra_ms = (base.as_millis() * u128::from(policy.jitter_percent) / 100)
        .min(u128::from(u64::MAX)) as u64;
    let extra_ms = if max_extra_ms == 0 {
        0
    } else {
        value % max_extra_ms.saturating_add(1)
    };
    base.saturating_add(Duration::from_millis(extra_ms))
}

// ---------------------------------------------------------------------------
// Independent F10 single-sector history limiter
// ---------------------------------------------------------------------------

/// Policy for TDX F10 single-sector history scraping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct F10HistoryPolicy {
    pub min_interval_ms: u64,
    pub jitter_percent: u8,
    pub daily_call_limit: u64,
}

impl Default for F10HistoryPolicy {
    fn default() -> Self {
        Self {
            min_interval_ms: F10_HISTORY_MIN_INTERVAL_MS,
            jitter_percent: 0,
            daily_call_limit: F10_HISTORY_DEFAULT_DAILY_CALL_LIMIT,
        }
    }
}

impl F10HistoryPolicy {
    /// Build a policy with a configurable daily cap. The 300ms floor cannot be
    /// lowered below `F10_HISTORY_MIN_INTERVAL_MS`.
    pub fn with_daily_limit(daily_call_limit: u64) -> Self {
        Self {
            daily_call_limit: daily_call_limit.max(1),
            ..Self::default()
        }
    }

    pub fn clamped(self) -> Self {
        Self {
            min_interval_ms: self.min_interval_ms.max(F10_HISTORY_MIN_INTERVAL_MS),
            jitter_percent: self.jitter_percent.min(50),
            daily_call_limit: self.daily_call_limit.max(1),
        }
    }

    pub fn min_interval(&self) -> Duration {
        Duration::from_millis(self.min_interval_ms.max(F10_HISTORY_MIN_INTERVAL_MS))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct F10HistoryDiagnostics {
    pub min_interval_ms: u64,
    pub daily_call_limit: u64,
    pub calls_today: u64,
    pub requests_started: u64,
    pub retries: u64,
    pub last_call_at: Option<i64>,
    pub date: String,
}

#[derive(Debug)]
struct F10GateState {
    busy: bool,
    next_allowed_at: Instant,
    date: String,
    calls_today: u64,
    requests_started: u64,
    retries: u64,
    last_call_at: Option<i64>,
    rng: u64,
}

/// Independent F10 single-sector history limiter: concurrency 1, minimum
/// interval 300ms, and a daily call cap reset per Shanghai calendar date.
#[derive(Clone)]
pub struct F10HistoryLimiter {
    policy: F10HistoryPolicy,
    clock: Arc<dyn GateClock>,
    state: Arc<Mutex<F10GateState>>,
    ready: Arc<Condvar>,
}

impl fmt::Debug for F10HistoryLimiter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("F10HistoryLimiter")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl F10HistoryLimiter {
    pub fn new(daily_call_limit: u64) -> Self {
        Self::with_policy(F10HistoryPolicy::with_daily_limit(daily_call_limit))
    }

    pub fn with_policy(policy: F10HistoryPolicy) -> Self {
        Self::with_clock(policy, Arc::new(SystemGateClock))
    }

    pub fn with_clock(policy: F10HistoryPolicy, clock: Arc<dyn GateClock>) -> Self {
        let policy = policy.clamped();
        let now = clock.now();
        let today = super::shanghai_today();
        Self {
            policy,
            clock,
            state: Arc::new(Mutex::new(F10GateState {
                busy: false,
                next_allowed_at: now,
                date: today,
                calls_today: 0,
                requests_started: 0,
                retries: 0,
                last_call_at: None,
                rng: seed(),
            })),
            ready: Arc::new(Condvar::new()),
        }
    }

    pub fn policy(&self) -> &F10HistoryPolicy {
        &self.policy
    }

    pub fn record_retry(&self) {
        let mut guard = self.lock();
        guard.retries = guard.retries.saturating_add(1);
    }

    pub fn diagnostics(&self) -> F10HistoryDiagnostics {
        let today = super::shanghai_today();
        let mut guard = self.lock();
        if guard.date != today {
            guard.date = today.clone();
            guard.calls_today = 0;
        }
        F10HistoryDiagnostics {
            min_interval_ms: self.policy.min_interval_ms.max(F10_HISTORY_MIN_INTERVAL_MS),
            daily_call_limit: self.policy.daily_call_limit,
            calls_today: guard.calls_today,
            requests_started: guard.requests_started,
            retries: guard.retries,
            last_call_at: guard.last_call_at,
            date: guard.date.clone(),
        }
    }

    /// Acquire one permit for a single-sector F10 history request.
    pub fn acquire(&self) -> Result<PacePermit, PaceError> {
        let today = super::shanghai_today();
        loop {
            let now = self.clock.now();
            let mut guard = self.lock();
            if guard.date != today {
                guard.date = today.clone();
                guard.calls_today = 0;
            }
            if guard.calls_today >= self.policy.daily_call_limit {
                return Err(PaceError::daily_limit(
                    self.policy.daily_call_limit,
                    guard.calls_today,
                ));
            }
            if guard.busy {
                drop(
                    self.ready
                        .wait(guard)
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                );
                continue;
            }
            if now < guard.next_allowed_at {
                let target = guard.next_allowed_at;
                drop(guard);
                self.clock.sleep_until(target);
                continue;
            }
            guard.busy = true;
            guard.calls_today = guard.calls_today.saturating_add(1);
            guard.requests_started = guard.requests_started.saturating_add(1);
            guard.last_call_at = Some(unix_now());
            let state = Arc::clone(&self.state);
            let ready = Arc::clone(&self.ready);
            let clock = Arc::clone(&self.clock);
            let policy = self.policy.clone();
            return Ok(PacePermit::new(UpstreamSource::F10, move |_, _| {
                let now = clock.now();
                let mut guard = state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let interval = next_interval(
                    &SectorRatePolicy {
                        min_interval_ms: policy.min_interval_ms,
                        jitter_percent: policy.jitter_percent,
                        ..SectorRatePolicy::default()
                    },
                    &mut guard.rng,
                );
                guard.busy = false;
                guard.next_allowed_at = now.checked_add(interval).unwrap_or(now);
                drop(guard);
                ready.notify_all();
            }));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, F10GateState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl RequestPacer for F10HistoryLimiter {
    fn before_request(&self, _source: UpstreamSource) -> Result<PacePermit, PaceError> {
        self.acquire()
    }
}

fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15)
        ^ 0x9e37_79b9_7f4a_7c15
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn shared_gate_serialises_and_enforces_interval_without_real_sleep() {
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let gate = SectorRateGate::with_clock(
            SectorRatePolicy {
                min_interval_ms: 5_000,
                jitter_percent: 0,
                ..SectorRatePolicy::for_test()
            },
            clock.clone(),
        );
        let first = gate.acquire(UpstreamSource::F10).unwrap();
        let start = clock.now();
        first.finish(PaceOutcome::Success);
        // Next permit advances virtual time by exactly the 5s floor.
        let second = gate.acquire(UpstreamSource::Eastmoney).unwrap();
        assert!(clock.now().duration_since(start) >= Duration::from_millis(5_000));
        second.finish(PaceOutcome::Success);
        let diagnostics = gate.diagnostics();
        assert_eq!(diagnostics.requests_started, 2);
        assert_eq!(diagnostics.completed_requests, 2);
        assert_eq!(diagnostics.consecutive_failures, 0);
    }

    #[test]
    fn rate_limit_sets_cooldown_and_refuses_without_waiting() {
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let gate = SectorRateGate::with_clock(
            SectorRatePolicy {
                min_interval_ms: 5_000,
                cooldown_seconds: 30,
                ..SectorRatePolicy::for_test()
            },
            clock.clone(),
        );
        let permit = gate.acquire(UpstreamSource::F10).unwrap();
        permit.finish(PaceOutcome::RateLimited {
            retry_after_ms: Some(10_000),
        });
        assert_eq!(gate.cooldown_remaining_ms(), 10_000);
        let error = gate.acquire(UpstreamSource::F10).unwrap_err();
        assert!(error.is_cooldown());
        clock.advance(Duration::from_millis(10_001));
        let permit = gate.acquire(UpstreamSource::F10).unwrap();
        permit.finish(PaceOutcome::Success);
        assert_eq!(gate.cooldown_remaining_ms(), 0);
    }

    #[test]
    fn operation_budget_refuses_further_permits() {
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let gate = SectorRateGate::with_clock(
            SectorRatePolicy {
                min_interval_ms: 0,
                operation_budget_ms: 10_000,
                ..SectorRatePolicy::for_test()
            },
            clock.clone(),
        );
        let started = clock.now();
        gate.begin_operation(started);
        let permit = gate.acquire(UpstreamSource::F10).unwrap();
        permit.finish(PaceOutcome::Success);
        clock.advance(Duration::from_millis(10_001));
        let error = gate.acquire(UpstreamSource::F10).unwrap_err();
        assert!(error.is_budget_exceeded());
    }

    #[test]
    fn f10_history_limiter_serialises_and_caps_daily_calls() {
        let clock = Arc::new(ManualGateClock::new(Instant::now()));
        let limiter = F10HistoryLimiter::with_clock(
            F10HistoryPolicy {
                min_interval_ms: 300,
                jitter_percent: 0,
                daily_call_limit: 2,
            },
            clock.clone(),
        );
        let start = clock.now();
        let first = limiter.acquire().unwrap();
        first.finish(PaceOutcome::Success);
        let second = limiter.acquire().unwrap();
        assert!(clock.now().duration_since(start) >= Duration::from_millis(300));
        second.finish(PaceOutcome::Success);
        let error = limiter.acquire().unwrap_err();
        assert!(error.is_daily_limit());
        let diagnostics = limiter.diagnostics();
        assert_eq!(diagnostics.calls_today, 2);
        assert_eq!(diagnostics.daily_call_limit, 2);
    }

    #[test]
    fn f10_history_policy_never_allows_interval_below_300ms() {
        let policy = F10HistoryPolicy {
            min_interval_ms: 10,
            jitter_percent: 99,
            daily_call_limit: 0,
        }
        .clamped();
        assert_eq!(policy.min_interval_ms, 300);
        assert_eq!(policy.jitter_percent, 50);
        assert_eq!(policy.daily_call_limit, 1);
    }
}
