pub(crate) fn parse_url_authority(rest: &str) -> Option<(&str, Option<u16>)> {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || authority
            .chars()
            .any(|c| matches!(c, '@' | '\\') || c.is_whitespace() || c.is_control())
    {
        return None;
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let (host, tail) = after_open.split_once(']')?;
        if host.is_empty() {
            return None;
        }
        let port = if tail.is_empty() {
            None
        } else {
            let p = tail.strip_prefix(':')?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(p.parse::<u16>().ok()?)
        };
        return Some((host, port));
    }
    if let Some((host, port_str)) = authority.split_once(':') {
        if host.is_empty() || port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port_str.parse::<u16>().ok()?;
        return Some((host, Some(port)));
    }
    Some((authority, None))
}
