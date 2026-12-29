/// Longest workflow template slug in bytes.
pub const MAX_WORKFLOW_SLUG_LEN: usize = 64;
const MAX_SKILL_REF_LEN: usize = 96;

pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    input[..input.floor_char_boundary(max_bytes)].to_owned()
}

/// Whether `slug` has the length and characters of a workflow slug. Names that Windows reserves pass.
pub fn has_workflow_slug_form(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_WORKFLOW_SLUG_LEN
        && !slug.starts_with(['-', '_'])
        && !slug.ends_with(['-', '_'])
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub fn is_safe_skill_ref(skill: &str) -> bool {
    let trimmed = skill.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_SKILL_REF_LEN
        || trimmed.starts_with(['/', '\\', '~'])
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || matches!(b, b'/' | b'\\'))
    {
        return false;
    }
    !contains_secret_token(trimmed)
}

fn strip_wrappers(token: &str) -> &str {
    token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';'
        )
    })
}

fn is_secret_key_name(key: &str) -> bool {
    let k = strip_wrappers(key).to_ascii_lowercase();
    matches!(
        k.as_str(),
        "api_key"
            | "apikey"
            | "key"
            | "secret"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "auth_token"
            | "client_secret"
            | "private_key"
            | "password"
            | "passwd"
            | "pwd"
            | "bearer"
            | "authorization"
            | "sig"
            | "signature"
            | "credential"
            | "credentials"
    ) || k.ends_with("_api_key")
        || k.ends_with("_apikey")
        || k.ends_with("_token")
        || k.ends_with("_secret")
        || k.ends_with("_password")
        || k.ends_with("_passwd")
        || k.ends_with("_private_key")
}

fn has_url_secret(token: &str) -> bool {
    let t = strip_wrappers(token);
    if let Some(idx) = t.find("://") {
        let rest = &t[idx + 3..];
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.contains('@') {
            return true;
        }
    }
    if let Some((_, query)) = t.split_once('?') {
        let query = query.split('#').next().unwrap_or(query);
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && is_secret_key_name(k)
                && !v.is_empty()
            {
                return true;
            }
        }
    }
    false
}

fn has_pem_or_pgp_private_key(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("-----begin ") && lower.contains("private key")
}

fn contains_cloud_key_id(text: &str) -> bool {
    let has_key = |prefix: &str, min_len: usize, in_key: fn(u8) -> bool| {
        text.match_indices(prefix).any(|(at, _)| {
            text.as_bytes()[at + prefix.len()..]
                .iter()
                .take_while(|b| in_key(**b))
                .count()
                >= min_len
        })
    };
    let in_aws_key = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
    let in_google_key = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    has_key("AKIA", 16, in_aws_key)
        || has_key("ASIA", 16, in_aws_key)
        || has_key("AIza", 15, in_google_key)
}

pub fn contains_secret_token(text: &str) -> bool {
    if has_pem_or_pgp_private_key(text) || contains_cloud_key_id(text) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    const PREFIXES: [&str; 15] = [
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-test-",
        "sk-or-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "glpat-",
        "npm_",
    ];
    if PREFIXES.iter().any(|p| {
        lower.match_indices(*p).any(|(at, _)| {
            !p.starts_with("sk-") || !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric())
        })
    }) {
        return true;
    }
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        let t = strip_wrappers(raw);
        if t.is_empty() {
            continue;
        }
        if has_url_secret(t) {
            return true;
        }
        let tl = t.to_ascii_lowercase();
        if tl.starts_with("sk-")
            && t.len() >= 15
            && t[3..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return true;
        }
        if tl.starts_with("eyj") && t.matches('.').count() == 2 && t.len() >= 24 {
            return true;
        }
        if let Some((k, v)) = t.split_once('=') {
            let v_clean = strip_wrappers(v);
            if is_secret_key_name(k) && v_clean.len() >= 4 {
                return true;
            }
            if !v_clean.is_empty()
                && (has_url_secret(v_clean)
                    || (v_clean.to_ascii_lowercase().starts_with("sk-") && v_clean.len() >= 15))
            {
                return true;
            }
        }
    }
    for scheme in ["bearer ", "basic "] {
        if lower.contains(scheme) {
            for part in lower.split(scheme).skip(1) {
                let tok = strip_wrappers(part.split_whitespace().next().unwrap_or(""));
                if tok.len() >= 8 {
                    return true;
                }
            }
        }
    }
    false
}

fn raw_path_looks_local(t: &str) -> bool {
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("/home/")
        || lower.starts_with("/users/")
        || lower.starts_with("/root/")
        || lower.starts_with("/etc/")
        || lower.starts_with("/var/")
        || lower.starts_with("/tmp/")
        || lower.starts_with("/opt/")
        || lower.starts_with("/mnt/")
        || lower.starts_with("/volumes/")
        || lower.starts_with("/private/")
        || t.starts_with("~/")
        || t.starts_with("\\\\")
        || lower.starts_with("file://")
    {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

pub fn looks_like_local_absolute_path(token: &str) -> bool {
    let t = strip_wrappers(token);
    if raw_path_looks_local(t) {
        return true;
    }
    if let Some((_, rhs)) = t.split_once('=') {
        let rhs_clean = strip_wrappers(rhs);
        if raw_path_looks_local(rhs_clean) {
            return true;
        }
    }
    false
}

fn looks_like_auth_credential(token: &str, is_bearer: bool) -> bool {
    let t = strip_wrappers(token);
    if t.len() < 8 {
        return false;
    }
    if contains_secret_token(token) {
        return true;
    }
    if !t.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_' | b'.' | b':')
    }) {
        return false;
    }
    let has_digit = t.bytes().any(|b| b.is_ascii_digit());
    let has_cred_symbol = t
        .bytes()
        .any(|b| matches!(b, b'+' | b'/' | b'=' | b'_' | b':'));
    let has_lower = t.bytes().any(|b| b.is_ascii_lowercase());
    let has_inner_upper = t.as_bytes()[1..].iter().any(u8::is_ascii_uppercase);
    has_digit || has_cred_symbol || (has_lower && has_inner_upper) || (is_bearer && t.len() >= 16)
}

fn split_words_with_gaps(line: &str) -> (Vec<(&str, &str)>, &str) {
    let mut words = Vec::new();
    let mut rest = line;
    loop {
        let tail = rest.trim_start();
        let gap = &rest[..rest.len() - tail.len()];
        if tail.is_empty() {
            return (words, gap);
        }
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        words.push((gap, &tail[..end]));
        rest = &tail[end..];
    }
}

pub fn scrub_sync_text(input: &str) -> String {
    if has_pem_or_pgp_private_key(input) {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    let mut first_line = true;
    for line in input.lines() {
        if !first_line {
            out.push('\n');
        }
        first_line = false;
        let (tokens, trailing) = split_words_with_gaps(line);
        let indent = tokens.first().map_or("", |(gap, _)| *gap);
        let mut first_word = true;
        let mut i = 0usize;
        while i < tokens.len() {
            let (gap, word) = tokens[i];
            let clean = strip_wrappers(word);
            let clean_lower = clean.to_ascii_lowercase();
            if clean_lower == "authorization:"
                && i + 1 < tokens.len()
                && matches!(
                    strip_wrappers(tokens[i + 1].1)
                        .to_ascii_lowercase()
                        .as_str(),
                    "bearer" | "basic"
                )
            {
                i += 3;
                continue;
            }
            if matches!(clean_lower.as_str(), "bearer" | "basic")
                && i + 1 < tokens.len()
                && looks_like_auth_credential(tokens[i + 1].1, clean_lower == "bearer")
            {
                i += 2;
                continue;
            }
            if contains_secret_token(word) || looks_like_local_absolute_path(word) {
                i += 1;
                continue;
            }
            out.push_str(if first_word { indent } else { gap });
            out.push_str(word);
            first_word = false;
            i += 1;
        }
        out.push_str(trailing);
    }
    out
}
