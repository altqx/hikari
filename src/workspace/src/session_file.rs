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
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .contains("]\n[Close session]\n")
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
