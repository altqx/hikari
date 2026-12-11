#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationPathContext {
    pub audio_path: String,
    pub subtitle_path: String,
    pub video_path: String,
    pub automation_dir: String,
    pub dictionary_dir: String,
    pub windows: bool,
    pub user_automation_dir: String,
}

fn dir_of(path: &str, windows: bool) -> &str {
    let at = if windows {
        path.rfind(['\\', '/'])
    } else {
        path.rfind('/')
    };
    at.map_or("", |i| &path[..i])
}

fn join_child(dir: &str, name: &str, windows: bool) -> String {
    let sep = if windows { '\\' } else { '/' };
    format!("{dir}{sep}{name}")
}

/// Decodes Aegisub's `?audio`, `?data`, `?dictionary`, `?local`, `?script`, `?temp`, `?user`,
/// and `?video` prefixes (matching the legacy 2nd-and-5th-character lookup) and normalizes
/// path separators for the target platform.
pub fn decode_automation_path(path: &str, context: &AutomationPathContext) -> String {
    let (from_sep, to_sep) = if context.windows {
        ('/', '\\')
    } else {
        ('\\', '/')
    };
    let mut normalized: String = path
        .chars()
        .map(|c| if c == from_sep { to_sep } else { c })
        .collect();
    let bytes = normalized.as_bytes();
    if bytes.len() < 5 || bytes[0] != b'?' {
        return normalized;
    }
    let (a, b) = (bytes[1], bytes[4]);
    let user = if context.user_automation_dir.is_empty() {
        context.automation_dir.as_str()
    } else {
        context.user_automation_dir.as_str()
    };
    let replacement: Option<(usize, String)> = match (a, b) {
        (b'a', b'i') => Some((6, dir_of(&context.audio_path, context.windows).to_owned())),
        (b'd', b'a') => Some((5, context.automation_dir.clone())),
        (b'd', b't') => Some((11, context.dictionary_dir.clone())),
        (b'l', b'a') => Some((6, user.to_owned())),
        (b's', b'i') => Some((
            7,
            dir_of(&context.subtitle_path, context.windows).to_owned(),
        )),
        (b't', b'p') => Some((5, join_child(user, "temp", context.windows))),
        (b'u', b'r') => Some((5, user.to_owned())),
        (b'v', b'e') => Some((6, dir_of(&context.video_path, context.windows).to_owned())),
        _ => None,
    };
    if let Some((count, with)) = replacement {
        let end = count.min(normalized.len());
        normalized.replace_range(..end, &with);
    }
    normalized
}
