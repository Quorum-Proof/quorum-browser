use crate::allow::{is_cloud_metadata, is_metadata_name, opens, opens_localhost, AllowHost};
use anvil_types::{Error, ErrorKind, Result};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;

pub trait DnsResolver: Send + Sync {
    fn resolve(
        &self,
        host: &str,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>>> + Send + '_>>;
}

pub struct SystemDnsResolver;

impl DnsResolver for SystemDnsResolver {
    fn resolve(
        &self,
        host: &str,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>>> + Send + '_>> {
        let host = host.to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|e| Error::new(ErrorKind::Dns, format!("DNS lookup failed for {host}: {e}")))?
                .collect();
            if addrs.is_empty() {
                return Err(Error::new(
                    ErrorKind::Dns,
                    format!("DNS lookup returned no addresses for {host}"),
                ));
            }
            Ok(addrs)
        })
    }
}

pub type SharedResolver = Arc<dyn DnsResolver>;

pub fn normalize_host(host: &str) -> String {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    unbracketed.trim_end_matches('.').to_ascii_lowercase()
}

pub fn is_localhost_name(host: &str) -> bool {
    let h = normalize_host(host);
    h == "localhost"
        || h.ends_with(".localhost")
        || h == "localhost.localdomain"
        || h.ends_with(".localhost.localdomain")
}

pub fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _d] = ip.octets();
    // 0.0.0.0/8 ("this network")
    a == 0
        // 10.0.0.0/8 (RFC 1918)
        || a == 10
        // 100.64.0.0/10 (RFC 6598 CGNAT)
        || (a == 100 && (64..=127).contains(&b))
        // 127.0.0.0/8 (loopback)
        || a == 127
        // 169.254.0.0/16 (link-local & cloud metadata)
        || (a == 169 && b == 254)
        // 172.16.0.0/12 (RFC 1918)
        || (a == 172 && (16..=31).contains(&b))
        // 192.0.0.0/24 (IETF protocol assignments)
        || (a == 192 && b == 0 && c == 0)
        // 192.0.2.0/24 (TEST-NET-1)
        || (a == 192 && b == 0 && c == 2)
        // 192.88.99.0/24 (deprecated 6to4 relay)
        || (a == 192 && b == 88 && c == 99)
        // 192.168.0.0/16 (RFC 1918)
        || (a == 192 && b == 168)
        // 198.18.0.0/15 (benchmarking)
        || (a == 198 && (18..=19).contains(&b))
        // 198.51.100.0/24 (TEST-NET-2)
        || (a == 198 && b == 51 && c == 100)
        // 203.0.113.0/24 (TEST-NET-3)
        || (a == 203 && b == 0 && c == 113)
        // 224.0.0.0/4 (multicast) and 240.0.0.0/4 (reserved + broadcast)
        || a >= 224
}

pub fn is_private_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return true;
    }

    // ::ffff:a.b.c.d (IPv4-mapped IPv6)
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_ipv4(v4);
    }

    let s = ip.segments();

    // ::/96 (deprecated IPv4-compatible IPv6 ::a.b.c.d)
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0 {
        return true;
    }

    // ::ffff:0:0:0/96 (RFC 2765 IPv4-translated)
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0xffff && s[5] == 0 {
        return true;
    }

    // 64:ff9b::/96 (RFC 6052 well-known NAT64) -> inspect embedded IPv4
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0 {
        let embedded = Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        );
        return is_private_ipv4(embedded);
    }

    // 64:ff9b:1::/48 (RFC 8215 local-use NAT64)
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0x0001 {
        return true;
    }

    // 100::/64 (RFC 6666 discard-only)
    if s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0 {
        return true;
    }

    // 2001::/32 (Teredo: non-global tunnel and embeds XOR'd IPv4 in low 32 bits)
    if s[0] == 0x2001 && s[1] == 0x0000 {
        return true;
    }

    // 2001:2::/48 (benchmarking)
    if s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0x0000 {
        return true;
    }

    // 2001:10::/28 (ORCHID) and 2001:20::/28 (ORCHIDv2)
    if s[0] == 0x2001 && ((s[1] & 0xfff0) == 0x0010 || (s[1] & 0xfff0) == 0x0020) {
        return true;
    }

    // 2001:db8::/32 (documentation)
    if s[0] == 0x2001 && s[1] == 0x0db8 {
        return true;
    }

    // 2002::/16 (6to4) -> inspect embedded IPv4 in segments[1..=2]
    if s[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (s[1] >> 8) as u8,
            s[1] as u8,
            (s[2] >> 8) as u8,
            s[2] as u8,
        );
        return is_private_ipv4(embedded);
    }

    // fc00::/7 (Unique Local Addresses)
    if (s[0] & 0xfe00) == 0xfc00 {
        return true;
    }

    // fe80::/10 (Link-Local) and fec0::/10 (deprecated Site-Local)
    if (s[0] & 0xffc0) == 0xfe80 || (s[0] & 0xffc0) == 0xfec0 {
        return true;
    }

    false
}

pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_ipv4(v4),
        IpAddr::V6(v6) => is_private_ipv6(v6),
    }
}

fn refuse_metadata(ip: IpAddr, host: &str) -> Result<()> {
    if !is_cloud_metadata(ip) {
        return Ok(());
    }
    Err(Error::new(
        ErrorKind::Blocked,
        format!("blocked cloud metadata address {ip} (host {host}). No option opens it"),
    ))
}

pub fn check_ip_allowed(
    addr: SocketAddr,
    host: &str,
    allow_private: bool,
    allow_hosts: &[AllowHost],
    test_allowed_addr: Option<SocketAddr>,
) -> Result<()> {
    refuse_metadata(addr.ip(), host)?;
    if allow_private {
        return Ok(());
    }
    if let Some(allowed) = test_allowed_addr {
        if addr == allowed {
            return Ok(());
        }
    }
    if is_private_ip(addr.ip()) && !opens(allow_hosts, host, addr.port(), addr.ip()) {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!(
                "blocked connection to private/non-global address {} (host {})",
                addr.ip(),
                host
            ),
        ));
    }
    Ok(())
}

pub fn check_host_blocked(host: &str, block_hosts: &[String]) -> Result<()> {
    let norm = normalize_host(host);
    for raw_pattern in block_hosts {
        let pat = raw_pattern.trim();
        if pat.is_empty() {
            continue;
        }
        let pat_lower = pat.to_ascii_lowercase();
        let matched = if let Some(suffix) = pat_lower.strip_prefix("*.") {
            let suffix = suffix.trim_end_matches('.');
            !suffix.is_empty()
                && norm.len() > suffix.len() + 1
                && norm.ends_with(suffix)
                && norm.as_bytes()[norm.len() - suffix.len() - 1] == b'.'
        } else {
            let clean = normalize_host(pat_lower.trim_start_matches('.'));
            !clean.is_empty()
                && (norm == clean
                    || (norm.len() > clean.len() + 1
                        && norm.ends_with(&clean)
                        && norm.as_bytes()[norm.len() - clean.len() - 1] == b'.'))
        };
        if matched {
            return Err(Error::new(
                ErrorKind::Blocked,
                format!("host blocked by block_hosts policy: {norm}"),
            ));
        }
    }
    Ok(())
}

/// Checks literal IP and localhost names before dialing or forwarding to a proxy.
pub fn precheck_target_host(host: &str, port: u16, allow_private: bool, allow_hosts: &[AllowHost]) -> Result<()> {
    let norm = normalize_host(host);
    let literal = norm.parse::<IpAddr>().ok();
    if let Some(ip) = literal {
        refuse_metadata(ip, host)?;
    }
    if is_metadata_name(&norm) {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("blocked cloud metadata name {norm}. No option opens it"),
        ));
    }
    if allow_private {
        return Ok(());
    }
    if is_localhost_name(&norm) && !opens_localhost(allow_hosts, &norm, port) {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("blocked connection to private host: {norm}"),
        ));
    }
    if let Some(ip) = literal {
        if is_private_ip(ip) && !opens(allow_hosts, &norm, port, ip) {
            return Err(Error::new(
                ErrorKind::Blocked,
                format!("blocked connection to private/non-global IP: {ip}"),
            ));
        }
    }
    Ok(())
}
