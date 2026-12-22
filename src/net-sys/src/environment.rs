use url::Url;

use crate::proxy::SystemProxy;
use crate::rules::names_host;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    NotSet,
    Direct,
    Proxy(SystemProxy),
}

/// What the environment variables say, in Qt's order: the one for the scheme, the one for
/// everything, then the one for `http`. `read` gets a variable by its name.
pub(crate) fn proxy_for(address: &Url, read: impl Fn(&str) -> Option<String>) -> Choice {
    let read = |name: &str| {
        read(name)
            .or_else(|| read(&name.to_ascii_uppercase()))
            .filter(|value| !value.trim().is_empty())
    };
    let own = format!("{}_proxy", address.scheme());
    let Some(value) = [&own, "all_proxy", "http_proxy"]
        .into_iter()
        .find_map(&read)
    else {
        return Choice::NotSet;
    };
    let host = address.host_str().unwrap_or("");
    let port = address.port_or_known_default().unwrap_or(0);
    let is_excepted = read("no_proxy").is_some_and(|list| {
        let mut entries = list.split([',', ' ']);
        entries.any(|entry| names_host(entry, host, port))
    });
    if is_excepted {
        return Choice::Direct;
    }
    SystemProxy::parse(&value).map_or(Choice::NotSet, Choice::Proxy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host_for(address: &str, variables: &[(&str, &str)]) -> Option<String> {
        let address = Url::parse(address).unwrap();
        let read = |name: &str| {
            let found = variables.iter().find(|(known, _)| *known == name);
            found.map(|(_, value)| (*value).to_owned())
        };
        match proxy_for(&address, read) {
            Choice::Proxy(proxy) => Some(proxy.host),
            Choice::Direct => Some("direct".to_owned()),
            Choice::NotSet => None,
        }
    }

    #[test]
    fn the_schemes_own_variable_wins_over_the_general_ones() {
        let all = [
            ("all_proxy", "socks5://socks:1080"),
            ("HTTPS_PROXY", "http://secure:3128"),
            ("http_proxy", "http://plain:3128"),
            ("no_proxy", "internal.example, 10.0.0.0/8"),
        ];
        let site = "https://git.example.org/";
        assert_eq!(host_for(site, &all).as_deref(), Some("secure"));
        assert_eq!(host_for(site, &all[..1]).as_deref(), Some("socks"));
        assert_eq!(host_for(site, &all[2..]).as_deref(), Some("plain"));
        for direct in ["https://git.internal.example/", "http://10.1.2.3/"] {
            assert_eq!(host_for(direct, &all).as_deref(), Some("direct"));
        }
        assert_eq!(host_for(site, &[("https_proxy", " ")]), None);
    }
}
