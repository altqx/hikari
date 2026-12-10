/// Pseudo-localisation mode for testing layout expansion and right-to-left mirroring.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Pseudo {
    #[default]
    None,
    Accents,
    RightToLeft,
}

impl Pseudo {
    /// Parses a pseudo-localisation mode name (`"accents"`, `"rtl"`, or anything else as `None`).
    pub fn from_name(name: &str) -> Self {
        match name {
            "accents" => Self::Accents,
            "rtl" => Self::RightToLeft,
            _ => Self::None,
        }
    }
}

const LOWER: [char; 26] = [
    'å', 'ƀ', 'ç', 'đ', 'é', 'ƒ', 'ĝ', 'ĥ', 'î', 'ĵ', 'ķ', 'ļ', 'ɱ', 'ñ', 'ö', 'þ', 'ǫ', 'ŕ', 'š',
    'ţ', 'û', 'ṽ', 'ŵ', 'ẋ', 'ý', 'ž',
];

const UPPER: [char; 26] = [
    'Å', 'Ɓ', 'Ç', 'Đ', 'É', 'Ƒ', 'Ĝ', 'Ĥ', 'Î', 'Ĵ', 'Ķ', 'Ļ', 'Ṁ', 'Ñ', 'Ö', 'Þ', 'Ǫ', 'Ŕ', 'Š',
    'Ţ', 'Û', 'Ṽ', 'Ŵ', 'Ẋ', 'Ý', 'Ž',
];

pub(crate) fn apply_pseudo(source: &str, pseudo: Pseudo) -> String {
    let mut out = String::with_capacity(source.len() * 2 + 8);
    apply_pseudo_into(source, pseudo, &mut out);
    out
}

pub(crate) fn apply_pseudo_into(source: &str, pseudo: Pseudo, out: &mut String) {
    out.clear();
    if pseudo == Pseudo::None || source.is_empty() {
        out.push_str(source);
        return;
    }
    if pseudo == Pseudo::RightToLeft {
        out.push_str("\u{200F}\u{202E}");
    }
    write_accented(source, out);
    if pseudo == Pseudo::RightToLeft {
        out.push_str("\u{202C}\u{200F}");
    }
}

fn write_accented(source: &str, out: &mut String) {
    let start_len = out.len();
    let bytes = source.as_bytes();
    let mut letters = 0usize;
    let mut i = 0;

    out.push('[');
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' && i + 1 < bytes.len() {
            let mut j = i + 1;
            if bytes[j] == b'L' {
                j += 1;
            }
            if j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'n') {
                while j + 1 < bytes.len()
                    && bytes[j].is_ascii_digit()
                    && bytes[j + 1].is_ascii_digit()
                {
                    j += 1;
                }
                out.push_str(&source[i..=j]);
                i = j + 1;
                continue;
            }
        }
        if b == b'&' && i + 1 < bytes.len() {
            if let Some(rel_end) = source[i..].find(';') {
                let end = i + rel_end;
                if is_html_entity(&source[i..=end]) {
                    out.push_str(&source[i..=end]);
                    i = end + 1;
                    continue;
                }
            }
            let next_char = source[i + 1..].chars().next().expect("valid UTF-8");
            out.push('&');
            out.push(next_char);
            i += 1 + next_char.len_utf8();
            continue;
        }
        if b == b'<'
            && let Some(rel_end) = source[i..].find('>')
        {
            let end = i + rel_end;
            out.push_str(&source[i..=end]);
            i = end + 1;
            continue;
        }
        if b == b'('
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'*'
            && let Some(rel_end) = source[i..].find(')')
        {
            let end = i + rel_end;
            out.push_str(&source[i..=end]);
            i = end + 1;
            continue;
        }
        if b == b'\\' && i + 1 < bytes.len() {
            let next_char = source[i + 1..].chars().next().expect("valid UTF-8");
            out.push('\\');
            out.push(next_char);
            i += 1 + next_char.len_utf8();
            continue;
        }
        if b.is_ascii_lowercase() {
            out.push(LOWER[(b - b'a') as usize]);
            letters += 1;
            i += 1;
        } else if b.is_ascii_uppercase() {
            out.push(UPPER[(b - b'A') as usize]);
            letters += 1;
            i += 1;
        } else {
            let ch = source[i..].chars().next().expect("valid UTF-8");
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    if letters == 0 {
        out.truncate(start_len);
        out.push_str(source);
        return;
    }

    for _ in 0..letters.div_ceil(3) {
        out.push('~');
    }
    out.push(']');
}

fn is_html_entity(slice: &str) -> bool {
    let inner = &slice[1..slice.len() - 1];
    if inner.is_empty() || slice.len() > 9 {
        return false;
    }
    let mut chars = inner.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_alphanumeric() && first != '#' {
        return false;
    }
    chars.all(char::is_alphanumeric)
}
