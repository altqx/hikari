use sha2::{Digest, Sha256};

pub fn context_slug(context: &str) -> String {
    if context == crate::GETTEXT_CONTEXT {
        return "gettext".to_string();
    }
    let stripped = context.strip_prefix("HikariSub.").unwrap_or(context);
    kebab_case(stripped)
}

fn kebab_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let mut prev_alnum = false;
    let mut prev_lower_or_digit = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower_or_digit {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
            prev_alnum = true;
            prev_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else {
            if prev_alnum && !out.ends_with('-') {
                out.push('-');
            }
            prev_alnum = false;
            prev_lower_or_digit = false;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn source_slug(source: &str) -> String {
    let cleaned = strip_placeholders(source);
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in cleaned.chars() {
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
            if words.len() == 5 {
                break;
            }
        }
    }
    if !current.is_empty() && words.len() < 5 {
        words.push(current);
    }
    if words.is_empty() {
        return "text".to_string();
    }
    let joined = words.join("-");
    if joined.len() <= 40 {
        joined
    } else {
        joined[..40].trim_end_matches('-').to_string()
    }
}

fn strip_placeholders(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                j += 1;
            }
            if j < bytes.len() && matches!(bytes[j], b's' | b'i' | b'd' | b'f') {
                out.push(' ');
                i = j + 1;
                continue;
            }
            let next = bytes[i + 1];
            if (b'1'..=b'9').contains(&next) || next == b'n' {
                out.push(' ');
                i += 2;
                continue;
            }
        }
        let ch = source[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn sha256_hex8(context: &str, source: &str, comment: &str) -> String {
    let mut buf = Vec::with_capacity(context.len() + source.len() + comment.len() + 2);
    buf.extend_from_slice(context.as_bytes());
    buf.push(0);
    buf.extend_from_slice(source.as_bytes());
    buf.push(0);
    buf.extend_from_slice(comment.as_bytes());
    let digest = Sha256::digest(&buf);
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_and_source_slugs() {
        assert_eq!(context_slug("HikariSub.MainWindow"), "main-window");
        assert_eq!(context_slug("HikariSub.InlineAi"), "inline-ai");
        assert_eq!(context_slug("HikariSub.Automation.Gettext"), "gettext");
        assert_eq!(source_slug("Duplicate %n line(s)"), "duplicate-line-s");
        assert_eq!(source_slug(", "), "text");
        assert_eq!(source_slug("Aspect ratio: %5.3f"), "aspect-ratio");
    }
}
