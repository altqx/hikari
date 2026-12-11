const MAX_CELLS: usize = 1 << 20;

/// Kind of segment emitted by [`word_diff`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Removed,
    Added,
}

/// One contiguous UTF-16 slice in either `before` (`Removed`) or `after` (`Same`/`Added`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffPart {
    pub kind: DiffKind,
    pub start: usize,
    pub length: usize,
}

#[derive(Clone, Copy)]
struct Token {
    start: usize,
    length: usize,
}

fn is_word_char(c: u16) -> bool {
    c > 0x7f
        || (u16::from(b'0')..=u16::from(b'9')).contains(&c)
        || (u16::from(b'A')..=u16::from(b'Z')).contains(&c)
        || (u16::from(b'a')..=u16::from(b'z')).contains(&c)
        || c == u16::from(b'\'')
        || c == u16::from(b'_')
}

fn tokenize(text: &[u16]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let mut j = i + 1;
        if is_word_char(text[i]) {
            while j < text.len() && is_word_char(text[j]) {
                j += 1;
            }
        }
        out.push(Token {
            start: i,
            length: j - i,
        });
        i = j;
    }
    out
}

fn push_part(parts: &mut Vec<DiffPart>, kind: DiffKind, token: Token) {
    if let Some(last) = parts.last_mut()
        && last.kind == kind
        && last.start + last.length == token.start
    {
        last.length += token.length;
        return;
    }
    parts.push(DiffPart {
        kind,
        start: token.start,
        length: token.length,
    });
}

/// Word-by-word LCS diff over UTF-16 code units; falls back to whole replacement past `2^20` cells.
pub fn word_diff(before: &[u16], after: &[u16]) -> Vec<DiffPart> {
    let a = tokenize(before);
    let b = tokenize(after);
    let mut parts = Vec::new();
    if (a.len() + 1).saturating_mul(b.len() + 1) > MAX_CELLS {
        if !before.is_empty() {
            parts.push(DiffPart {
                kind: DiffKind::Removed,
                start: 0,
                length: before.len(),
            });
        }
        if !after.is_empty() {
            parts.push(DiffPart {
                kind: DiffKind::Added,
                start: 0,
                length: after.len(),
            });
        }
        return parts;
    }
    let same = |i: usize, j: usize| -> bool {
        before[a[i].start..a[i].start + a[i].length] == after[b[j].start..b[j].start + b[j].length]
    };
    let width = b.len() + 1;
    let mut common = vec![0usize; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i * width + j] = if same(i, j) {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let mut i = 0;
    let mut j = 0;
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && same(i, j) {
            push_part(&mut parts, DiffKind::Same, b[j]);
            i += 1;
            j += 1;
        } else if i < a.len()
            && (j == b.len() || common[(i + 1) * width + j] >= common[i * width + j + 1])
        {
            push_part(&mut parts, DiffKind::Removed, a[i]);
            i += 1;
        } else {
            push_part(&mut parts, DiffKind::Added, b[j]);
            j += 1;
        }
    }
    parts
}
