use std::collections::{BTreeMap, BTreeSet};

pub fn context_slug(context: &str) -> String {
    if context == "QGuiApplication" {
        return "qt-app".to_string();
    }
    if context == crate::GETTEXT_CONTEXT {
        return "gettext".to_string();
    }
    let stripped = context.strip_prefix("HikariSub.").unwrap_or(context);
    kebab_case(stripped)
}

pub fn context_file_stem(context: &str) -> String {
    if context == crate::GETTEXT_CONTEXT {
        return crate::GETTEXT_DOMAIN.to_string();
    }
    context_slug(context)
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

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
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
    let digest = sha256(&buf);
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

pub fn is_valid_fluent_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn assign_ids<'a>(
    keys: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> BTreeMap<(String, String, String), String> {
    let unique: BTreeSet<(String, String, String)> = keys
        .into_iter()
        .map(|(c, s, d)| (c.to_string(), s.to_string(), d.to_string()))
        .collect();

    let mut base_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut bases: Vec<((String, String, String), String)> = Vec::with_capacity(unique.len());
    for key in unique {
        let base = format!("{}-{}", context_slug(&key.0), source_slug(&key.1));
        *base_counts.entry(base.clone()).or_insert(0) += 1;
        bases.push((key, base));
    }

    let mut assigned: BTreeMap<(String, String, String), String> = BTreeMap::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();
    for (key, base) in bases {
        let needs_hash = base_counts[&base] > 1 || !key.2.is_empty();
        let id = if needs_hash {
            format!("{base}-{}", sha256_hex8(&key.0, &key.1, &key.2))
        } else {
            base
        };
        assert!(is_valid_fluent_id(&id), "invalid Fluent id: {id}");
        assert!(
            used_ids.insert(id.clone()),
            "hash collision on Fluent id: {id}"
        );
        assigned.insert(key, id);
    }
    assigned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_abc_vector() {
        let digest = sha256(b"abc");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn context_and_source_slugs() {
        assert_eq!(context_slug("HikariSub.MainWindow"), "main-window");
        assert_eq!(context_slug("HikariSub.InlineAi"), "inline-ai");
        assert_eq!(context_slug("HikariSub.Automation.Gettext"), "gettext");
        assert_eq!(context_slug("QGuiApplication"), "qt-app");
        assert_eq!(
            context_file_stem("HikariSub.Automation.Gettext"),
            "automation-gettext"
        );
        assert_eq!(source_slug("Duplicate %n line(s)"), "duplicate-line-s");
        assert_eq!(source_slug(", "), "text");
        assert_eq!(source_slug("Aspect ratio: %5.3f"), "aspect-ratio");
    }

    #[test]
    fn assign_ids_keeps_unique_clean_and_hashes_collisions_and_comments() {
        let map = assign_ids([
            ("HikariSub.Editor", "Save", ""),
            ("HikariSub.Editor", "Save…", ""),
            ("HikariSub.Editor", "Close", ""),
            ("HikariSub.Fonts", "Fonts", ""),
            ("HikariSub.Fonts", "Fonts", "folder"),
        ]);
        assert_eq!(
            map[&(
                "HikariSub.Editor".to_string(),
                "Close".to_string(),
                String::new()
            )],
            "editor-close"
        );
        let save_a = &map[&(
            "HikariSub.Editor".to_string(),
            "Save".to_string(),
            String::new(),
        )];
        let save_b = &map[&(
            "HikariSub.Editor".to_string(),
            "Save…".to_string(),
            String::new(),
        )];
        assert!(save_a.starts_with("editor-save-"));
        assert!(save_b.starts_with("editor-save-"));
        assert_ne!(save_a, save_b);

        let fonts_comment = &map[&(
            "HikariSub.Fonts".to_string(),
            "Fonts".to_string(),
            "folder".to_string(),
        )];
        assert!(fonts_comment.starts_with("fonts-fonts-"));
    }
}
