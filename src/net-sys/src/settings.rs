use url::Url;

use crate::proxy::SystemProxy;
use crate::rules::names_host;

const NAMES_WITHOUT_A_DOT: &str = "<local>";

/// The proxy for `scheme` in Windows's list: `host:port` for everything, or
/// `http=host:port;https=host:port;socks=host:port`.
pub(crate) fn proxy_in_list(list: &str, scheme: &str) -> Option<SystemProxy> {
    let entries = || {
        let entries = list.split(|c: char| c == ';' || c.is_whitespace());
        entries.filter(|entry| !entry.is_empty())
    };
    let named = |wanted: &str| {
        entries()
            .filter_map(|entry| entry.split_once('='))
            .find_map(|(name, proxy)| name.eq_ignore_ascii_case(wanted).then_some(proxy))
    };
    let for_all = || entries().find(|entry| !entry.contains('='));
    if let Some(proxy) = named(scheme).or_else(for_all) {
        return SystemProxy::parse(proxy);
    }
    let socks = named("socks")?;
    if socks.contains("://") {
        SystemProxy::parse(socks)
    } else {
        SystemProxy::parse(&format!("socks5://{socks}"))
    }
}

/// Whether Windows's list of exceptions names the site at `address`.
pub(crate) fn is_excepted(exceptions: &str, address: &Url) -> bool {
    let host = address.host_str().unwrap_or("");
    let port = address.port_or_known_default().unwrap_or(0);
    let mut entries = exceptions.split(|c: char| c == ';' || c.is_whitespace());
    entries.any(|entry| {
        if entry.eq_ignore_ascii_case(NAMES_WITHOUT_A_DOT) {
            return !host.contains(['.', ':']);
        }
        let entry = entry.split_once("://").map_or(entry, |(_, name)| name);
        names_host(entry, host, port)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_lists_are_read_by_scheme_with_their_exceptions() {
        let by_scheme = "http=plain:80;https=secure:3128;socks=socks:1080";
        for (list, scheme, host) in [
            ("proxy:8080", "https", Some("proxy")),
            ("first:8080;second:8080", "https", Some("first")),
            (by_scheme, "https", Some("secure")),
            (by_scheme, "http", Some("plain")),
            ("socks=socks:1080", "https", Some("socks")),
            ("ftp=files:21", "https", None),
            ("", "https", None),
        ] {
            let found = proxy_in_list(list, scheme).map(|proxy| proxy.host);
            assert_eq!(found.as_deref(), host, "{list} for {scheme}");
        }

        let exceptions = "<local>;*.inside.example;https://10.*";
        for (site, is_direct) in [
            ("https://intranet/", true),
            ("https://git.inside.example/", true),
            ("https://10.1.2.3/", true),
            ("https://git.example.org/", false),
            ("https://[fd00::1]/", false),
        ] {
            let site = Url::parse(site).unwrap();
            assert_eq!(is_excepted(exceptions, &site), is_direct, "{site}");
        }
    }
}
