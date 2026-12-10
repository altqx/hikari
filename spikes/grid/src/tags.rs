use std::ops::Range;

/// Matches `application::GridTagsMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GridTagsMode {
    #[default]
    Show,
    ReplaceWithSymbol,
    Hide,
}

impl GridTagsMode {
    pub const DEFAULT_SYMBOL: &'static str = "◆";

    pub fn label(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::ReplaceWithSymbol => "symbol",
            Self::Hide => "hide",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledSpan {
    pub range: Range<usize>,
    pub is_tag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedText {
    pub text: String,
    pub spans: Vec<StyledSpan>,
}

/// Linear scan of ASS `{...}` override blocks matching `LineTableModel::swapTags` (`\{[^\{]*\}`):
/// a `{` opens a tag only when closed by `}` before another `{`.
/// Never mutates authoritative source bytes; replaces stray CR/LF with space so single-line shaping
/// stays safe.
pub fn format_ass_text(raw: &[u8], mode: GridTagsMode, symbol: &str) -> FormattedText {
    let source = String::from_utf8_lossy(raw);
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut spans: Vec<StyledSpan> = Vec::new();

    let mut push_segment = |segment: &str, is_tag: bool| {
        if segment.is_empty() {
            return;
        }
        let start = out.len();
        for ch in segment.chars() {
            if ch == '\n' || ch == '\r' {
                out.push(' ');
            } else {
                out.push(ch);
            }
        }
        let end = out.len();
        if let Some(last) = spans.last_mut()
            && last.is_tag == is_tag
        {
            last.range.end = end;
        } else {
            spans.push(StyledSpan {
                range: start..end,
                is_tag,
            });
        }
    };

    let mut i = 0;
    let mut plain_start = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut j = i + 1;
            let mut closed = None;
            while j < bytes.len() {
                if bytes[j] == b'{' {
                    break;
                }
                if bytes[j] == b'}' {
                    closed = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(close) = closed {
                push_segment(&source[plain_start..i], false);
                match mode {
                    GridTagsMode::Show => push_segment(&source[i..=close], true),
                    GridTagsMode::ReplaceWithSymbol => push_segment(symbol, true),
                    GridTagsMode::Hide => {}
                }
                i = close + 1;
                plain_start = i;
                continue;
            }
        }
        i += 1;
    }
    push_segment(&source[plain_start..], false);

    FormattedText { text: out, spans }
}

/// Counts visible dialogue characters excluding ASS `{...}` blocks and `\N`/`\n`/`\h`, then computes
/// integer characters-per-second matching `LineTableModel::measuresOf`.
pub fn compute_cps(raw: &[u8], start_us: i64, end_us: i64) -> Option<u32> {
    let duration_ms = (end_us - start_us) / 1_000;
    if duration_ms <= 0 {
        return None;
    }
    let stripped = format_ass_text(raw, GridTagsMode::Hide, "");
    let mut chars = 0usize;
    let mut iter = stripped.text.chars().peekable();
    while let Some(ch) = iter.next() {
        if ch == '\\'
            && let Some(&next) = iter.peek()
            && matches!(next, 'N' | 'n' | 'h')
        {
            iter.next();
            continue;
        }
        if !ch.is_whitespace() {
            chars += 1;
        }
    }
    let cps = ((chars as f64) * 1000.0 / (duration_ms as f64)).round() as u32;
    Some(cps)
}
