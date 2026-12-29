/// Editing mode of a subtitle line's text for syntax highlighting and spell checking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TextState {
    #[default]
    Dialogue = 0,
    Comment = 1,
    Template = 2,
    Code = 3,
}

impl TextState {
    /// Whether spell-check squiggles apply to lines in this state.
    pub const fn is_spell_checked(self) -> bool {
        matches!(self, Self::Dialogue)
    }
}

/// Classifies a line from its comment flag and Effect field (case-sensitive prefixes).
pub fn text_state(comment: bool, effect: &str) -> TextState {
    if !comment {
        return TextState::Dialogue;
    }
    if effect.starts_with("template") || effect.starts_with("mixin") {
        return TextState::Template;
    }
    if effect.starts_with("code") {
        return TextState::Code;
    }
    TextState::Comment
}

pub const SYNTAX_ROLE_COUNT: usize = 13;

/// Token role matching `hikari-theme`'s 13 syntax slots.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SyntaxRole {
    #[default]
    Text = 0,
    CurlyBraces = 1,
    Operators = 2,
    Names = 3,
    Values = 4,
    SplitAndDrawings = 5,
    TemplateVariables = 6,
    TemplateCodeMarks = 7,
    TemplateFunctions = 8,
    TemplateKeywords = 9,
    TemplateStrings = 10,
    DrawingX = 11,
    DrawingY = 12,
}

/// Highlighted half-open UTF-8 byte range `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SyntaxRun {
    pub start: usize,
    pub end: usize,
    pub role: SyntaxRole,
}

/// Returns ordered syntax runs for one unwrapped line, merging adjacent runs of the same role.
pub fn colour_runs(text: &str, state: TextState) -> Vec<SyntaxRun> {
    let mut out = Vec::new();
    colour_runs_into(text, state, &mut out);
    out
}

/// Writes ordered syntax runs for `text` into `out`, clearing any previous contents.
pub fn colour_runs_into(text: &str, state: TextState, out: &mut Vec<SyntaxRun>) {
    out.clear();
    if text.is_empty() {
        return;
    }
    Walker::new(text, state).run(out);
}

const KEYWORDS: [&str; 13] = [
    "function", "for", "if", "while", "do", "then", "end", "or", "and", "repeat", "until", "math",
    "local",
];

fn is_number_float(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

fn atoi_prefix(chars: &[char]) -> i64 {
    let mut i = 0;
    while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
        i += 1;
    }
    let mut negative = false;
    if i < chars.len() && (chars[i] == '-' || chars[i] == '+') {
        negative = chars[i] == '-';
        i += 1;
    }
    let mut value: i64 = 0;
    while i < chars.len() && chars[i].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add((chars[i] as u32 - '0' as u32) as i64);
        i += 1;
    }
    if negative { -value } else { value }
}

fn atoi_str_prefix(s: &str) -> i64 {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    let mut value: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    if negative { -value } else { value }
}

fn is_drawing_command(ch: char) -> bool {
    matches!(ch, 'm' | 'n' | 'l' | 'b' | 's' | 'p' | 'c')
}

fn is_tag_value_start(ch: char) -> bool {
    matches!(ch, '(' | '0'..='9' | '-' | '&' | '+')
}

#[derive(Default)]
struct Part {
    text: String,
    indices: Vec<usize>,
}

impl Part {
    fn add(&mut self, ch: char, index: usize) {
        self.text.push(ch);
        self.indices.push(index);
    }

    fn clear(&mut self) {
        self.text.clear();
        self.indices.clear();
    }

    fn remove_last(&mut self) {
        if self.text.pop().is_some() {
            self.indices.pop();
        }
    }
}

struct Walker {
    chars: Vec<char>,
    byte_spans: Vec<(usize, usize)>,
    state: TextState,
    roles: Vec<Option<SyntaxRole>>,
    part: Part,
    tag_test: String,
    tags: bool,
    slash: bool,
    val: bool,
    template_string: bool,
    template_code: bool,
    template_line: bool,
    has_drawing: bool,
    has_split: bool,
}

impl Walker {
    fn new(text: &str, state: TextState) -> Self {
        let mut chars = Vec::with_capacity(text.len());
        let mut byte_spans = Vec::with_capacity(text.len());
        for (start, ch) in text.char_indices() {
            chars.push(ch);
            byte_spans.push((start, start + ch.len_utf8()));
        }
        let len = chars.len();
        Self {
            chars,
            byte_spans,
            state,
            roles: vec![None; len],
            part: Part::default(),
            tag_test: String::new(),
            tags: false,
            slash: false,
            val: false,
            template_string: false,
            template_code: state == TextState::Code,
            template_line: matches!(state, TextState::Template | TextState::Code),
            has_drawing: false,
            has_split: false,
        }
    }

    fn run(mut self, out: &mut Vec<SyntaxRun>) {
        for i in 0..self.chars.len() {
            let ch = self.chars[i];
            self.step(ch, i);
        }
        let role = if self.val
            || (self.template_line
                && is_number_float(&self.part.text)
                && (self.tags || self.template_code))
        {
            SyntaxRole::Values
        } else if self.slash {
            SyntaxRole::Names
        } else if self.template_string {
            SyntaxRole::TemplateStrings
        } else if self.template_line && is_keyword(&self.part.text) {
            SyntaxRole::TemplateKeywords
        } else if self.template_code {
            SyntaxRole::TemplateVariables
        } else if self.has_drawing {
            SyntaxRole::SplitAndDrawings
        } else {
            SyntaxRole::Text
        };
        self.draw_part(role);
        self.mark_drawings();

        for (i, role) in self.roles.into_iter().enumerate() {
            let Some(role) = role else {
                continue;
            };
            let (start, end) = self.byte_spans[i];
            if let Some(last) = out.last_mut()
                && last.end == start
                && last.role == role
            {
                last.end = end;
            } else {
                out.push(SyntaxRun { start, end, role });
            }
        }
    }

    fn draw_indices(&mut self, indices: &[usize], mut role: SyntaxRole) {
        if role == SyntaxRole::Text && self.state == TextState::Code {
            role = SyntaxRole::TemplateVariables;
        }
        for &idx in indices {
            self.roles[idx] = Some(role);
        }
    }

    fn draw_part(&mut self, mut role: SyntaxRole) {
        if role == SyntaxRole::Text && self.state == TextState::Code {
            role = SyntaxRole::TemplateVariables;
        }
        for &idx in &self.part.indices {
            self.roles[idx] = Some(role);
        }
    }

    fn draw_part_without_last(&mut self, mut role: SyntaxRole) {
        if role == SyntaxRole::Text && self.state == TextState::Code {
            role = SyntaxRole::TemplateVariables;
        }
        let end = self.part.indices.len().saturating_sub(1);
        for &idx in &self.part.indices[..end] {
            self.roles[idx] = Some(role);
        }
    }

    fn mark_coordinates(&mut self, from: usize, to: usize) {
        let mut y = false;
        let mut k = from;
        while k < to {
            let c = self.chars[k];
            if is_drawing_command(c) {
                y = false;
                k += 1;
            } else if c.is_ascii_digit() || c == '-' || c == '.' {
                let mut end = k + 1;
                while end < to && (self.chars[end].is_ascii_digit() || self.chars[end] == '.') {
                    end += 1;
                }
                let role = if y {
                    SyntaxRole::DrawingY
                } else {
                    SyntaxRole::DrawingX
                };
                for slot in &mut self.roles[k..end] {
                    *slot = Some(role);
                }
                k = end;
                y = !y;
            } else {
                k += 1;
            }
        }
    }

    fn mark_clip(&mut self, open: usize, block_end: usize) {
        let close = self.chars[open..block_end]
            .iter()
            .position(|&c| c == ')')
            .map(|offset| open + offset)
            .unwrap_or(block_end);
        let args = &self.chars[open + 1..close];
        if !args.iter().copied().any(is_drawing_command) {
            return;
        }
        let start = args
            .iter()
            .position(|&c| c == ',')
            .map(|comma| open + 2 + comma)
            .unwrap_or(open + 1);
        self.mark_coordinates(start, close);
    }

    fn mark_drawings(&mut self) {
        let len = self.chars.len();
        let mut level: i64 = 0;
        let mut i = 0;
        while i < len {
            if self.chars[i] != '{' {
                let next = self.chars[i..len]
                    .iter()
                    .position(|&c| c == '{')
                    .map(|offset| i + offset)
                    .unwrap_or(len);
                if level > 0 {
                    self.mark_coordinates(i, next);
                }
                i = next;
                continue;
            }
            let end = self.chars[i..len]
                .iter()
                .position(|&c| c == '}')
                .map(|offset| i + offset)
                .unwrap_or(len);
            let mut k = i;
            while k < end {
                if self.chars[k] != '\\' {
                    k += 1;
                    continue;
                }
                let tag = &self.chars[k + 1..end];
                if tag.len() > 1 && tag[0] == 'p' && tag[1].is_ascii_digit() {
                    level = atoi_prefix(&tag[1..]);
                } else if tag.starts_with(&['c', 'l', 'i', 'p', '(']) {
                    self.mark_clip(k + 5, end);
                } else if tag.starts_with(&['i', 'c', 'l', 'i', 'p', '(']) {
                    self.mark_clip(k + 6, end);
                }
                k += 1;
            }
            i = (end + 1).min(len);
        }
    }

    fn step(&mut self, ch: char, i: usize) {
        if self.template_line {
            let number_or_value = is_number_float(&self.part.text) || self.val;
            let is_template_op = !self.template_string
                && matches!(
                    ch,
                    '!' | ','
                        | '+'
                        | '-'
                        | '='
                        | '('
                        | ')'
                        | '>'
                        | '<'
                        | '['
                        | ']'
                        | '*'
                        | '/'
                        | ':'
                        | ';'
                        | '~'
                )
                || (!self.template_string && ch == '.' && !number_or_value);
            if is_template_op {
                let role = if number_or_value {
                    SyntaxRole::Values
                } else if self.slash {
                    SyntaxRole::Names
                } else if ch == '(' {
                    SyntaxRole::TemplateFunctions
                } else if is_keyword(&self.part.text) {
                    SyntaxRole::TemplateKeywords
                } else {
                    SyntaxRole::TemplateVariables
                };
                self.draw_part(role);
                self.part.clear();
                self.roles[i] = Some(if ch == '!' {
                    SyntaxRole::TemplateCodeMarks
                } else {
                    SyntaxRole::Operators
                });
                if self.state == TextState::Template && ch == '!' {
                    self.template_code = !self.template_code;
                }
                self.slash = false;
                self.val = false;
                return;
            }
            if ch == '"' {
                if self.template_string {
                    self.part.add(ch, i);
                    self.draw_part(SyntaxRole::TemplateStrings);
                    self.part.clear();
                    self.template_string = false;
                    return;
                }
                self.template_string = true;
            }
            if !self.template_string && ch == ' ' {
                let role = if !self.template_code && !self.val && !self.slash {
                    SyntaxRole::Text
                } else if number_or_value {
                    SyntaxRole::Values
                } else if self.slash {
                    SyntaxRole::Names
                } else if is_keyword(&self.part.text) {
                    SyntaxRole::TemplateKeywords
                } else {
                    SyntaxRole::TemplateVariables
                };
                self.draw_part(role);
                self.part.clear();
                self.slash = false;
                self.val = false;
                return;
            }
        }

        if ch != '\t' {
            self.part.add(ch, i);
        }

        if self.template_string {
            return;
        }

        if self.has_split {
            if matches!(ch, 'N' | 'n' | 'h') {
                self.draw_part(SyntaxRole::SplitAndDrawings);
                self.part.clear();
            }
            self.has_split = false;
        }

        if ch == '{' || ch == '}' || (ch == '\\' && !self.tags) {
            if ch == '{' || ch == '\\' {
                self.tags = ch == '{';
                self.has_split = ch == '\\';
                let role = if self.has_drawing {
                    SyntaxRole::SplitAndDrawings
                } else {
                    SyntaxRole::Text
                };
                self.draw_part_without_last(role);
                self.part.clear();
                self.part.add(ch, i);
            } else {
                let role = if self.val {
                    SyntaxRole::Values
                } else if self.slash {
                    SyntaxRole::Names
                } else {
                    SyntaxRole::Text
                };
                self.draw_part_without_last(role);
                self.part.clear();
                self.part.add(ch, i);
                self.tags = false;
                self.slash = false;
                self.val = false;
            }
            if ch != '\\' {
                self.draw_part(SyntaxRole::CurlyBraces);
                self.part.clear();
                self.val = false;
            }
        }

        if self.slash {
            self.tag_test.push(ch);
            let starts_value =
                is_tag_value_start(ch) && !matches!(self.tag_test.as_str(), "1" | "2" | "3" | "4");
            if starts_value || self.tag_test == "fn" || ch == '(' {
                self.slash = false;
                if let Some(rest) = self.tag_test.strip_prefix('p')
                    && ch != '('
                {
                    self.has_drawing = atoi_str_prefix(rest) > 0;
                }
                let is_fn = self.tag_test == "fn";
                let mut name_indices = std::mem::take(&mut self.part.indices);
                if !is_fn {
                    self.part.remove_last();
                    name_indices.pop();
                }
                self.draw_indices(&name_indices, SyntaxRole::Names);
                self.part.clear();
                if !is_fn && ch != '\t' {
                    self.part.add(ch, i);
                }
                self.val = true;
                self.tag_test.clear();
            }
        }

        if matches!(ch, '\\' | '(' | ')' | ',') && self.tags {
            let role = if self.val && matches!(ch, '\\' | ')' | ',') {
                SyntaxRole::Values
            } else if self.slash {
                SyntaxRole::Names
            } else {
                SyntaxRole::Text
            };
            self.draw_part_without_last(role);
            self.part.clear();
            self.roles[i] = Some(SyntaxRole::Operators);
            if ch == '\\' {
                self.slash = true;
                self.tag_test.clear();
            }
            if ch == '(' {
                self.val = true;
                self.slash = false;
            } else if ch != ',' {
                self.val = false;
            }
        }
    }
}
