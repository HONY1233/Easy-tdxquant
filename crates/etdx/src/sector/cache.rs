//! TTL cache with same-key single-flight for Sector Center reads.
//!
//! Only one caller loads a given key at a time. Concurrent callers for the
//! same key wait for the leader and receive the same success or error result;
//! failures are never cached. Entries are bounded and expire by TTL.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

/// TTL for optional sector refresh cache entries (mirrors the console cache).
pub const SECTOR_CACHE_TTL: Duration = Duration::from_secs(60);
/// TTL for the local `stock_belongs` lookup cache.
pub const SECTOR_STOCK_BELONGS_CACHE_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorCacheLookup {
    /// Served from a non-expired entry.
    Hit,
    /// This caller loaded the value.
    Loaded,
    /// Waited for another caller's in-flight load.
    Coalesced,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SectorCacheStats {
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub coalesced: u64,
}

#[derive(Debug)]
struct CacheEntry {
    value: Value,
    inserted_at: Instant,
    expires_at: Instant,
}

struct Pending {
    result: Mutex<Option<Result<Value, String>>>,
    ready: Condvar,
}

impl Pending {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    fn complete(&self, result: Result<Value, String>) {
        let mut guard = self
            .result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            *guard = Some(result);
        }
        drop(guard);
        self.ready.notify_all();
    }

    fn wait(&self) -> Result<Value, String> {
        let mut guard = self
            .result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while guard.is_none() {
            guard = self
                .ready
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        guard
            .clone()
            .unwrap_or_else(|| Err("cache loader cancelled".to_owned()))
    }
}

/// Guard that resolves a pending entry with an error if the leader unwinds or
/// is dropped before completing, so waiters can never hang forever.
struct PendingGuard {
    pending: Arc<Pending>,
    completed: bool,
}

impl PendingGuard {
    fn new(pending: Arc<Pending>) -> Self {
        Self {
            pending,
            completed: false,
        }
    }

    fn complete(mut self, result: Result<Value, String>) {
        self.pending.complete(result);
        self.completed = true;
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if !self.completed {
            self.pending
                .complete(Err("cache loader did not complete".to_owned()));
        }
    }
}

struct CacheState {
    entries: HashMap<String, CacheEntry>,
    pending: HashMap<String, Arc<Pending>>,
    hits: u64,
    misses: u64,
    coalesced: u64,
}

/// Bounded TTL cache with single-flight loading.
pub struct SectorTtlCache {
    ttl: Duration,
    max_entries: usize,
    state: Mutex<CacheState>,
}

impl std::fmt::Debug for SectorTtlCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SectorTtlCache")
            .field("ttl", &self.ttl)
            .field("max_entries", &self.max_entries)
            .finish_non_exhaustive()
    }
}

impl SectorTtlCache {
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries: max_entries.max(1),
            state: Mutex::new(CacheState {
                entries: HashMap::new(),
                pending: HashMap::new(),
                hits: 0,
                misses: 0,
                coalesced: 0,
            }),
        }
    }

    /// Fetch a non-expired value without loading. Used by read-only status or
    /// LLM context paths that must never trigger network work.
    pub fn peek(&self, key: &str) -> Option<Value> {
        let now = Instant::now();
        let mut state = self.lock();
        let expired = state
            .entries
            .get(key)
            .is_some_and(|entry| entry.expires_at <= now);
        if expired {
            state.entries.remove(key);
            return None;
        }
        state.entries.get(key).map(|entry| entry.value.clone())
    }

    pub fn stats(&self) -> SectorCacheStats {
        let state = self.lock();
        SectorCacheStats {
            entries: state.entries.len(),
            hits: state.hits,
            misses: state.misses,
            coalesced: state.coalesced,
        }
    }

    pub fn invalidate(&self, key: &str) {
        self.lock().entries.remove(key);
    }

    /// Return a cached value or load it with `loader`, coalescing concurrent
    /// callers for the same key. Loader errors are returned to every waiter and
    /// are not cached.
    pub fn get_or_load<F>(&self, key: &str, loader: F) -> Result<(Value, SectorCacheLookup), String>
    where
        F: FnOnce() -> Result<Value, String>,
    {
        let now = Instant::now();
        let pending = {
            let mut state = self.lock();
            if let Some(entry) = state.entries.get(key) {
                if entry.expires_at > now {
                    let value = entry.value.clone();
                    state.hits = state.hits.saturating_add(1);
                    return Ok((value, SectorCacheLookup::Hit));
                }
                state.entries.remove(key);
            }
            if let Some(pending) = state.pending.get(key).cloned() {
                state.coalesced = state.coalesced.saturating_add(1);
                Some(pending)
            } else {
                let pending = Arc::new(Pending::new());
                state.pending.insert(key.to_owned(), Arc::clone(&pending));
                state.misses = state.misses.saturating_add(1);
                let guard = PendingGuard::new(Arc::clone(&pending));
                drop(state);
                let result = loader();
                // Remove the pending slot before publishing so the next caller
                // either hits the fresh entry or becomes a new leader.
                let store = result.as_ref().ok().cloned();
                if let Some(value) = store {
                    self.store(key, value);
                }
                self.lock().pending.remove(key);
                guard.complete(result.clone());
                return result.map(|value| (value, SectorCacheLookup::Loaded));
            }
        };
        match pending {
            Some(pending) => pending
                .wait()
                .map(|value| (value, SectorCacheLookup::Coalesced)),
            None => unreachable!("pending or loader path always returns"),
        }
    }

    fn store(&self, key: &str, value: Value) {
        let now = Instant::now();
        let expires_at = now.checked_add(self.ttl).unwrap_or(now);
        let mut state = self.lock();
        state.entries.retain(|_, entry| entry.expires_at > now);
        if state.entries.len() >= self.max_entries && !state.entries.contains_key(key) {
            if let Some(oldest) = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.inserted_at)
                .map(|(key, _)| key.clone())
            {
                state.entries.remove(&oldest);
            }
        }
        state.entries.insert(
            key.to_owned(),
            CacheEntry {
                value,
                inserted_at: now,
                expires_at,
            },
        );
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CacheState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    use serde_json::json;

    use super::*;

    #[test]
    fn caches_within_ttl_and_expires_afterward() {
        let cache = SectorTtlCache::new(Duration::from_millis(20), 8);
        let calls = AtomicUsize::new(0);
        let (first, status) = cache
            .get_or_load("k", || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"v": 1}))
            })
            .unwrap();
        assert_eq!(status, SectorCacheLookup::Loaded);
        assert_eq!(first["v"], 1);
        let (second, status) = cache
            .get_or_load("k", || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"v": 2}))
            })
            .unwrap();
        assert_eq!(status, SectorCacheLookup::Hit);
        assert_eq!(second["v"], 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cache.peek("k"), Some(json!({"v": 1})));
        std::thread::sleep(Duration::from_millis(30));
        assert!(cache.peek("k").is_none());
        let (third, status) = cache
            .get_or_load("k", || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"v": 3}))
            })
            .unwrap();
        assert_eq!(status, SectorCacheLookup::Loaded);
        assert_eq!(third["v"], 3);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn concurrent_callers_coalesce_and_share_errors() {
        let cache = Arc::new(SectorTtlCache::new(Duration::from_secs(30), 4));
        let calls = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let leader = {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            std::thread::spawn(move || {
                cache.get_or_load("key", || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(json!({"ok": true}))
                })
            })
        };
        started_rx.recv().unwrap();
        let follower = {
            let cache = Arc::clone(&cache);
            std::thread::spawn(move || {
                cache.get_or_load("key", || Err("should not run".to_owned()))
            })
        };
        // Give the follower time to register as a waiter.
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        release_tx.send(()).unwrap();
        let (leader_result, follower_result) = (leader.join().unwrap(), follower.join().unwrap());
        assert_eq!(leader_result.unwrap().1, SectorCacheLookup::Loaded);
        assert_eq!(follower_result.unwrap().1, SectorCacheLookup::Coalesced);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let stats = cache.stats();
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.coalesced, 1);

        // Failures are shared with waiters and never cached.
        let error_cache = Arc::new(SectorTtlCache::new(Duration::from_secs(30), 4));
        let failed = error_cache.get_or_load("bad", || Err("boom".to_owned()));
        assert_eq!(failed.unwrap_err(), "boom");
        assert_eq!(error_cache.stats().entries, 0);
        let recovered = error_cache
            .get_or_load("bad", || Ok(json!({"recovered": true})))
            .unwrap();
        assert_eq!(recovered.0["recovered"], true);
    }
}
