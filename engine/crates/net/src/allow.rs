//! Named private hosts. One `--allow-host` opens one staging system and leaves the network around
//! it closed. Cloud metadata and link-local addresses stay closed no matter what is named.
use crate::guard::{is_localhost_name, is_private_ip, normalize_host};
use anvil_types::{Error, ErrorKind, Result};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The owner's own Chrome listens here. No run may reach it.
const OWNER_CHROME_PORT: u16 = 9222;
const METADATA_NAMES: &[&str] = &[
    "metadata",
    "metadata.google.internal",
    "metadata.goog",
    "instance-data",
    "instance-data.ec2.internal",
];

/// One exact host, with or without a port. Never a wildcard, a range or a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowHost {
    host: String,
    ip: Option<IpAddr>,
    port: Option<u16>,
    loopback: bool,
}

impl AllowHost {
    /// Accepts `erp-staging.example.com`, `10.20.0.15:8443` and `[fd12::5]:8443`. An address on this
    /// computer needs a port, so a local test server can be named without opening everything else here.
    pub fn parse(raw: &str) -> Result<Self> {
        let refuse = |why: &str| Error::new(ErrorKind::Parse, format!("`{raw}` cannot be an allowed host. {why}"));
        let plain_text = raw.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b));
        if raw.is_empty() || raw.len() > 260 || !plain_text {
            return Err(refuse("Name one host, like erp-staging.example.com or 10.20.0.15:8443."));
        }
        let (name, port) = match raw.rsplit_once(':') {
            Some((name, _)) if name.contains(':') && !name.starts_with('[') => {
                return Err(refuse("Put an IPv6 address in brackets, like [fd12::5]:8443."));
            }
            Some((name, digits)) if !raw.ends_with(']') => {
                let port = digits.parse::<u16>().ok().filter(|p| *p > 0 && digits.bytes().all(|b| b.is_ascii_digit()));
                (name, Some(port.ok_or_else(|| refuse("The port is a number from 1 to 65535."))?))
            }
            _ => (raw, None),
        };
        let (host, ip) = match url::Host::parse(name).map_err(|_| refuse("This is not a host name or an address."))? {
            url::Host::Domain(d) => (normalize_host(&d), None),
            url::Host::Ipv4(v) => (v.to_string(), Some(IpAddr::V4(v))),
            url::Host::Ipv6(v) => {
                let ip = unmapped(IpAddr::V6(v));
                (ip.to_string(), Some(ip))
            }
        };
        if host.is_empty() {
            return Err(refuse("This is not a host name or an address."));
        }
        let loopback = ip.map_or_else(|| is_localhost_name(&host), is_loopback);
        let closed = ip.is_some_and(|ip| is_cloud_metadata(ip) || (is_private_ip(ip) && !loopback && !is_site(ip)));
        if closed || is_metadata_name(&host) {
            return Err(refuse("Cloud metadata, link-local and reserved addresses are never opened."));
        }
        match (loopback, port) {
            (true, None) => Err(refuse("Name the port on this computer, like 127.0.0.1:8443.")),
            (true, Some(OWNER_CHROME_PORT)) => Err(refuse("Port 9222 belongs to the owner's own Chrome.")),
            _ => Ok(Self { host, ip, port, loopback }),
        }
    }

    fn names(&self, host: &str, port: u16) -> bool {
        let host = normalize_host(host);
        self.port.is_none_or(|p| p == port)
            && match (self.ip, host.parse::<IpAddr>()) {
                (Some(ip), Ok(asked)) => unmapped(asked) == ip,
                (None, Err(_)) => host == self.host,
                _ => false,
            }
    }

    /// A name for this computer reaches only this computer. Any other name reaches only site
    /// addresses, so a staging name that starts resolving to 127.0.0.1 is refused.
    fn reaches(&self, ip: IpAddr) -> bool {
        if self.loopback { is_loopback(ip) } else { is_site(ip) }
    }
}

impl fmt::Display for AllowHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ip {
            Some(IpAddr::V6(v)) => write!(f, "[{v}]")?,
            _ => write!(f, "{}", self.host)?,
        }
        self.port.map_or(Ok(()), |p| write!(f, ":{p}"))
    }
}

/// May `host:port`, resolved to `ip`, be reached because someone named it?
pub fn opens(list: &[AllowHost], host: &str, port: u16, ip: IpAddr) -> bool {
    !is_cloud_metadata(ip) && list.iter().any(|h| h.names(host, port) && h.reaches(ip))
}

/// The same question before a name like `localhost` has been resolved.
pub fn opens_localhost(list: &[AllowHost], host: &str, port: u16) -> bool {
    list.iter().any(|h| h.loopback && h.names(host, port))
}

fn unmapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

fn is_loopback(ip: IpAddr) -> bool {
    unmapped(ip).is_loopback()
}

/// Addresses a company gives its own machines: RFC 1918, unique local IPv6, and the shared
/// range that private access networks use.
fn is_site(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(v) => {
            let [a, b, _, _] = v.octets();
            a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) || (a == 100 && (64..=127).contains(&b))
        }
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// An IPv4 address carried inside an IPv6 one, in any of the forms a network may unwrap.
fn carried(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let join = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    match s {
        [0, 0, 0, 0, 0, 0xffff, hi, lo] | [0, 0, 0, 0, 0xffff, 0, hi, lo] | [0, 0, 0, 0, 0, 0, hi, lo] | [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => Some(join(hi, lo)),
        [0x2002, hi, lo, ..] => Some(join(hi, lo)),
        _ => None,
    }
}

/// The names cloud hosts give those services. A proxy may resolve a name for us, so the address
/// check alone would miss them.
pub fn is_metadata_name(host: &str) -> bool {
    METADATA_NAMES.contains(&normalize_host(host).as_str())
}

/// Services that hand out machine credentials or speak for the cloud host. AWS, Google Cloud,
/// Azure and Oracle share 169.254.169.254. The others are container and platform variants.
pub fn is_cloud_metadata(ip: IpAddr) -> bool {
    let v4 = match ip {
        IpAddr::V4(v) => Some(v),
        IpAddr::V6(v) => carried(v),
    };
    if let Some(v) = v4 {
        return matches!(
            v.octets(),
            [169, 254, 169, 254] | [169, 254, 170, 2 | 23] | [100, 100, 100, 200] | [168, 63, 129, 16] | [192, 0, 0, 192]
        );
    }
    matches!(ip, IpAddr::V6(v) if matches!(v.segments(), [0xfd00, 0x0ec2, ..] | [0xfd20, 0x00ce, ..]))
}
