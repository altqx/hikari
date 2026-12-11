const DEPENDENCY_CONTROL: &str = "l0.DependencyControl";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleNeed {
    pub module: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    String,
    Open,
    Close,
    Comma,
    Equals,
    Name,
    Other,
}

struct Token {
    kind: TokenKind,
    text: String,
}

fn tokenize(script: &str) -> Vec<Token> {
    let bytes = script.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if bytes[i..].starts_with(b"--") {
            if bytes[i + 2..].starts_with(b"[[") {
                match script[i + 4..].find("]]") {
                    Some(end) => i = i + 4 + end + 2,
                    None => i = bytes.len(),
                }
            } else {
                match script[i..].find('\n') {
                    Some(end) => i = i + end + 1,
                    None => i = bytes.len(),
                }
            }
        } else if c == b'"' || c == b'\'' {
            let quote = c;
            let mut text = Vec::new();
            i += 1;
            while i < bytes.len() && bytes[i] != quote && bytes[i] != b'\n' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                text.push(bytes[i]);
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::String,
                text: String::from_utf8_lossy(&text).into_owned(),
            });
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::Name,
                text: script[start..i].to_owned(),
            });
        } else {
            let kind = match c {
                b'{' => TokenKind::Open,
                b'}' => TokenKind::Close,
                b',' => TokenKind::Comma,
                b'=' if !bytes[i..].starts_with(b"==") => TokenKind::Equals,
                _ => TokenKind::Other,
            };
            if kind != TokenKind::Other || !c.is_ascii_whitespace() {
                out.push(Token {
                    kind,
                    text: (c as char).to_string(),
                });
            }
            i += if c == b'=' && kind == TokenKind::Other {
                2
            } else {
                1
            };
        }
    }
    out
}

fn looks_like_module(s: &str) -> bool {
    if s == DEPENDENCY_CONTROL || !s.contains('.') || s.starts_with('.') || s.ends_with('.') {
        return false;
    }
    if [".lua", ".moon", ".json"]
        .iter()
        .any(|ext| s.ends_with(ext))
    {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn record_start(tokens: &[Token]) -> Option<usize> {
    let mut holder = String::new();
    for i in 0..tokens.len().saturating_sub(1) {
        if tokens[i].kind == TokenKind::String && tokens[i].text == DEPENDENCY_CONTROL {
            for j in (0..i).rev() {
                if tokens[j].kind == TokenKind::Equals {
                    if j > 0 && tokens[j - 1].kind == TokenKind::Name {
                        holder = tokens[j - 1].text.clone();
                    }
                    break;
                }
            }
            break;
        }
    }
    if holder.is_empty() {
        return None;
    }
    for i in 0..tokens.len().saturating_sub(1) {
        if tokens[i].kind != TokenKind::Name || tokens[i].text != holder {
            continue;
        }
        if tokens[i + 1].kind == TokenKind::Open {
            return Some(i + 1);
        }
        if tokens[i + 1].text == "("
            && i + 2 < tokens.len()
            && tokens[i + 2].kind == TokenKind::Open
        {
            return Some(i + 2);
        }
    }
    None
}

pub fn dependency_control_needs(script: &str) -> Vec<ModuleNeed> {
    let tokens = tokenize(script);
    let Some(start) = record_start(&tokens) else {
        return Vec::new();
    };
    let mut needs = Vec::new();
    let mut depth: i32 = 0;
    for i in start..tokens.len() {
        match tokens[i].kind {
            TokenKind::Open => depth += 1,
            TokenKind::Close => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        if tokens[i].kind != TokenKind::String || !looks_like_module(&tokens[i].text) || depth < 2 {
            continue;
        }
        if i > 0 && tokens[i - 1].kind == TokenKind::Equals {
            continue;
        }
        let mut need = ModuleNeed {
            module: tokens[i].text.clone(),
            version: String::new(),
        };
        if i > 0 && tokens[i - 1].kind == TokenKind::Open {
            let mut inner_depth: usize = 0;
            for j in (i + 1)..tokens.len() {
                match tokens[j].kind {
                    TokenKind::Open => inner_depth += 1,
                    TokenKind::Close => {
                        if inner_depth == 0 {
                            break;
                        }
                        inner_depth -= 1;
                    }
                    _ => {}
                }
                if inner_depth == 0
                    && tokens[j].kind == TokenKind::Name
                    && tokens[j].text == "version"
                    && j + 2 < tokens.len()
                    && tokens[j + 1].kind == TokenKind::Equals
                    && tokens[j + 2].kind == TokenKind::String
                {
                    need.version = tokens[j + 2].text.clone();
                }
            }
        }
        needs.push(need);
    }
    needs
}
