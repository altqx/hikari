pub(crate) fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0x0b)
}

pub(crate) fn trim_left(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if !is_space(*first) {
            break;
        }
        s = rest;
    }
    s
}

pub(crate) fn trim_right(mut s: &[u8]) -> &[u8] {
    while let [rest @ .., last] = s {
        if !is_space(*last) {
            break;
        }
        s = rest;
    }
    s
}

pub(crate) fn trim(s: &[u8]) -> &[u8] {
    trim_right(trim_left(s))
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn find_byte(haystack: &[u8], byte: u8) -> Option<usize> {
    haystack.iter().position(|&c| c == byte)
}

pub(crate) fn split_all(s: &[u8], separator: u8) -> Vec<&[u8]> {
    s.split(|&c| c == separator).collect()
}

pub(crate) fn remove_all(text: &mut Vec<u8>, marker: &[u8]) -> bool {
    let mut found = false;
    while let Some(p) = find(text, marker) {
        text.drain(p..p + marker.len());
        found = true;
    }
    found
}

pub(crate) fn valid_utf8(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

pub(crate) fn eq_ignore_ascii_case(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

// MUST KILL: wx-named helper; to - from + 1 wraps on purpose
pub(crate) fn wx_sub_string(s: &[u8], from: usize, to: usize) -> &[u8] {
    if from > s.len() {
        return &[];
    }
    let count = to.wrapping_sub(from).wrapping_add(1);
    &s[from..from.saturating_add(count).min(s.len())]
}
