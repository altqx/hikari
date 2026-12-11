/// Parsed `hikarisub://settings[/<setting id>][?scope=project|yours]` deep link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingLink {
    pub setting: String,
    pub project: bool,
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Parses `hikarisub://settings[/<setting id>][?scope=project|yours]` (scheme and host ignore ASCII case).
pub fn parse_setting_link(link: &str) -> Option<SettingLink> {
    const PREFIX: &str = "hikarisub://settings";
    if !starts_with_ignoring_case(link, PREFIX) {
        return None;
    }
    let after_prefix = &link[PREFIX.len()..];
    let (mut rest, query) = match after_prefix.find('?') {
        Some(at) => (&after_prefix[..at], &after_prefix[at + 1..]),
        None => (after_prefix, ""),
    };
    if let Some(stripped) = rest.strip_suffix('/') {
        rest = stripped;
    }
    let setting = if rest.is_empty() {
        String::new()
    } else {
        let id = rest.strip_prefix('/')?;
        if !valid_id(id) {
            return None;
        }
        id.to_owned()
    };
    let project = query
        .split('&')
        .any(|part| !part.is_empty() && part == "scope=project");
    Some(SettingLink { setting, project })
}
