use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hickory_resolver::config::{
    LookupIpStrategy, NameServerConfig, Protocol, ResolverConfig, ResolverOpts,
    ServerOrderingStrategy,
};
use hickory_resolver::TokioAsyncResolver;

use super::control::{connection, Control};
use super::ResolverPolicy;
use crate::{Error, ErrorKind, Result, TimeoutPhase};

const DNS_CACHE_TTL: Duration = Duration::from_secs(60);
const DNS_CACHE_MAX_ENTRIES: usize = 64;

#[derive(Clone, Debug)]
struct CachedAddresses {
    addresses: Vec<IpAddr>,
    expires_at: Instant,
}

/// Bounded in-process DNS result cache. Entries expire quickly, failures are
/// never cached, and lock poisoning only disables the cache instead of failing
/// an otherwise healthy lookup.
#[derive(Clone, Debug)]
pub(crate) struct ResolverCache {
    entries: Arc<Mutex<HashMap<String, CachedAddresses>>>,
}

impl ResolverCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn get(&self, host: &str) -> Option<Vec<IpAddr>> {
        let mut entries = self.entries.lock().ok()?;
        let key = host.to_ascii_lowercase();
        let now = Instant::now();
        let entry = entries.get(&key)?;
        if entry.expires_at <= now {
            entries.remove(&key);
            return None;
        }
        Some(entry.addresses.clone())
    }

    fn put(&self, host: &str, addresses: &[IpAddr]) {
        if addresses.is_empty() {
            return;
        }
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        let now = Instant::now();
        entries.retain(|_, entry| entry.expires_at > now);
        if entries.len() >= DNS_CACHE_MAX_ENTRIES {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.expires_at)
                .map(|(key, _)| key.clone())
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            host.to_ascii_lowercase(),
            CachedAddresses {
                addresses: addresses.to_vec(),
                expires_at: now + DNS_CACHE_TTL,
            },
        );
    }
}

fn usable_nameserver(server: &NameServerConfig) -> bool {
    match server.socket_addr {
        SocketAddr::V4(address) => {
            let ip = address.ip();
            !ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast()
        }
        SocketAddr::V6(address) => {
            let ip = *address.ip();
            if ip.is_unspecified() || ip.is_multicast() {
                return false;
            }
            let first = ip.segments()[0];
            // fec0::/10 site-local placeholders and unscoped link-local DNS
            // addresses (returned by Windows virtual adapters) cannot be
            // routed from a fresh socket; trying them only burns the deadline.
            if (first & 0xffc0) == 0xfec0 {
                return false;
            }
            if (first & 0xffc0) == 0xfe80 && address.scope_id() == 0 {
                return false;
            }
            true
        }
    }
}

fn bounded_system_config(config: ResolverConfig, prefer_ipv4: bool) -> ResolverConfig {
    let mut servers = Vec::new();
    let mut seen = HashSet::new();
    for server in config.name_servers() {
        if !usable_nameserver(server) {
            continue;
        }
        let key = (server.socket_addr, matches!(server.protocol, Protocol::Tcp));
        if seen.insert(key) {
            servers.push(server.clone());
        }
    }
    if prefer_ipv4 {
        servers.sort_by_key(|server| server.socket_addr.is_ipv6());
    }
    ResolverConfig::from_parts(config.domain().cloned(), config.search().to_vec(), servers)
}

fn socket_addresses(
    addresses: impl IntoIterator<Item = IpAddr>,
    port: u16,
    prefer_ipv4: bool,
    control: &Control,
) -> Result<Vec<SocketAddr>> {
    let mut output = Vec::new();
    for ip in addresses {
        control.check(TimeoutPhase::Resolve)?;
        let address = SocketAddr::new(ip, port);
        if !output.contains(&address) {
            if output.len() >= 64 {
                return Err(Error::new(
                    ErrorKind::LimitExceeded,
                    "F10 DNS returned too many addresses",
                ));
            }
            output.push(address);
        }
    }
    if prefer_ipv4 {
        output.sort_by_key(|address| address.is_ipv6());
    }
    if output.is_empty() {
        return Err(Error::new(
            ErrorKind::Connection,
            "F10 DNS lookup returned no addresses",
        ));
    }
    Ok(output)
}

/// Async DNS runs entirely inside the operation's owned Tokio runtime. Dropping
/// that runtime drops outstanding UDP/TCP DNS work; no blocking getaddrinfo or
/// detached DNS thread exists on this path.
pub(crate) async fn addresses(
    host: &str,
    port: u16,
    prefer_ipv4: bool,
    policy: &ResolverPolicy,
    cache: &ResolverCache,
    control: &Control,
) -> Result<Vec<SocketAddr>> {
    control.check(TimeoutPhase::Resolve)?;
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    if let Some(addresses) = cache.get(host) {
        return socket_addresses(addresses, port, prefer_ipv4, control);
    }
    let (system_config, mut options) = match policy {
        ResolverPolicy::Bounded => hickory_resolver::system_conf::read_system_conf()
            .map_err(|error| connection(error, "cannot read system DNS configuration"))?,
        ResolverPolicy::Nameservers(servers) => {
            let mut config = ResolverConfig::new();
            for &address in servers {
                config.add_name_server(NameServerConfig::new(address, Protocol::Udp));
            }
            (config, ResolverOpts::default())
        }
    };
    control.check(TimeoutPhase::Resolve)?;
    let config = match policy {
        ResolverPolicy::Bounded => bounded_system_config(system_config, prefer_ipv4),
        ResolverPolicy::Nameservers(_) => system_config,
    };
    options.timeout = Duration::from_secs(2).min(
        control
            .deadline
            .saturating_duration_since(std::time::Instant::now()),
    );
    options.attempts = 1;
    options.cache_size = 0;
    options.shuffle_dns_servers = false;
    if matches!(policy, ResolverPolicy::Bounded) && prefer_ipv4 {
        options.server_ordering_strategy = ServerOrderingStrategy::UserProvidedOrder;
    }
    options.ip_strategy = LookupIpStrategy::Ipv4AndIpv6;
    let resolver = TokioAsyncResolver::tokio(config, options);
    let result = control
        .wait(TimeoutPhase::Resolve, async {
            resolver
                .lookup_ip(host)
                .await
                .map_err(|error| connection(error, "F10 DNS lookup failed"))
        })
        .await?;
    let addresses: Vec<IpAddr> = result.iter().collect();
    cache.put(host, &addresses);
    socket_addresses(addresses, port, prefer_ipv4, control)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn name_server(address: SocketAddr, protocol: Protocol) -> NameServerConfig {
        NameServerConfig::new(address, protocol)
    }

    #[test]
    fn system_config_filters_placeholders_and_prefers_ipv4() {
        let placeholder = name_server(
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0xfec0, 0, 0, 0xffff, 0, 0, 0, 1)),
                53,
            ),
            Protocol::Udp,
        );
        let unscoped_link_local = name_server(
            SocketAddr::new(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 1, 0, 0, 1)), 53),
            Protocol::Udp,
        );
        let ipv6 = name_server(
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0x2400, 0x3200, 0, 0, 0, 0, 0, 1)),
                53,
            ),
            Protocol::Udp,
        );
        let ipv4 = name_server(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 0, 1)), 53),
            Protocol::Udp,
        );
        let duplicate_ipv4 = ipv4.clone();
        let mut config = ResolverConfig::new();
        for server in [placeholder, unscoped_link_local, ipv6, ipv4, duplicate_ipv4] {
            config.add_name_server(server);
        }
        let bounded = bounded_system_config(config, true);
        let addresses: Vec<_> = bounded
            .name_servers()
            .iter()
            .map(|server| server.socket_addr)
            .collect();
        assert_eq!(
            addresses,
            vec![
                SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 0, 1)), 53),
                SocketAddr::new(
                    IpAddr::V6(Ipv6Addr::new(0x2400, 0x3200, 0, 0, 0, 0, 0, 1)),
                    53
                ),
            ]
        );
    }

    #[test]
    fn cache_returns_before_expiry_and_skips_empty_results() {
        let cache = ResolverCache::new();
        let addresses = vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))];
        cache.put("Example.Test", &addresses);
        assert_eq!(cache.get("example.test"), Some(addresses));
        cache.put("empty.test", &[]);
        assert_eq!(cache.get("empty.test"), None);

        let mut entries = cache.entries.lock().unwrap();
        entries.insert(
            "expired.test".to_owned(),
            CachedAddresses {
                addresses: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
                expires_at: Instant::now() - Duration::from_secs(1),
            },
        );
        drop(entries);
        assert_eq!(cache.get("expired.test"), None);
    }
}
