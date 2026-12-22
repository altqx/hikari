use std::fmt;
use std::net::IpAddr;

use url::{Host, Url};

use crate::environment;

const USUAL_PROXY_PORT: u16 = 1080;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProxyKind {
    Http,
    Https,
    Socks4,
    Socks5,
}

/// The proxy that the system wants for one address.
#[derive(Clone, PartialEq, Eq)]
pub struct SystemProxy {
    pub(crate) kind: ProxyKind,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) address: Url,
}

impl fmt::Debug for SystemProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} proxy {}:{}", self.kind, self.host, self.port)
    }
}

impl SystemProxy {
    /// Reads `host:port` or an address such as `http://user:password@host:port`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let with_scheme = if text.contains("://") {
            text.to_owned()
        } else {
            format!("http://{text}")
        };
        let mut address = Url::parse(&with_scheme).ok()?;
        let kind = match address.scheme() {
            "http" => ProxyKind::Http,
            "https" => ProxyKind::Https,
            "socks4" | "socks4a" => ProxyKind::Socks4,
            "socks" | "socks5" | "socks5h" => ProxyKind::Socks5,
            _ => return None,
        };
        let host = address.host_str().filter(|host| !host.is_empty())?;
        let host = host.trim_matches(['[', ']']).to_owned();
        let port = address.port_or_known_default().unwrap_or(USUAL_PROXY_PORT);
        // The proxy looks the site up, which can be the only one that knows its name.
        let scheme = match kind {
            ProxyKind::Socks4 => "socks4a",
            ProxyKind::Socks5 => "socks5h",
            ProxyKind::Http | ProxyKind::Https => "",
        };
        if !scheme.is_empty() {
            let rest = address.as_str().split_once("://")?.1;
            address = Url::parse(&format!("{scheme}://{rest}")).ok()?;
            address.set_port(Some(port)).ok()?;
        }
        Some(Self {
            kind,
            host,
            port,
            address,
        })
    }
}

/// The proxy to reach `address` with, as the user set it up, or `None` to go there directly.
/// This computer's own addresses never get one.
///
/// It can take seconds while Windows runs a proxy script, so call it off the window's thread.
pub fn system_proxy_for(address: &Url) -> Option<SystemProxy> {
    let host = address.host()?;
    if is_this_computer(&host) {
        return None;
    }
    match environment::proxy_for(address, |name| std::env::var(name).ok()) {
        environment::Choice::Direct => None,
        environment::Choice::Proxy(proxy) => Some(proxy),
        environment::Choice::NotSet => {
            #[cfg(windows)]
            {
                crate::windows::proxy_for(address)
            }
            #[cfg(not(windows))]
            {
                None
            }
        }
    }
}

fn is_this_computer(host: &Host<&str>) -> bool {
    let ip = match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            return name == "localhost" || name.ends_with(".localhost");
        }
        Host::Ipv4(ip) => IpAddr::V4(*ip),
        Host::Ipv6(ip) => IpAddr::V6(*ip).to_canonical(),
    };
    ip.is_loopback() || ip.is_unspecified()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computers_addresses_never_get_a_proxy() {
        for (address, is_local) in [
            ("http://localhost:11434/v1", true),
            ("http://LocalHost./", true),
            ("http://bridge.localhost/", true),
            ("http://127.8.0.1/", true),
            ("http://[::1]:80/", true),
            ("http://[::ffff:127.0.0.1]/", true),
            ("https://localhost.example.org/", false),
            ("https://192.168.1.4/", false),
        ] {
            let address = Url::parse(address).unwrap();
            assert_eq!(
                is_this_computer(&address.host().unwrap()),
                is_local,
                "{address}"
            );
        }
    }

    #[test]
    fn a_proxy_address_is_read_with_its_defaults_and_never_printed_with_its_password() {
        let proxy = SystemProxy::parse("http://ana:s3cret@proxy.example:3128").unwrap();
        assert_eq!((&*proxy.host, proxy.port), ("proxy.example", 3128));
        assert!(!format!("{proxy:?}").contains("s3cret"));
        assert_eq!(SystemProxy::parse("proxy.example").unwrap().port, 80);
        let socks = SystemProxy::parse("socks5://[fd00::1]").unwrap();
        assert_eq!((&*socks.host, socks.port), ("fd00::1", 1080));
        assert_eq!(socks.address.scheme(), "socks5h");
        assert_eq!(SystemProxy::parse("ftp://proxy.example"), None);
        assert_eq!(SystemProxy::parse(""), None);
    }
}
