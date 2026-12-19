//! One-time WebSocket tickets.
//!
//! A browser tab can carry the session cookie on the handshake, but a plain
//! WebSocket client (and some embedded clients) cannot set an
//! `Authorization` header. Handing such a client the long-lived token in the
//! URL would put a permanent credential into logs and browsing history, so the
//! console trades it for a 30-second, single-use ticket bound to the client IP.
//!
//! Tickets live only in memory: a restart invalidates every outstanding one,
//! which is also when the page reconnects anyway.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const TICKET_TTL: Duration = Duration::from_secs(30);

/// Upper bound on outstanding tickets, so an authenticated caller looping over
/// `/api/ws-ticket` cannot grow this map without limit.
const MAX_TICKETS: usize = 1024;

struct Ticket {
    ip: IpAddr,
    expires_at: Instant,
}

#[derive(Default)]
pub struct TicketStore {
    tickets: Mutex<HashMap<String, Ticket>>,
}

impl TicketStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mints a ticket for `ip`, sweeping expired ones first.
    pub fn issue(&self, ip: IpAddr) -> String {
        self.issue_at(ip, Instant::now())
    }

    fn issue_at(&self, ip: IpAddr, now: Instant) -> String {
        let mut tickets = self.lock();
        tickets.retain(|_, ticket| ticket.expires_at > now);
        if tickets.len() >= MAX_TICKETS {
            // Every entry is still valid here; the one closest to expiring is
            // the least useful to keep.
            let oldest = tickets
                .iter()
                .min_by_key(|(_, ticket)| ticket.expires_at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                tickets.remove(&oldest);
            }
        }
        let ticket = crate::auth::random_token();
        tickets.insert(
            ticket.clone(),
            Ticket {
                ip,
                expires_at: now + TICKET_TTL,
            },
        );
        ticket
    }

    /// Consumes `ticket` if it belongs to `ip` and has not expired.
    ///
    /// A wrong IP or an expired entry leaves the ticket in place: it is not a
    /// credential anyone can guess, and removing it would let an unrelated
    /// client cancel a legitimate handshake.
    pub fn consume(&self, ticket: &str, ip: IpAddr) -> bool {
        self.consume_at(ticket, ip, Instant::now())
    }

    fn consume_at(&self, ticket: &str, ip: IpAddr, now: Instant) -> bool {
        let mut tickets = self.lock();
        let Some(entry) = tickets.get(ticket) else {
            return false;
        };
        if entry.ip != ip || entry.expires_at <= now {
            return false;
        }
        tickets.remove(ticket);
        true
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Ticket>> {
        self.tickets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, last))
    }

    #[test]
    fn a_ticket_works_once_and_only_for_the_issuing_ip() {
        let store = TicketStore::new();
        let ticket = store.issue(ip(1));
        assert!(!store.consume(&ticket, ip(2)));
        // 换 IP 失败不该把票作废，否则同屋的人可以顺手废掉正常握手。
        assert!(store.consume(&ticket, ip(1)));
        assert!(!store.consume(&ticket, ip(1)));
    }

    #[test]
    fn tickets_expire_after_the_ttl() {
        let store = TicketStore::new();
        let now = Instant::now();
        let ticket = store.issue_at(ip(1), now);
        assert!(!store.consume_at(&ticket, ip(1), now + TICKET_TTL + Duration::from_secs(1)));
        // 过期判断不该顺手把票删掉：30 秒内仍应可用。
        assert!(store.consume_at(&ticket, ip(1), now + Duration::from_secs(1)));
    }

    #[test]
    fn unknown_tickets_are_rejected() {
        let store = TicketStore::new();
        assert!(!store.consume("deadbeef", ip(1)));
    }

    #[test]
    fn issuing_sweeps_expired_entries() {
        let store = TicketStore::new();
        let now = Instant::now();
        for _ in 0..8 {
            let _ = store.issue_at(ip(1), now);
        }
        let _ = store.issue_at(ip(1), now + TICKET_TTL + Duration::from_secs(1));
        assert_eq!(store.lock().len(), 1);
    }
}
