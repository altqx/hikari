use std::net::IpAddr;

/// Whether an entry of a "no proxy for" list names `host`. The entries are a name, which covers
/// the names under it too, `*`, an address, an address range such as `10.0.0.0/8`, or a name with
/// `*` in it, each with an optional port.
pub(crate) fn names_host(entry: &str, host: &str, port: u16) -> bool {
    let entry = entry.trim().to_ascii_lowercase();
    let host = host.trim_matches(['[', ']']).trim_end_matches('.');
    let host = host.to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>()
        && let Some(is_in) = range_has(&entry, ip)
    {
        return is_in;
    }
    let (name, wanted_port) = match entry.rsplit_once(':') {
        Some((name, digits)) if !name.contains(':') || name.ends_with(']') => {
            (name.trim_matches(['[', ']']), digits.parse::<u16>().ok())
        }
        _ => (entry.trim_matches(['[', ']']), None),
    };
    if name.is_empty() || wanted_port.is_some_and(|wanted| wanted != port) {
        return false;
    }
    if name.trim_start_matches("*.").contains('*') {
        return matches_pattern(name, &host);
    }
    let name = name.trim_start_matches('*').trim_start_matches('.');
    host == name
        || host
            .strip_suffix(name)
            .is_some_and(|start| start.ends_with('.'))
}

fn range_has(entry: &str, ip: IpAddr) -> Option<bool> {
    let (start, bits) = entry.split_once('/')?;
    let start: IpAddr = start.parse().ok()?;
    let bits: u32 = bits.parse().ok()?;
    let as_number = |ip| match ip {
        IpAddr::V4(ip) => (u128::from(u32::from(ip)) << 96, 32),
        IpAddr::V6(ip) => (u128::from(ip), 128),
    };
    let ((start, width), (ip, ip_width)) = (as_number(start), as_number(ip));
    let mask = u128::MAX.checked_shl(128 - bits.min(128)).unwrap_or(0);
    Some(width == ip_width && bits <= width && start & mask == ip & mask)
}

fn matches_pattern(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut parts = parts.peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(part);
        }
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exception_covers_what_it_names_and_nothing_that_only_looks_like_it() {
        for (entry, host, is_named) in [
            ("example.org", "example.org", true),
            ("example.org", "git.example.org", true),
            (".example.org", "git.example.org", true),
            ("*.example.org", "git.example.org", true),
            ("example.org", "badexample.org", false),
            ("example.org:443", "git.example.org", true),
            ("example.org:8443", "git.example.org", false),
            ("*", "example.org", true),
            ("git.*.org", "git.example.org", true),
            ("192.168.*", "192.168.1.4", true),
            ("192.168.*", "192.16.1.4", false),
            ("10.0.0.0/8", "10.200.1.1", true),
            ("10.0.0.0/8", "11.0.0.1", false),
            ("0.0.0.0/0", "11.0.0.1", true),
            ("fd00::/8", "[fd00::1]", true),
            ("10.0.0.0/8", "fd00::1", false),
            ("10.1.1.1", "10.1.1.1", true),
            ("::1", "::1", true),
            ("", "example.org", false),
        ] {
            assert_eq!(names_host(entry, host, 443), is_named, "{entry} for {host}");
        }
    }
}
