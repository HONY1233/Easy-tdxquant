//! Shared outbound request pacing used by public HTTP clients.
//!
//! Public sources (F10/TQLEX, Eastmoney, Kaipanhong, Cailianshe, THS, helpers)
//! must not send concurrent bursts. [`RequestPacer`] is invoked at the actual
//! transport boundary so a single logical call that redirects, retries or pages
//! acquires one permit per real HTTP request. Implementations decide the
//! interval, jitter, serialisation and cooldown; this module only carries the
//! request outcome protocol.
//!
//! The trait requires `Debug` because the HTTP clients store it in their
//! `Debug`-derived configuration. Implementations must not print request
//! payloads, credentials or full responses.

use std::fmt;
use std::sync::Arc;

/// Coarse source label for diagnostics and policy decisions. It never carries
/// request data or credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum UpstreamSource {
    F10,
    Eastmoney,
    Kaipanhong,
    Cls,
    Ths,
    Helper,
    Other,
}

impl UpstreamSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::F10 => "f10",
            Self::Eastmoney => "eastmoney",
            Self::Kaipanhong => "kaipanhong",
            Self::Cls => "cls",
            Self::Ths => "ths",
            Self::Helper => "helper",
            Self::Other => "other",
        }
    }
}

/// Outcome reported by the caller when a permit's HTTP attempt finishes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaceOutcome {
    Success,
    /// Timeout, connection or 5xx; the caller may retry after backoff, but the
    /// retry still acquires a fresh permit.
    Retryable,
    /// 4xx such as 400/404 that must not be retried.
    Permanent,
    /// 403/429 and other explicit rate-limit responses. `retry_after_ms` wins
    /// over the configured cooldown when present.
    RateLimited {
        retry_after_ms: Option<u64>,
    },
}

/// Reason a pacer refused to issue a permit. Refusal happens before any
/// network work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaceError {
    kind: PaceErrorKind,
    message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PaceErrorKind {
    Cooldown { remaining_ms: u64 },
    BudgetExceeded { budget_ms: u64, elapsed_ms: u64 },
    RateLimited { retry_after_ms: Option<u64> },
    DailyLimit { limit: u64, used: u64 },
    Internal,
}

impl PaceError {
    pub fn cooldown(remaining_ms: u64) -> Self {
        Self {
            kind: PaceErrorKind::Cooldown { remaining_ms },
            message: format!(
                "upstream cooldown active; retry in {}ms",
                remaining_ms.max(1)
            ),
        }
    }

    pub fn budget_exceeded(budget_ms: u64, elapsed_ms: u64) -> Self {
        Self {
            kind: PaceErrorKind::BudgetExceeded {
                budget_ms,
                elapsed_ms,
            },
            message: format!("operation budget exceeded: {elapsed_ms}ms elapsed of {budget_ms}ms"),
        }
    }

    pub fn rate_limited(retry_after_ms: Option<u64>) -> Self {
        Self {
            kind: PaceErrorKind::RateLimited { retry_after_ms },
            message: "upstream rate limit active".to_owned(),
        }
    }

    pub fn daily_limit(limit: u64, used: u64) -> Self {
        Self {
            kind: PaceErrorKind::DailyLimit { limit, used },
            message: format!("daily upstream call limit reached ({used}/{limit})"),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            kind: PaceErrorKind::Internal,
            message: message.into(),
        }
    }

    pub fn kind(&self) -> &PaceErrorKind {
        &self.kind
    }

    pub fn remaining_ms(&self) -> Option<u64> {
        match self.kind {
            PaceErrorKind::Cooldown { remaining_ms } => Some(remaining_ms),
            _ => None,
        }
    }

    pub fn retry_after_ms(&self) -> Option<u64> {
        match self.kind {
            PaceErrorKind::RateLimited { retry_after_ms } => retry_after_ms,
            _ => None,
        }
    }

    pub fn is_cooldown(&self) -> bool {
        matches!(self.kind, PaceErrorKind::Cooldown { .. })
    }

    pub fn is_budget_exceeded(&self) -> bool {
        matches!(self.kind, PaceErrorKind::BudgetExceeded { .. })
    }

    pub fn is_daily_limit(&self) -> bool {
        matches!(self.kind, PaceErrorKind::DailyLimit { .. })
    }
}

impl fmt::Display for PaceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for PaceError {}

type FinishFn = dyn FnOnce(UpstreamSource, PaceOutcome) + Send;

/// One admitted request. Call [`PacePermit::finish`] with the attempt outcome.
/// Dropping without finishing reports a conservative retryable outcome so the
/// pacer never remains permanently busy.
pub struct PacePermit {
    source: UpstreamSource,
    finish: Option<Box<FinishFn>>,
    finished: bool,
}

impl fmt::Debug for PacePermit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PacePermit")
            .field("source", &self.source)
            .field("finished", &self.finished)
            .finish()
    }
}

impl PacePermit {
    pub fn new(
        source: UpstreamSource,
        finish: impl FnOnce(UpstreamSource, PaceOutcome) + Send + 'static,
    ) -> Self {
        Self {
            source,
            finish: Some(Box::new(finish)),
            finished: false,
        }
    }

    pub fn source(&self) -> UpstreamSource {
        self.source
    }

    pub fn finish(mut self, outcome: PaceOutcome) {
        if let Some(finish) = self.finish.take() {
            finish(self.source, outcome);
        }
        self.finished = true;
    }
}

impl Drop for PacePermit {
    fn drop(&mut self) {
        if let Some(finish) = self.finish.take() {
            finish(self.source, PaceOutcome::Retryable);
        }
    }
}

/// Shared outbound request boundary. Implementations must be cheap to clone via
/// `Arc` and safe across threads; the HTTP clients call it from their own
/// worker threads.
pub trait RequestPacer: Send + Sync + fmt::Debug {
    /// Blocks until one request may start, or refuses without sending anything.
    fn before_request(&self, source: UpstreamSource) -> Result<PacePermit, PaceError>;
}

/// A pacer handle stored by clients.
pub type SharedPacer = Arc<dyn RequestPacer>;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct CountPacer {
        calls: std::sync::atomic::AtomicUsize,
    }

    impl RequestPacer for CountPacer {
        fn before_request(&self, source: UpstreamSource) -> Result<PacePermit, PaceError> {
            let index = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(PacePermit::new(source, move |_, _| {
                assert!(index < usize::MAX);
            }))
        }
    }

    #[test]
    fn permit_reports_outcome_and_drop_is_safe() {
        let pacer = CountPacer {
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let permit = pacer.before_request(UpstreamSource::F10).unwrap();
        assert_eq!(permit.source(), UpstreamSource::F10);
        permit.finish(PaceOutcome::Success);
        let permit = pacer.before_request(UpstreamSource::Eastmoney).unwrap();
        assert!(format!("{permit:?}").contains("Eastmoney"));
        drop(permit);
        assert_eq!(pacer.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn pace_errors_expose_retry_metadata() {
        let cooldown = PaceError::cooldown(1234);
        assert!(cooldown.is_cooldown());
        assert_eq!(cooldown.remaining_ms(), Some(1234));
        let limited = PaceError::rate_limited(Some(90_000));
        assert_eq!(limited.retry_after_ms(), Some(90_000));
        let budget = PaceError::budget_exceeded(90_000, 90_001);
        assert!(budget.is_budget_exceeded());
    }
}
