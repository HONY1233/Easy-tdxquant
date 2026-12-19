//! Per-IP request budget for the data-out plane.
//!
//! Applied to the read-only data routes, the change feed and the live-quote
//! handshake — not to the console's own settings/health endpoints, so a
//! throttled data consumer never locks the operator out of the UI.
//!
//! A fixed one-minute window is used because the setting is expressed as
//! "requests per minute": a token bucket would spend the budget unevenly and
//! make the number in the UI a poor description of what actually happens.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const WINDOW: Duration = Duration::from_secs(60);

/// Buckets kept before stale ones are swept. A LAN has a handful of clients;
/// the cap only exists so a port scan cannot grow the map without bound.
const SWEEP_AT: usize = 4096;

struct Window {
    started: Instant,
    count: u32,
}

#[derive(Default)]
pub struct RateLimiter {
    windows: Mutex<HashMap<IpAddr, Window>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Ok(())` while the request is inside budget, otherwise the whole seconds
    /// the client should wait before the window resets.
    pub fn check(&self, ip: IpAddr, limit: u32) -> Result<(), u64> {
        self.check_at(ip, limit, Instant::now())
    }

    fn check_at(&self, ip: IpAddr, limit: u32, now: Instant) -> Result<(), u64> {
        if limit == 0 {
            return Ok(());
        }
        let mut windows = self.lock();
        if windows.len() >= SWEEP_AT {
            windows.retain(|_, window| now.duration_since(window.started) < WINDOW);
        }
        let window = windows.entry(ip).or_insert_with(|| Window {
            started: now,
            count: 0,
        });
        if now.duration_since(window.started) >= WINDOW {
            window.started = now;
            window.count = 0;
        }
        if window.count >= limit {
            let waited = now.duration_since(window.started);
            return Err(WINDOW.saturating_sub(waited).as_secs().max(1));
        }
        window.count += 1;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<IpAddr, Window>> {
        self.windows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn local() -> IpAddr {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    }

    #[test]
    fn allows_exactly_the_budget_then_refuses() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        for _ in 0..3 {
            assert!(limiter.check_at(local(), 3, now).is_ok());
        }
        let retry = match limiter.check_at(local(), 3, now) {
            Ok(()) => panic!("fourth request should be refused"),
            Err(retry) => retry,
        };
        assert!(retry > 0 && retry <= WINDOW.as_secs());
    }

    #[test]
    fn each_ip_has_its_own_window() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        let other = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
        assert!(limiter.check_at(local(), 1, now).is_ok());
        assert!(limiter.check_at(local(), 1, now).is_err());
        // 局域网里的另一台设备不该被同屋的人用完额度。
        assert!(limiter.check_at(other, 1, now).is_ok());
    }

    #[test]
    fn window_resets_after_a_minute() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        assert!(limiter.check_at(local(), 1, now).is_ok());
        assert!(limiter.check_at(local(), 1, now).is_err());
        let later = now + WINDOW + Duration::from_secs(1);
        assert!(limiter.check_at(local(), 1, later).is_ok());
    }

    #[test]
    fn zero_disables_the_budget() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        for _ in 0..10 {
            assert!(limiter.check_at(local(), 0, now).is_ok());
        }
    }
}
