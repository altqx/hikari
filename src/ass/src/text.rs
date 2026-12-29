use hikari_subtitle::SourceSpan;
pub(crate) use hikari_subtitle::is_space;

pub(crate) fn trim_left(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if !is_space(*first) {
            break;
        }
        s = rest;
    }
    s
}

pub fn trim_right(mut s: &[u8]) -> &[u8] {
    while let [rest @ .., last] = s {
        if !is_space(*last) {
            break;
        }
        s = rest;
    }
    s
}

pub fn trim(s: &[u8]) -> &[u8] {
    trim_right(trim_left(s))
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(haystack, needle)
}

pub(crate) fn find_byte(haystack: &[u8], byte: u8) -> Option<usize> {
    memchr::memchr(byte, haystack)
}

#[inline]
pub(crate) fn physical_line_span(bytes: &[u8], offset: usize) -> SourceSpan {
    let line_feed = find_byte(&bytes[offset..], b'\n');
    let length = line_feed.unwrap_or(bytes.len() - offset);
    let crlf = line_feed.is_some() && length > 0 && bytes[offset + length - 1] == b'\r';
    SourceSpan {
        offset,
        length: length - usize::from(crlf),
        terminator_length: u8::from(line_feed.is_some()) + u8::from(crlf),
    }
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

// MUST KILL: wx-named helper; to - from + 1 wraps on purpose
pub(crate) fn wx_sub_string(s: &[u8], from: usize, to: usize) -> &[u8] {
    if from > s.len() {
        return &[];
    }
    let count = to.wrapping_sub(from).wrapping_add(1);
    &s[from..from.saturating_add(count).min(s.len())]
}
