/// One tab record parsed from a legacy `.kls` / `LastSession.txt` session file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTab {
    pub video: String,
    pub position: i32,
    pub subtitles: String,
    pub active: i32,
    pub scroll: i32,
    pub audio: String,
    pub keyframes: String,
    pub layout: String,
}

/// Parsed legacy session file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub header: String,
    pub closed: bool,
    pub tabs: Vec<SessionTab>,
}

fn decode_utf16_lossy(bytes: &[u8], big_endian: bool) -> String {
    let mut out = String::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i + 1 < bytes.len() {
        let unit = if big_endian {
            u16::from_be_bytes([bytes[i], bytes[i + 1]])
        } else {
            u16::from_le_bytes([bytes[i], bytes[i + 1]])
        };
        let mut code = u32::from(unit);
        if (0xD800..=0xDBFF).contains(&unit) && i + 3 < bytes.len() {
            let low = if big_endian {
                u16::from_be_bytes([bytes[i + 2], bytes[i + 3]])
            } else {
                u16::from_le_bytes([bytes[i + 2], bytes[i + 3]])
            };
            if (0xDC00..=0xDFFF).contains(&low) {
                code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                i += 2;
            }
        }
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        }
        i += 2;
    }
    out
}

fn decode_utf32_lossy(bytes: &[u8], big_endian: bool) -> String {
    let mut out = String::with_capacity(bytes.len() / 4);
    for quad in bytes.as_chunks::<4>().0 {
        let code = if big_endian {
            u32::from_be_bytes(*quad)
        } else {
            u32::from_le_bytes(*quad)
        };
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        }
    }
    out
}

fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn fold_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Decodes raw session file bytes following legacy BOM / UTF-8 / Latin-1 fallback and CRLF folding.
pub fn decode_session_bytes(bytes: &[u8]) -> Option<String> {
    let text = if let Some(rest) = bytes.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        decode_utf32_lossy(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        decode_utf32_lossy(rest, false)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        decode_utf16_lossy(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        decode_utf16_lossy(rest, false)
    } else {
        let raw = fold_crlf(bytes);
        if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            String::from_utf8_lossy(rest).into_owned()
        } else if let Ok(valid) = std::str::from_utf8(&raw) {
            valid.to_owned()
        } else {
            decode_latin1(&raw)
        }
    };
    (!text.is_empty()).then_some(text)
}

fn parse_c_atoi(text: &str) -> i32 {
    let trimmed = text.trim_start();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits_start {
        return 0;
    }
    trimmed[..i].parse::<i64>().unwrap_or(0) as i32
}

/// Checks whether a decoded session text contains the clean-close marker right after the header line.
pub fn session_closed(text: &str) -> bool {
    let mut normalized = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            normalized.push('\n');
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 1;
            }
            i += 1;
        } else {
            let ch = text[i..].chars().next().unwrap();
            normalized.push(ch);
            i += ch.len_utf8();
        }
    }
    normalized.contains("]\n[Close session]\n")
}

/// Parses a decoded legacy session text, preserving legacy tokenizer quirks.
pub fn parse_session(text: &str) -> Option<Session> {
    let tokens: Vec<&str> = text.split('\n').filter(|line| !line.is_empty()).collect();
    let mut next = 0usize;
    let header = if let Some(&tok) = tokens.get(next) {
        next += 1;
        tok.to_owned()
    } else {
        String::new()
    };
    if !header.starts_with("[HikariSub") {
        return None;
    }
    let closed = session_closed(text);

    let mut tabs = Vec::new();
    let mut tab = SessionTab::default();
    let mut rest = String::new();
    loop {
        let token = if let Some(&tok) = tokens.get(next) {
            next += 1;
            tok
        } else {
            ""
        };
        if let Some(v) = token.strip_prefix("Video: ") {
            rest = v.to_owned();
            tab.video = rest.clone();
        } else if let Some(v) = token.strip_prefix("Position: ") {
            rest = v.to_owned();
            tab.position = parse_c_atoi(&rest);
        } else if let Some(v) = token.strip_prefix("Subtitles: ") {
            rest = v.to_owned();
            tab.subtitles = rest.clone();
        } else if let Some(v) = token.strip_prefix("Active: ") {
            rest = v.to_owned();
            tab.active = parse_c_atoi(&rest);
        } else if let Some(v) = token.strip_prefix("Scroll: ") {
            rest = v.to_owned();
            tab.scroll = parse_c_atoi(&rest);
        } else if let Some(v) = token.strip_prefix("Audio: ") {
            rest = v.to_owned();
            tab.audio = rest.clone();
        } else if let Some(v) = token.strip_prefix("Keyframes: ") {
            rest = v.to_owned();
            tab.keyframes = rest.clone();
        } else if let Some(v) = token.strip_prefix("Layout: ") {
            rest = v.to_owned();
            tab.layout = rest.clone();
        }
        let last = next >= tokens.len();
        let is_tab = if let Some(v) = token.strip_prefix("Tab: ") {
            rest = v.to_owned();
            true
        } else {
            false
        };
        if (is_tab || last) && (rest != "0" || last) {
            tabs.push(std::mem::take(&mut tab));
        }
        if last {
            break;
        }
    }

    Some(Session {
        header,
        closed,
        tabs,
    })
}

/// Serializes a session in the legacy CRLF format (used by session round-trip tests and export).
pub fn write_legacy_session(version: &str, closed: bool, tabs: &[SessionTab]) -> String {
    let mut out = format!("[{version}]\r\n");
    if closed {
        out.push_str("[Close session]\r\n");
    }
    for (i, tab) in tabs.iter().enumerate() {
        out.push_str(&format!("Tab: {i}\r\n"));
        if !tab.video.is_empty() {
            out.push_str(&format!("Video: {}\r\n", tab.video));
            out.push_str(&format!("Position: {}\r\n", tab.position));
        }
        if !tab.subtitles.is_empty() {
            out.push_str(&format!("Subtitles: {}\r\n", tab.subtitles));
            out.push_str(&format!("Active: {}\r\n", tab.active));
            out.push_str(&format!("Scroll: {}\r\n", tab.scroll));
        }
        if !tab.audio.is_empty() {
            out.push_str(&format!("Audio: {}\r\n", tab.audio));
        }
        if !tab.keyframes.is_empty() {
            out.push_str(&format!("Keyframes: {}\r\n", tab.keyframes));
        }
        if !tab.layout.is_empty() {
            out.push_str(&format!("Layout: {}\r\n", tab.layout));
        }
    }
    out
}
