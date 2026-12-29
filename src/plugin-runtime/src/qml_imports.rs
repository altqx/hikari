#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Word,
    String,
    Punct,
}

struct Token {
    kind: TokenKind,
    text: String,
}

impl Token {
    fn is(&self, kind: TokenKind, text: &str) -> bool {
        self.kind == kind && self.text == text
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

fn tokenise(s: &str) -> Vec<Token> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if matches!(b, b' ' | b'\n' | b'\t' | b'\r' | 0x0C | 0x0B) {
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            i = s[i..].find('\n').map_or(bytes.len(), |rel| i + rel);
        } else if bytes[i..].starts_with(b"/*") {
            let end = s[i + 2..].find("*/").map_or(bytes.len(), |rel| i + 2 + rel);
            i = (end + 2).min(bytes.len());
        } else if matches!(b, b'"' | b'\'' | b'`') {
            let quote = b;
            let mut text = String::new();
            i += 1;
            while i < bytes.len() && bytes[i] != quote {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                let ch = s[i..].chars().next().unwrap();
                text.push(ch);
                i += ch.len_utf8();
            }
            if i < bytes.len() {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::String,
                text,
            });
        } else if is_word_byte(b) {
            let start = i;
            while i < bytes.len() && is_word_byte(bytes[i]) {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::Word,
                text: s[start..i].to_owned(),
            });
        } else {
            out.push(Token {
                kind: TokenKind::Punct,
                text: (b as char).to_string(),
            });
            i += 1;
        }
    }
    out
}

fn inside_package(file: &str, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.contains([':', '\\']) {
        return false;
    }
    let mut depth = file.bytes().filter(|&b| b == b'/').count();
    for part in target.split('/') {
        if part == ".." {
            if depth == 0 {
                return false;
            }
            depth -= 1;
        } else if !part.is_empty() && part != "." {
            depth += 1;
        }
    }
    true
}

struct Imports<'a> {
    file: &'a str,
    tokens: &'a [Token],
}

impl<'a> Imports<'a> {
    fn check_path(&self, target: &str) -> Option<String> {
        if inside_package(self.file, target) {
            None
        } else {
            Some(format!("\"{target}\""))
        }
    }

    fn check_from_clause(&self, mut i: usize) -> Option<String> {
        while i < self.tokens.len() && !self.tokens[i].is(TokenKind::Punct, ";") {
            if self.tokens[i].is(TokenKind::Word, "from")
                && i + 1 < self.tokens.len()
                && self.tokens[i + 1].kind == TokenKind::String
            {
                return self.check_path(&self.tokens[i + 1].text);
            }
            i += 1;
        }
        None
    }

    fn check_script(&self) -> Option<String> {
        for i in 0..self.tokens.len() {
            let after_dot = i > 0 && self.tokens[i - 1].is(TokenKind::Punct, ".");
            if after_dot {
                continue;
            }
            if self.tokens[i].is(TokenKind::Word, "import") && i + 1 < self.tokens.len() {
                let next = &self.tokens[i + 1];
                if next.kind == TokenKind::String {
                    if let Some(refused) = self.check_path(&next.text) {
                        return Some(refused);
                    }
                } else if next.is(TokenKind::Punct, "(") {
                    if i + 2 < self.tokens.len()
                        && self.tokens[i + 2].kind == TokenKind::String
                        && let Some(refused) = self.check_path(&self.tokens[i + 2].text)
                    {
                        return Some(refused);
                    }
                } else if let Some(refused) = self.check_from_clause(i + 1) {
                    return Some(refused);
                }
            } else if self.tokens[i].is(TokenKind::Word, "export")
                && i + 1 < self.tokens.len()
                && (self.tokens[i + 1].is(TokenKind::Punct, "*")
                    || self.tokens[i + 1].is(TokenKind::Punct, "{"))
                && let Some(refused) = self.check_from_clause(i + 1)
            {
                return Some(refused);
            }
        }
        None
    }
}

pub fn is_script(path: &str) -> bool {
    path.ends_with(".js") || path.ends_with(".mjs")
}

pub fn script_import_problem(path: &str, text: &str) -> Option<String> {
    let tokens = tokenise(text);
    let imports = Imports {
        file: path,
        tokens: &tokens,
    };
    imports.check_script()
}
