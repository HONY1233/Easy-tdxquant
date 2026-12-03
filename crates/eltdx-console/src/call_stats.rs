//! Data-out call counters shown on the egress page.
//!
//! Counters are in memory on purpose: the number answers "is anything actually
//! using this address", not "how many requests have there ever been". A restart
//! resets the window, which matches the page reopening right after it.
//!
//! Only requests that pass the egress gate and the rate limit are counted, so a
//! disabled channel stays at zero and a throttled caller does not inflate the
//! figure by retrying against a 429.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

const DAY_SECS: u64 = 86_400;
const KEEP_DAYS: u64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Rest,
    Csv,
    Stream,
    Quotes,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub rest: u64,
    pub csv: u64,
    pub stream: u64,
    pub quotes: u64,
}

#[derive(Clone, Copy, Default)]
struct Day {
    rest: u64,
    csv: u64,
    stream: u64,
    quotes: u64,
}

impl Day {
    fn add(&mut self, channel: Channel) {
        match channel {
            Channel::Rest => self.rest += 1,
            Channel::Csv => self.csv += 1,
            Channel::Stream => self.stream += 1,
            Channel::Quotes => self.quotes += 1,
        }
    }

    fn accumulate(&self, totals: &mut Totals) {
        totals.rest += self.rest;
        totals.csv += self.csv;
        totals.stream += self.stream;
        totals.quotes += self.quotes;
    }
}

#[derive(Default)]
pub struct CallStats {
    days: Mutex<HashMap<u64, Day>>,
}

impl CallStats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, channel: Channel) {
        self.record_at(channel, crate::clock::now_epoch() as u64);
    }

    /// Calls per channel over the last seven days, today included.
    pub fn totals(&self) -> Totals {
        self.totals_at(crate::clock::now_epoch() as u64)
    }

    fn record_at(&self, channel: Channel, epoch_secs: u64) {
        let today = epoch_secs / DAY_SECS;
        let mut days = self.lock();
        days.retain(|day, _| day + KEEP_DAYS > today);
        days.entry(today).or_default().add(channel);
    }

    fn totals_at(&self, epoch_secs: u64) -> Totals {
        let today = epoch_secs / DAY_SECS;
        let mut days = self.lock();
        days.retain(|day, _| day + KEEP_DAYS > today);
        let mut totals = Totals::default();
        for day in days.values() {
            day.accumulate(&mut totals);
        }
        totals
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<u64, Day>> {
        self.days
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = DAY_SECS;

    #[test]
    fn counts_each_channel_separately() {
        let stats = CallStats::new();
        let now = 1_900_000_000;
        stats.record_at(Channel::Rest, now);
        stats.record_at(Channel::Rest, now);
        stats.record_at(Channel::Csv, now);
        stats.record_at(Channel::Stream, now);
        stats.record_at(Channel::Quotes, now);
        assert_eq!(
            stats.totals_at(now),
            Totals {
                rest: 2,
                csv: 1,
                stream: 1,
                quotes: 1,
            }
        );
    }

    #[test]
    fn only_the_last_seven_days_are_kept() {
        let stats = CallStats::new();
        let now = 1_900_000_000;
        stats.record_at(Channel::Rest, now - 8 * DAY);
        stats.record_at(Channel::Rest, now - 6 * DAY);
        stats.record_at(Channel::Rest, now);
        assert_eq!(stats.totals_at(now).rest, 2);
        // 过期的那一天在读取时就被清掉了，内存不会随时间无限增长。
        assert_eq!(stats.lock().len(), 2);
    }
}
