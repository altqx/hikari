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
    let char_at = |index| normalized.chars().nth(index);
    let (Some('?'), Some(a), Some(b)) = (char_at(0), char_at(1), char_at(4)) else {
        return normalized;
    };
    let user = if context.user_automation_dir.is_empty() {
        context.automation_dir.as_str()
    } else {
        context.user_automation_dir.as_str()
    };
    let replacement: Option<(usize, String)> = match (a, b) {
        ('a', 'i') => Some((6, dir_of(&context.audio_path, context.windows).to_owned())),
        ('d', 'a') => Some((5, context.automation_dir.clone())),
        ('d', 't') => Some((11, context.dictionary_dir.clone())),
        ('l', 'a') => Some((6, user.to_owned())),
        ('s', 'i') => Some((
            7,
            dir_of(&context.subtitle_path, context.windows).to_owned(),
        )),
        ('t', 'p') => Some((5, join_child(user, "temp", context.windows))),
        ('u', 'r') => Some((5, user.to_owned())),
        ('v', 'e') => Some((6, dir_of(&context.video_path, context.windows).to_owned())),
        _ => None,
    };
    if let Some((count, with)) = replacement {
        let end = normalized
            .char_indices()
            .nth(count)
            .map_or(normalized.len(), |(at, _)| at);
        normalized.replace_range(..end, &with);
    }
    normalized
}
