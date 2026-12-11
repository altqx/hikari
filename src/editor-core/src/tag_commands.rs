use regex::{Captures, Regex, RegexBuilder};

use crate::text_projection::{to_utf8, to_utf16};

/// Text and selection offsets in UTF-16 code units.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorText {
    pub text: Vec<u16>,
    pub selection_start: isize,
    pub selection_end: isize,
}

impl EditorText {
    pub fn from_str(text: &str, selection_start: isize, selection_end: isize) -> Self {
        Self {
            text: to_utf16(text),
            selection_start,
            selection_end,
        }
    }

    pub fn text_utf8(&self) -> String {
        to_utf8(&self.text)
    }
}

/// Non-ASS subtitle format variants for inline tag commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonAssFormat {
    Srt,
    MicroDvd,
    Mpl2,
    TmPlayer,
}

fn find_last(s: &[u16], ch: u16) -> isize {
    s.iter()
        .rposition(|&c| c == ch)
        .map_or(-1, |pos| pos as isize)
}

fn sub_string(s: &[u16], from: isize, to: isize) -> Vec<u16> {
    if from < 0 || from as usize > s.len() {
        return Vec::new();
    }
    let count = (to - from + 1) as usize;
    let start = from as usize;
    let end = start.saturating_add(count).min(s.len());
    s[start..end].to_vec()
}

fn freq(s: &[u16], ch: u16) -> usize {
    s.iter().filter(|&&c| c == ch).count()
}

fn find_from_end(text: &[u16], what: &[u16]) -> Option<usize> {
    if what.is_empty() || what.len() > text.len() {
        return None;
    }
    text.windows(what.len()).rposition(|w| w == what)
}

fn utf8_byte_to_utf16(s: &str, byte_idx: usize) -> usize {
    s[..byte_idx].encode_utf16().count()
}

fn replace_with_group(s: &mut Vec<u16>, re: &Regex) -> bool {
    let utf8 = to_utf8(s);
    let mut replaced = false;
    let out = re.replace_all(&utf8, |caps: &Captures<'_>| {
        replaced = true;
        caps.get(1).map_or("", |m| m.as_str()).to_owned()
    });
    if replaced {
        *s = to_utf16(&out);
    }
    replaced
}

fn legacy_regex_case_insensitive(pattern: &[u16]) -> Option<Regex> {
    RegexBuilder::new(&to_utf8(pattern))
        .case_insensitive(true)
        .build()
        .ok()
}

fn match_at(re: Option<&Regex>, hay: &[u16]) -> Option<(usize, usize)> {
    let re = re?;
    let utf8 = to_utf8(hay);
    let m = re.find(&utf8)?;
    let start = utf8_byte_to_utf16(&utf8, m.start());
    let end = utf8_byte_to_utf16(&utf8, m.end());
    Some((start, end - start))
}

fn window(txt: &[u16], from: isize) -> Vec<u16> {
    if from < 4 {
        return Vec::new();
    }
    sub_string(txt, from - 4, from + 4)
}

/// Returns the `(start, end)` UTF-16 indices of the override block around `from`, or `(-1, -1)`.
pub fn find_brackets(text: &[u16], from: isize) -> (isize, isize) {
    let mut have_start_bracket = false;
    let mut have_end_bracket = false;
    let mut end_pos: isize = -1;
    let mut start_pos: isize = -1;
    let len = text.len();
    let mut i = if from - 1 < 1 { 1 } else { (from - 1) as usize };
    while i < len {
        let ch = text[i];
        if ch == u16::from(b'}') {
            have_end_bracket = true;
            end_pos = i as isize;
        } else if ch == u16::from(b'{') && (i as isize) + 1 > from && (i as isize) != from {
            if !have_end_bracket {
                break;
            }
            have_end_bracket = false;
        } else if have_end_bracket {
            break;
        }
        i += 1;
    }
    if len == 0 {
        return (-1, -1);
    }
    let mut k = if from >= 0 && (from as usize) < len {
        from
    } else {
        len as isize - 1
    };
    while k >= 0 {
        let ch = text[k as usize];
        if ch == u16::from(b'{') {
            have_start_bracket = true;
            start_pos = k;
        } else if ch == u16::from(b'}') && k + 1 < from {
            if !have_start_bracket {
                break;
            }
            have_start_bracket = false;
        } else if have_start_bracket {
            break;
        }
        k -= 1;
    }
    if have_end_bracket && i >= len && ((end_pos + 1) as usize) < len {
        end_pos = len as isize - 1;
    }
    if start_pos != -1 && end_pos == -1 {
        end_pos = len as isize - 1;
    }
    if start_pos == -1 && end_pos != -1 {
        end_pos = -1;
    }
    (start_pos, end_pos)
}

/// Stateful ASS override-tag searcher and inserter matching legacy `TagEditor`.
pub struct TagEditor {
    state: EditorText,
    from: isize,
    to: isize,
    last_pattern: Vec<u16>,
    last_selection: (isize, isize),
    finding: Vec<u16>,
    pos_x: isize,
    pos_y: isize,
    cursor: isize,
    in_bracket: bool,
    has_selection: bool,
    focus: bool,
}

impl TagEditor {
    pub fn new(state: EditorText) -> Self {
        Self {
            state,
            from: 0,
            to: 0,
            last_pattern: Vec::new(),
            last_selection: (0, 0),
            finding: Vec::new(),
            pos_x: 0,
            pos_y: 0,
            cursor: 0,
            in_bracket: false,
            has_selection: false,
            focus: true,
        }
    }

    /// Controls caret placement inside override blocks when inserting a tag.
    pub fn set_focus(&mut self, focus: bool) {
        self.focus = focus;
    }

    pub fn finding(&self) -> &[u16] {
        &self.finding
    }

    pub fn state(&self) -> &EditorText {
        &self.state
    }

    pub fn into_state(self) -> EditorText {
        self.state
    }

    pub fn position(&self) -> (isize, isize) {
        (self.pos_x, self.pos_y)
    }

    pub fn set_position(&mut self, x: isize, y: isize) {
        self.pos_x = x;
        self.pos_y = y;
    }

    pub fn in_bracket(&self) -> bool {
        self.in_bracket
    }

    /// Searches backward for `pattern` in mode `0` (selection), `1` (position 0), `2`, or `3` (keep previous range).
    pub fn find_tag(&mut self, pattern: &[u16], mode: i32, to_end_of_selection: bool) -> bool {
        self.finding.clear();
        self.pos_x = 0;
        self.pos_y = 0;
        self.cursor = 0;
        self.in_bracket = false;
        self.has_selection = false;

        let pattern_copy = pattern.to_vec();
        self.last_pattern = pattern_copy.clone();
        let Ok(re) = Regex::new(&format!("^{}", to_utf8(&pattern_copy))) else {
            return false;
        };

        if mode != 1 && mode != 3 {
            self.from = self.state.selection_start;
            self.to = self.state.selection_end;
        }
        if mode == 2 && find_brackets(&self.state.text, self.from).0 != 0 {
            self.from = 0;
            self.to = 0;
        }
        if mode == 1 {
            self.from = 0;
            self.to = 0;
        }

        let txt = &self.state.text;
        let mut brkt = true;
        if txt.is_empty() {
            self.pos_x = 0;
            self.pos_y = 0;
            self.in_bracket = false;
            self.cursor = 0;
            if to_end_of_selection {
                self.has_selection = false;
            }
            return false;
        }
        if to_end_of_selection && self.from != self.to && mode == 0 {
            self.has_selection = true;
        }

        let (mut bracket_start, mut bracket_end) = find_brackets(txt, self.from);
        if bracket_start == -1 || bracket_start > bracket_end + 1 {
            self.in_bracket = false;
            bracket_end = self.from;
            brkt = false;
        } else {
            if bracket_start == bracket_end + 1 {
                let next = find_brackets(txt, bracket_start + 1);
                bracket_start = next.0;
                bracket_end = next.1;
            }
            self.in_bracket = true;
        }
        self.pos_x = bracket_end;
        self.pos_y = bracket_end;
        if to_end_of_selection && self.has_selection {
            self.cursor = self.to;
            if self.in_bracket {
                self.cursor -= 1;
            }
        } else {
            self.cursor = bracket_end;
        }

        let mut is_t = false;
        let mut has_r = false;
        let mut placed_in_t = false;
        let mut last_t = bracket_end - 1;
        let mut end_t = last_t;
        let mut lslash = bracket_end + 1;
        let mut last_tag: isize = -1;
        let mut found: [Vec<u16>; 2] = [Vec::new(), Vec::new()];
        let mut fpoints: [(isize, isize); 2] = [(0, 0), (0, 0)];
        let txtlen = txt.len();
        if (bracket_end as usize) == txtlen {
            bracket_end -= 1;
        }
        if (bracket_end as usize) > txtlen {
            bracket_end = txtlen as isize - 1;
        }
        if (bracket_start as usize) > txtlen {
            bracket_start = txtlen as isize - 1;
        }
        let find_t_tag = pattern_copy.starts_with(&[u16::from(b't')]);
        let t_open = [u16::from(b't'), u16::from(b'(')];
        let bs_t_open = [u16::from(b'\\'), u16::from(b't'), u16::from(b'(')];
        let fn_prefix = [u16::from(b'f'), u16::from(b'n')];

        let mut i = bracket_end;
        while i >= 0 {
            let ch = txt[i as usize];
            if ch == u16::from(b'\\') && brkt {
                if i >= bracket_start {
                    last_tag = i;
                }
                let mut ftag = sub_string(txt, i + 1, lslash - 1);
                if ftag == [u16::from(b'r')] {
                    has_r = true;
                }
                if ftag.ends_with(&[u16::from(b')')]) && !find_t_tag {
                    if ftag.starts_with(&t_open) {
                        is_t = true;
                        end_t = lslash - 1;
                    } else if freq(&ftag, u16::from(b')')) > freq(&ftag, u16::from(b'(')) {
                        let text_to_check = &txt[..(lslash as usize).min(txtlen)];
                        let last_t_pos = find_from_end(txt, &bs_t_open);
                        let last_bs = find_last(text_to_check, u16::from(b'(')) as usize;
                        let last_be = find_last(text_to_check, u16::from(b')')) as usize;
                        if last_t_pos.is_some() && last_bs < last_be {
                            is_t = true;
                            end_t = lslash - 1;
                        }
                    }
                }
                if ftag.starts_with(&t_open) && !find_t_tag {
                    if end_t == -1 {
                        end_t = last_t;
                    }
                    if i <= self.from && self.from <= end_t {
                        if !found[1].is_empty() && fpoints[1].1 <= end_t {
                            self.pos_x = fpoints[1].0;
                            self.pos_y = fpoints[1].1;
                            self.finding = std::mem::take(&mut found[1]);
                            return true;
                        } else if !found[0].is_empty() {
                            if fpoints[0].1 <= end_t {
                                break;
                            }
                        } else {
                            self.pos_x = end_t;
                            self.pos_y = end_t;
                            self.in_bracket = true;
                            placed_in_t = true;
                        }
                    }
                    is_t = false;
                    lslash = i;
                    end_t = -1;
                    last_t = i;
                    i -= 1;
                    continue;
                }
                let is_fn = ftag.starts_with(&fn_prefix);
                if replace_with_group(&mut ftag, &re) {
                    if (ftag.ends_with(&[u16::from(b')')])
                        && !is_fn
                        && (!ftag.starts_with(&[u16::from(b'(')])
                            || freq(&ftag, u16::from(b')')) >= 2))
                        || ftag.ends_with(&[u16::from(b'}')])
                    {
                        ftag.pop();
                        lslash -= 1;
                    }
                    if found[0].is_empty() && !is_t {
                        found[0] = ftag;
                        fpoints[0].0 = if i < last_tag { last_tag } else { i };
                        fpoints[0].1 = if i < last_tag { last_tag } else { lslash - 1 };
                    } else {
                        found[1] = ftag;
                        fpoints[1] = (i, lslash - 1);
                    }
                    if !is_t && !found[0].is_empty() && i <= self.from {
                        break;
                    }
                }
                lslash = i;
            } else if ch == u16::from(b'{') && i > 0 {
                let before = &txt[..i as usize];
                if find_last(before, u16::from(b'}')) >= find_last(before, u16::from(b'{')) {
                    brkt = false;
                    if txt[(i - 1) as usize] != u16::from(b'}') && has_r {
                        break;
                    }
                } else {
                    lslash = i - 1;
                }
            } else if ch == u16::from(b'}') && i > 0 {
                let before = &txt[..i as usize];
                if find_last(before, u16::from(b'}')) < find_last(before, u16::from(b'{')) {
                    lslash = i;
                    brkt = true;
                }
            }
            i -= 1;
        }

        if !is_t && !found[0].is_empty() {
            if self.in_bracket && !placed_in_t {
                self.pos_x = fpoints[0].0;
                self.pos_y = fpoints[0].1;
            }
            self.finding = std::mem::take(&mut found[0]);
            return true;
        }
        if last_tag >= 0 && self.in_bracket && !placed_in_t {
            let pos = if find_t_tag { bracket_end } else { last_tag };
            self.pos_x = pos;
            self.pos_y = pos;
        }
        false
    }

    /// Inserts or replaces `tag` at the last search position and optionally restores `reset_tag` after a selection.
    pub fn put_tag_in_text(&mut self, tag: &[u16], reset_tag: &[u16], restore_selection: bool) {
        let mut txt = self.state.text.clone();
        let mut where_pos;
        if !self.in_bracket {
            let mut wrapped = Vec::with_capacity(tag.len() + 2);
            wrapped.push(u16::from(b'{'));
            wrapped.extend_from_slice(tag);
            wrapped.push(u16::from(b'}'));
            let pos = self.pos_x as usize;
            txt.splice(pos..pos, wrapped);
            where_pos = self.cursor + tag.len() as isize + 2;
        } else {
            let pos = self.pos_x as usize;
            if self.pos_x < self.pos_y {
                let len = (self.pos_y - self.pos_x + 1) as usize;
                txt.drain(pos..pos + len);
                where_pos = if self.focus {
                    self.cursor + tag.len() as isize - (self.pos_y - self.pos_x)
                } else {
                    self.pos_x
                };
            } else {
                where_pos = if self.focus {
                    self.cursor + 1 + tag.len() as isize
                } else {
                    self.pos_x
                };
            }
            txt.splice(pos..pos, tag.iter().copied());
        }
        if tag.is_empty() {
            let empty_block = [u16::from(b'{'), u16::from(b'}')];
            while let Some(p) = txt.windows(2).position(|w| w == empty_block) {
                txt.drain(p..p + 2);
            }
            where_pos -= 1;
        }
        self.state.text = txt;
        if self.has_selection && !reset_tag.is_empty() {
            let mut addition = tag.len() as isize;
            if !self.in_bracket {
                addition += 2;
            } else if self.pos_y != self.pos_x {
                addition -= (self.pos_y - self.pos_x) + 1;
            }
            self.from += addition;
            self.to += addition;
            self.last_selection = (self.from, self.to);
            self.from = self.to;
            let last_pattern = self.last_pattern.clone();
            self.find_tag(&last_pattern, 3, false);
            self.put_tag_in_text(reset_tag, &[], true);
            return;
        }
        if restore_selection {
            self.state.selection_start = self.last_selection.0;
            self.state.selection_end = self.last_selection.1;
        } else {
            self.state.selection_start = where_pos;
            self.state.selection_end = where_pos;
        }
    }
}

/// Replaces the `pattern` match found from position 0, or inserts `tag` into the first override block.
pub fn put_tag_in_line(mut text: Vec<u16>, pattern: &[u16], tag: &[u16]) -> Vec<u16> {
    let mut editor = TagEditor::new(EditorText {
        text: text.clone(),
        selection_start: 0,
        selection_end: 0,
    });
    editor.find_tag(pattern, 1, false);
    if editor.in_bracket() && !text.is_empty() {
        let (x, y) = editor.position();
        if x < y {
            text.drain(x as usize..=(y as usize));
        }
        text.splice(x as usize..x as usize, tag.iter().copied());
    } else {
        let mut prefix = Vec::with_capacity(tag.len() + 2);
        prefix.push(u16::from(b'{'));
        prefix.extend_from_slice(tag);
        prefix.push(u16::from(b'}'));
        text.splice(0..0, prefix);
    }
    text
}

/// Toggles an ASS boolean formatting tag (`'b'`, `'i'`, `'u'`, `'s'`) at the selection or caret.
pub fn toggle_tag(state: EditorText, tag: u16, style_value: bool) -> EditorText {
    let mut editor = TagEditor::new(state);
    let mut value = vec![u16::from(if style_value { b'1' } else { b'0' })];
    let mut next = vec![u16::from(if style_value { b'0' } else { b'1' })];
    let mut pattern = vec![tag];
    pattern.extend_from_slice(&to_utf16("(0|1)"));
    if editor.find_tag(&pattern, 0, true) {
        value = editor.finding().to_vec();
        next = vec![u16::from(if value == [u16::from(b'1')] {
            b'0'
        } else {
            b'1'
        })];
    }
    let mut open = vec![u16::from(b'\\'), tag];
    open.extend_from_slice(&next);
    let mut reset = vec![u16::from(b'\\'), tag];
    reset.extend_from_slice(&value);
    editor.put_tag_in_text(&open, &reset, false);
    editor.into_state()
}

fn lower_ascii(c: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
        c - u16::from(b'A') + u16::from(b'a')
    } else {
        c
    }
}

fn find_no_case(hay: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > hay.len() {
        return None;
    }
    for i in from..=hay.len() - needle.len() {
        if hay[i..i + needle.len()]
            .iter()
            .zip(needle.iter())
            .all(|(&a, &b)| lower_ascii(a) == lower_ascii(b))
        {
            return Some(i);
        }
    }
    None
}

fn match_srt_tag(win: &[u16], tag: u16) -> Option<(usize, usize)> {
    for (i, &c) in win.iter().enumerate() {
        if c != u16::from(b'<') {
            continue;
        }
        let mut j = i + 1;
        if j < win.len() && win[j] == u16::from(b'/') {
            j += 1;
        }
        if j + 1 < win.len()
            && lower_ascii(win[j]) == lower_ascii(tag)
            && win[j + 1] == u16::from(b'>')
        {
            return Some((i, j + 2 - i));
        }
    }
    None
}

/// Toggles inline formatting in SRT (`<b>`/`<i>`/`<u>`/`<s>`) or MicroDVD (`{Y:b}`/`{Y:i}`).
pub fn toggle_non_ass_tag(state: EditorText, tag: u16, srt: bool) -> EditorText {
    let mut txt = state.text.clone();
    let mut from = state.selection_start;
    let mut to = state.selection_end;
    let mut where_pos = from;
    if srt {
        let open = [u16::from(b'<'), tag, u16::from(b'>')];
        let close = [u16::from(b'<'), u16::from(b'/'), tag, u16::from(b'>')];
        let mut matched = false;
        if let Some((start, len)) = match_srt_tag(&window(&txt, from), tag)
            && len + start >= 4
            && start <= 4
        {
            where_pos = from - 4 + start as isize;
            let pos = where_pos as usize;
            txt.splice(pos..pos + len, open);
            where_pos += 3;
            matched = true;
        }
        if !matched {
            let pos = from as usize;
            txt.splice(pos..pos, open);
            from += 3;
            to += 3;
            where_pos = from;
        }
        if from != to {
            let mut close_matched = false;
            if let Some((start, len)) = match_srt_tag(&window(&txt, to), tag)
                && len + start >= 4
                && start <= 4
            {
                let pos = (to - 4 + start as isize) as usize;
                txt.splice(pos..pos + len, close);
                where_pos = to + start as isize;
                close_matched = true;
            }
            if !close_matched {
                let pos = to as usize;
                txt.splice(pos..pos, close);
                where_pos = to + 4;
            }
        }
    } else if tag == u16::from(b'b') || tag == u16::from(b'i') {
        let find = [
            u16::from(b'{'),
            u16::from(b'y'),
            u16::from(b':'),
            tag,
            u16::from(b'}'),
        ];
        let put = [
            u16::from(b'{'),
            u16::from(b'Y'),
            u16::from(b':'),
            tag,
            u16::from(b'}'),
        ];
        let mut wheres = find_last(&sub_string(&txt, 0, from), u16::from(b'|'));
        if wheres == -1 {
            wheres = 0;
        }
        if let Some(found) = find_no_case(&txt, &find, wheres as usize) {
            where_pos = found as isize;
            txt.splice(found..found + find.len(), put);
        } else {
            let pos = wheres as usize;
            txt.splice(pos..pos, put);
            where_pos = wheres + put.len() as isize;
        }
    } else {
        return state;
    }
    EditorText {
        text: txt,
        selection_start: where_pos,
        selection_end: where_pos,
    }
}

/// Inserts a tag button's ASS override tag with a reset to the active value, style value, or `"0"`.
pub fn apply_tag_button<F>(
    state: EditorText,
    button_tag: &[u16],
    at_text_start: bool,
    style_value: F,
) -> EditorText
where
    F: Fn(&[u16]) -> Option<Vec<u16>>,
{
    let mut tag = button_tag.to_vec();
    if tag.first().copied() != Some(u16::from(b'\\')) {
        tag.insert(0, u16::from(b'\\'));
    }
    let delims = to_utf16("1234567890-&()[]");
    let mut findtag = Vec::new();
    let mut found = false;
    for (offset, &ch) in tag.iter().enumerate().skip(2) {
        if delims.contains(&ch) {
            found = true;
            findtag = tag[1..offset].to_vec();
            break;
        }
    }
    if !found {
        let bs = tag.iter().position(|&c| c == u16::from(b'\\')).unwrap_or(0);
        findtag = tag[bs + 1..].to_vec();
    }
    let fn_tag = to_utf16("fn");
    let is_fn = findtag.starts_with(&fn_tag);
    let is_r = findtag.starts_with(&[u16::from(b'r')]);
    let pattern = if is_fn {
        to_utf16("fn(.*)")
    } else if is_r {
        to_utf16("(r.*)")
    } else {
        let mut p = findtag.clone();
        p.extend_from_slice(&to_utf16("([0-9\\(&-].*)"));
        p
    };
    let mut editor = TagEditor::new(state);
    let mut result = Vec::new();
    if editor.find_tag(&pattern, i32::from(at_text_start), !at_text_start) {
        result = editor.finding().to_vec();
    } else if !is_r {
        let query = if is_fn { &fn_tag[..] } else { &findtag[..] };
        result = style_value(query).unwrap_or_else(|| vec![u16::from(b'0')]);
    }
    let reset = if result.is_empty() {
        Vec::new()
    } else if is_fn {
        let mut r = to_utf16("\\fn");
        r.extend_from_slice(&result);
        r
    } else if is_r {
        let mut r = vec![u16::from(b'\\')];
        r.extend_from_slice(&result);
        r
    } else {
        let mut r = vec![u16::from(b'\\')];
        r.extend_from_slice(&findtag);
        r.extend_from_slice(&result);
        r
    };
    editor.put_tag_in_text(&tag, &reset, false);
    editor.into_state()
}

fn plain_insert_position(text: &[u16], mut from: isize) -> isize {
    let rest = if from >= 0 && (from as usize) < text.len() {
        &text[from as usize..]
    } else {
        &[]
    };
    let klamras = rest
        .iter()
        .position(|&c| c == u16::from(b'{'))
        .map_or(-1, |p| p as isize);
    let klamrae = rest
        .iter()
        .position(|&c| c == u16::from(b'}'))
        .map_or(-1, |p| p as isize);
    if klamrae != -1 && (klamras == -1 || klamras > klamrae) && klamras < from && klamrae > from {
        from += klamrae + 1;
    }
    from
}

/// Replaces the selection with plain text, stepping out of an override block first if needed.
pub fn insert_tag_button_text(mut state: EditorText, insert: &[u16]) -> EditorText {
    let mut from = state.selection_start.min(state.selection_end);
    let to = state.selection_start.max(state.selection_end);
    if from != to {
        state.text.drain(from as usize..to as usize);
    }
    from = plain_insert_position(&state.text, from);
    from = from.min(state.text.len() as isize);
    state
        .text
        .splice(from as usize..from as usize, insert.iter().copied());
    from += insert.len() as isize;
    state.selection_start = from;
    state.selection_end = from;
    state
}

/// Inserts plain text at UTF-16 offset `from` (clamped to length), stepping out of an override block if needed.
pub fn insert_tag_button_text_at(mut text: Vec<u16>, from: isize, insert: &[u16]) -> Vec<u16> {
    let mut pos = plain_insert_position(&text, from);
    if pos >= text.len() as isize {
        pos = text.len() as isize;
    }
    text.splice(pos as usize..pos as usize, insert.iter().copied());
    text
}

/// Applies inline formatting markup in SRT or MicroDVD; TMPlayer and MPL2 are unchanged.
pub fn put_in_non_ass(
    state: EditorText,
    format: NonAssFormat,
    pattern_text: &[u16],
    tag: &[u16],
) -> EditorText {
    if format == NonAssFormat::TmPlayer {
        return state;
    }
    let mut txt = state.text.clone();
    let mut from = state.selection_start;
    let mut to = state.selection_end;
    let mut where_pos = from;
    if format == NonAssFormat::Srt {
        let mut pat = to_utf16("</?");
        pat.extend_from_slice(pattern_text);
        pat.push(u16::from(b'>'));
        let re = legacy_regex_case_insensitive(&pat);
        let mut open = Vec::with_capacity(tag.len() + 2);
        open.push(u16::from(b'<'));
        open.extend_from_slice(tag);
        open.push(u16::from(b'>'));
        let mut close = Vec::with_capacity(tag.len() + 3);
        close.push(u16::from(b'<'));
        close.push(u16::from(b'/'));
        close.extend_from_slice(tag);
        close.push(u16::from(b'>'));

        let mut matched = false;
        if let Some((start, len)) = match_at(re.as_ref(), &window(&txt, from))
            && len + start >= 4
            && start <= 4
        {
            where_pos = from - 4 + start as isize;
            let pos = where_pos as usize;
            txt.splice(pos..pos + len, open.iter().copied());
            where_pos += 3;
            matched = true;
        }
        if !matched {
            let pos = from as usize;
            txt.splice(pos..pos, open.iter().copied());
            from += 3;
            to += 3;
            where_pos = from;
        }
        if from != to {
            let mut close_matched = false;
            if let Some((start, len)) = match_at(re.as_ref(), &window(&txt, to))
                && len + start >= 4
                && start <= 4
            {
                let pos = (to - 4 + start as isize) as usize;
                txt.splice(pos..pos + len, close.iter().copied());
                where_pos = to + start as isize;
                close_matched = true;
            }
            if !close_matched {
                let pos = to as usize;
                txt.splice(pos..pos, close.iter().copied());
                where_pos = to + 4;
            }
        }
    } else if format == NonAssFormat::MicroDvd {
        let mut pat = to_utf16("\\{");
        pat.extend_from_slice(pattern_text);
        pat.push(u16::from(b'}'));
        let re = legacy_regex_case_insensitive(&pat);
        let mut wheres = find_last(&sub_string(&txt, 0, from), u16::from(b'|'));
        if wheres == -1 {
            wheres = 0;
        }
        let mut wrapped = Vec::with_capacity(tag.len() + 2);
        wrapped.push(u16::from(b'{'));
        wrapped.extend_from_slice(tag);
        wrapped.push(u16::from(b'}'));
        if let Some((start, len)) = match_at(re.as_ref(), &txt[wheres as usize..]) {
            where_pos = wheres + start as isize;
            let pos = where_pos as usize;
            txt.splice(pos..pos + len, wrapped);
        } else {
            let pos = wheres as usize;
            txt.splice(pos..pos, wrapped);
            where_pos = wheres + tag.len() as isize + 2;
        }
    }
    EditorText {
        text: txt,
        selection_start: where_pos,
        selection_end: where_pos,
    }
}

/// Applies non-ASS markup to the start of a whole line, stripping matching existing tags when present.
pub fn put_in_non_ass_line(
    mut line: Vec<u16>,
    format: NonAssFormat,
    text: &[u16],
    tag_pattern: &[u16],
) -> Vec<u16> {
    if format == NonAssFormat::TmPlayer {
        return line;
    }
    let srt = format == NonAssFormat::Srt;
    let open = u16::from(if srt { b'<' } else { b'{' });
    let close = u16::from(if srt { b'>' } else { b'}' });
    if line.first().copied() == Some(open) {
        let mut pat = if srt {
            vec![u16::from(b'<')]
        } else {
            to_utf16("\\{")
        };
        pat.extend_from_slice(tag_pattern);
        pat.push(close);
        if let Some(re) = legacy_regex_case_insensitive(&pat) {
            let utf8 = to_utf8(&line);
            let cleaned = re.replace_all(&utf8, "");
            line = to_utf16(&cleaned);
        }
    }
    let mut out = Vec::with_capacity(text.len() + 2 + line.len());
    out.push(open);
    out.extend_from_slice(text);
    out.push(close);
    out.extend_from_slice(&line);
    out
}
