use std::fmt::Write;

use hikari_document::SubtitleDocument;
use hikari_seams::TextMeasurePort;
use hikari_subtitle::{Line, LineId};

use crate::format::{atof_str, atoi_str, parse_c_double};
use crate::script::{
    ScriptState, TextSize, additional_position, default_position as script_default_position,
    edits_translation as script_edits_translation, end_ms, line_style as script_line_style,
    line_text as script_line_text, start_ms, text_size as script_text_size, zeroit,
};
use crate::script_resolution::script_resolution;
use crate::style::{StyleValues, decode_colour, decode_styles};
use crate::timebase::LegacyTimebase;
use crate::tools::{
    Overlay, OverlayPolygon, Pointer, PointerButton, PointerKind, ToolNotice, VisualHost,
    translation_mode,
};
use crate::view::PointF;

#[derive(Clone, Copy, Debug, Default)]
pub struct Mouse {
    pub x: i32,
    pub y: i32,
    pub leftc: bool,
    pub rightc: bool,
    pub middlec: bool,
    pub click: bool,
    pub left_is_down: bool,
    pub holding: bool,
    pub button_up: bool,
    pub moving: bool,
    pub shift: bool,
}

pub fn mouse(event: &Pointer) -> Mouse {
    let press = event.kind == PointerKind::Press;
    let leftc = press && event.button == PointerButton::Left;
    let rightc = press && event.button == PointerButton::Right;
    let middlec = press && event.button == PointerButton::Middle;
    let click = leftc || rightc || middlec;
    let button_up = event.kind == PointerKind::Release;
    let holding = if button_up {
        event.left_down || event.right_down || event.middle_down
    } else {
        click || event.left_down || event.right_down || event.middle_down
    };
    Mouse {
        x: event.x,
        y: event.y,
        leftc,
        rightc,
        middlec,
        click,
        left_is_down: event.left_down || leftc,
        holding,
        button_up,
        moving: event.kind == PointerKind::Move && !holding,
        shift: event.shift,
    }
}

pub fn several_lines(targets: &[LineId], active: Option<LineId>) -> bool {
    !(targets.len() == 1 && active == Some(targets[0]))
}

/// Formats `num` matching legacy `getfloat` with a precision format (`"5.3f"`, `"5.2f"`, `"5.0f"`, `"6.0f"`).
pub fn getfloat(num: f32, format: &str) -> String {
    let decimals: usize = if let Some(dot) = format.find('.') {
        format[dot + 1..].trim_end_matches('f').parse().unwrap_or(3)
    } else {
        3
    };
    let mut s = String::new();
    let _ = write!(s, "{:.prec$}", f64::from(num), prec = decimals);
    if !format.ends_with(".0f") {
        let bytes = s.as_bytes();
        let mut end = bytes.len();
        while end > 1 {
            if bytes[end - 1] == b'0' {
                end -= 1;
            } else if bytes[end - 1] == b'.' {
                end -= 1;
                break;
            } else {
                break;
            }
        }
        s.truncate(end);
    }
    s.trim().to_owned()
}

pub fn getfloat3(num: f32) -> String {
    getfloat(num, "5.3f")
}

pub fn to_double(text: &str) -> Option<f64> {
    parse_c_double(text)
}

pub fn atof(text: &str) -> f64 {
    atof_str(text)
}

pub fn atoi(text: &str) -> i32 {
    atoi_str(text)
}

pub fn utf16_to_byte_index(text: &str, u16_pos: usize) -> usize {
    let mut units = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if units >= u16_pos {
            return byte_idx;
        }
        units += ch.len_utf16();
    }
    text.len()
}

pub fn byte_to_utf16_index(text: &str, byte_pos: usize) -> usize {
    let clamped = byte_pos.min(text.len());
    text[..clamped].encode_utf16().count()
}

/// Closed set of override-tag regex patterns used by legacy visual tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagPattern<'a> {
    /// `fscx([0-9.-]+)` / `fscx([.0-9-]+)`
    NumberTag(&'a str),
    /// `frz?([0-9.-]+)`
    FrzOpt,
    /// `p([0-9]+)`
    DigitsTag(&'a str),
    /// `org\(([^\)]+)` (open org without requiring closing paren)
    OrgOpen,
    /// `org\(([^\)]+)\)` or `org\((.+)\)`
    OrgClosed,
    /// `(i?clip[^\)]+)`
    ClipOpen,
    /// `(i?clip[^)]+\))`
    ClipClosed,
    /// `(i?clip.)[^)]*\)`
    ClipMaskPrefix,
    /// `i?clip(.+)`
    ClipAny,
    /// `(i?clip\(.*m[^)]*)\)`
    VectorClip,
    /// `org(\([^\)]+)` (keeps leading `(`)
    OrgWithParen,
    /// `pos|move\(([,. 0-9-]+)\)`
    PosOrMove,
    /// `<tag>([0-9])`
    SingleDigitTag(&'a str),
    /// `<tag>([-0-9.,() &A-FH]+)` used by Hydra (`AllTagsTool`)
    AllTag(&'a str),
}

fn is_num_char(b: u8) -> bool {
    b.is_ascii_digit() || b == b'.' || b == b'-'
}

fn is_all_tag_val_char(b: u8) -> bool {
    b.is_ascii_digit()
        || matches!(
            b,
            b'-' | b'.' | b',' | b'(' | b')' | b' ' | b'&' | b'A'..=b'F' | b'H'
        )
}

/// Matches `^pattern` against `ftag` (everything after `\`), returning captured group 1 on match.
fn match_anchored(pattern: TagPattern<'_>, ftag: &str) -> Option<String> {
    let bytes = ftag.as_bytes();
    match pattern {
        TagPattern::NumberTag(name) => {
            let rest = ftag.strip_prefix(name)?;
            let len = rest.bytes().take_while(|&b| is_num_char(b)).count();
            (len > 0).then(|| rest[..len].to_owned())
        }
        TagPattern::FrzOpt => {
            let rest = ftag
                .strip_prefix("frz")
                .or_else(|| ftag.strip_prefix("fr"))?;
            let len = rest.bytes().take_while(|&b| is_num_char(b)).count();
            (len > 0).then(|| rest[..len].to_owned())
        }
        TagPattern::DigitsTag(name) => {
            let rest = ftag.strip_prefix(name)?;
            let len = rest.bytes().take_while(u8::is_ascii_digit).count();
            (len > 0).then(|| rest[..len].to_owned())
        }
        TagPattern::OrgOpen => {
            let rest = ftag.strip_prefix("org(")?;
            let len = rest.bytes().take_while(|&b| b != b')').count();
            (len > 0).then(|| rest[..len].to_owned())
        }
        TagPattern::OrgClosed => {
            let rest = ftag.strip_prefix("org(")?;
            let close = rest.find(')')?;
            (close > 0).then(|| rest[..close].to_owned())
        }
        TagPattern::ClipOpen => {
            if !bytes.starts_with(b"clip") && !bytes.starts_with(b"iclip") {
                return None;
            }
            let len = ftag.bytes().take_while(|&b| b != b')').count();
            (len > 0).then(|| ftag[..len].to_owned())
        }
        TagPattern::ClipClosed => {
            if !bytes.starts_with(b"clip") && !bytes.starts_with(b"iclip") {
                return None;
            }
            let close = ftag.find(')')?;
            Some(ftag[..=close].to_owned())
        }
        TagPattern::ClipMaskPrefix => {
            let prefix_len = if ftag.starts_with("iclip") {
                5
            } else if ftag.starts_with("clip") {
                4
            } else {
                return None;
            };
            let next_ch = ftag[prefix_len..].chars().next()?;
            let g1_end = prefix_len + next_ch.len_utf8();
            let close_rel = ftag[g1_end..].find(')')?;
            let match_end = g1_end + close_rel + 1;
            Some(format!("{}{}", &ftag[..g1_end], &ftag[match_end..]))
        }
        TagPattern::ClipAny => {
            let prefix_len = if ftag.starts_with("iclip") {
                5
            } else if ftag.starts_with("clip") {
                4
            } else {
                return None;
            };
            let rest = &ftag[prefix_len..];
            (!rest.is_empty()).then(|| rest.to_owned())
        }
        TagPattern::VectorClip => {
            let prefix_len = if ftag.starts_with("iclip(") {
                6
            } else if ftag.starts_with("clip(") {
                5
            } else {
                return None;
            };
            let after = &ftag[prefix_len..];
            let mut close_rel = None;
            let mut prev = 0usize;
            for (idx, b) in after.bytes().enumerate() {
                if b == b')' {
                    if after[prev..idx].contains('m') {
                        close_rel = Some(idx);
                    }
                    prev = idx + 1;
                }
            }
            let close_rel = close_rel?;
            let g1_end = prefix_len + close_rel;
            let match_end = g1_end + 1;
            Some(format!("{}{}", &ftag[..g1_end], &ftag[match_end..]))
        }
        TagPattern::OrgWithParen => {
            let rest = ftag.strip_prefix("org")?;
            if !rest.starts_with('(') {
                return None;
            }
            let len = rest.bytes().take_while(|&b| b != b')').count();
            (len > 0).then(|| format!("{}{}", &rest[..len], &rest[len..]))
        }
        TagPattern::PosOrMove => {
            if let Some(rest) = ftag.strip_prefix("pos") {
                return Some(rest.to_owned());
            }
            let bytes = ftag.as_bytes();
            let mut i = 0usize;
            while i + 5 <= bytes.len() {
                if bytes[i..].starts_with(b"move(") {
                    let start = i + 5;
                    let mut p = start;
                    while p < bytes.len()
                        && (bytes[p].is_ascii_digit()
                            || matches!(bytes[p], b',' | b'.' | b' ' | b'-'))
                    {
                        p += 1;
                    }
                    if p > start && p < bytes.len() && bytes[p] == b')' {
                        return Some(format!(
                            "{}{}{}",
                            &ftag[..i],
                            &ftag[start..p],
                            &ftag[p + 1..]
                        ));
                    }
                }
                i += 1;
            }
            None
        }
        TagPattern::SingleDigitTag(name) => {
            let rest = ftag.strip_prefix(name)?;
            let first = *rest.as_bytes().first()?;
            first.is_ascii_digit().then(|| rest.to_owned())
        }
        TagPattern::AllTag(name) => {
            let rest = ftag.strip_prefix(name)?;
            let len = rest.bytes().take_while(|&b| is_all_tag_val_char(b)).count();
            (len > 0).then(|| rest[..len].to_owned())
        }
    }
}

/// Finds the first match of `\\<pattern>` in `text`, returning `(group1_start, group1_len)`.
fn search_backslash_pattern(pattern: TagPattern<'_>, text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let after = &text[i + 1..];
            let matched = match pattern {
                TagPattern::NumberTag(name) => after.strip_prefix(name).and_then(|rest| {
                    let len = rest.bytes().take_while(|&b| is_num_char(b)).count();
                    (len > 0).then_some((i + 1 + name.len(), len))
                }),
                TagPattern::FrzOpt => {
                    let (prefix_len, rest) = if let Some(r) = after.strip_prefix("frz") {
                        (3, r)
                    } else if let Some(r) = after.strip_prefix("fr") {
                        (2, r)
                    } else {
                        i += 1;
                        continue;
                    };
                    let len = rest.bytes().take_while(|&b| is_num_char(b)).count();
                    (len > 0).then_some((i + 1 + prefix_len, len))
                }
                TagPattern::DigitsTag(name) => after.strip_prefix(name).and_then(|rest| {
                    let len = rest.bytes().take_while(u8::is_ascii_digit).count();
                    (len > 0).then_some((i + 1 + name.len(), len))
                }),
                TagPattern::OrgOpen => after.strip_prefix("org(").and_then(|rest| {
                    let len = rest.bytes().take_while(|&b| b != b')').count();
                    (len > 0).then_some((i + 5, len))
                }),
                TagPattern::OrgClosed => after.strip_prefix("org(").and_then(|rest| {
                    let close = rest.find(')')?;
                    (close > 0).then_some((i + 5, close))
                }),
                TagPattern::ClipOpen => {
                    if after.starts_with("clip") || after.starts_with("iclip") {
                        let len = after.bytes().take_while(|&b| b != b')').count();
                        (len > 0).then_some((i + 1, len))
                    } else {
                        None
                    }
                }
                TagPattern::ClipClosed => {
                    if after.starts_with("clip") || after.starts_with("iclip") {
                        after.find(')').map(|close| (i + 1, close + 1))
                    } else {
                        None
                    }
                }
                TagPattern::ClipMaskPrefix
                | TagPattern::ClipAny
                | TagPattern::VectorClip
                | TagPattern::OrgWithParen
                | TagPattern::PosOrMove
                | TagPattern::SingleDigitTag(_) => None,
                TagPattern::AllTag(name) => after.strip_prefix(name).and_then(|rest| {
                    let len = rest.bytes().take_while(|&b| is_all_tag_val_char(b)).count();
                    (len > 0).then_some((i + 1 + name.len(), len))
                }),
            };
            if matched.is_some() {
                return matched;
            }
        }
        i += 1;
    }
    None
}

/// Exact port of `core::legacy::findBrackets` operating on UTF-16 code units.
pub fn find_brackets_u16(units: &[u16], from: isize) -> (isize, isize) {
    let len = units.len();
    if len == 0 {
        return (-1, -1);
    }
    let mut have_start = false;
    let mut have_end = false;
    let mut end_pos: isize = -1;
    let mut start_pos: isize = -1;
    let mut i = if from - 1 < 1 { 1 } else { (from - 1) as usize };
    while i < len {
        let ch = units[i];
        if ch == b'}' as u16 {
            have_end = true;
            end_pos = i as isize;
        } else if ch == b'{' as u16 && (i as isize) + 1 > from && (i as isize) != from {
            if !have_end {
                break;
            }
            have_end = false;
        } else if have_end {
            break;
        }
        i += 1;
    }
    let mut k = if from >= 0 && (from as usize) < len {
        from as usize
    } else {
        len - 1
    };
    loop {
        let ch = units[k];
        if ch == b'{' as u16 {
            have_start = true;
            start_pos = k as isize;
        } else if ch == b'}' as u16 && (k as isize) + 1 < from {
            if !have_start {
                break;
            }
            have_start = false;
        } else if have_start {
            break;
        }
        if k == 0 {
            break;
        }
        k -= 1;
    }
    if have_end && i >= len && (end_pos + 1) < len as isize {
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindData {
    pub finding: String,
    pub x: isize,
    pub y: isize,
    pub in_bracket: bool,
}

/// Port of legacy `transform::TagFind` using UTF-16 code unit coordinates for caret parity.
#[derive(Clone, Debug, Default)]
pub struct TagFind {
    result: FindData,
    sel_from: isize,
    sel_to: isize,
    several: bool,
}

impl TagFind {
    pub fn set_selection(&mut self, from: isize, to: isize) {
        self.sel_from = from;
        self.sel_to = to;
    }

    pub fn set_several_lines(&mut self, several: bool) {
        self.several = several;
    }

    pub const fn selection(&self) -> (isize, isize) {
        (self.sel_from, self.sel_to)
    }

    pub const fn position_in_text(&self) -> (isize, isize) {
        (self.result.x, self.result.y)
    }

    pub fn result(&self) -> &FindData {
        &self.result
    }

    pub fn set_result(&mut self, result: FindData) {
        self.result = result;
    }

    pub fn find_tag(&mut self, pattern: TagPattern<'_>, text: &str, mode: i32) -> bool {
        let eff_mode = if self.several && mode == 0 { 1 } else { mode };
        let mut from = if self.several { 0 } else { self.sel_from };
        self.result = FindData::default();
        let units: Vec<u16> = text.encode_utf16().collect();
        let txtlen = units.len();
        if eff_mode == 2 && find_brackets_u16(&units, from).0 != 0 {
            from = 0;
        }
        if eff_mode == 1 {
            from = 0;
        }
        if txtlen == 0 {
            return false;
        }
        let mut brkt = true;
        let (mut bracket_start, mut bracket_end) = find_brackets_u16(&units, from);
        if bracket_start == -1 || bracket_start > bracket_end + 1 {
            self.result.in_bracket = false;
            bracket_end = from;
            brkt = false;
        } else {
            if bracket_start == bracket_end + 1 {
                let (bs, be) = find_brackets_u16(&units, bracket_start + 1);
                bracket_start = bs;
                bracket_end = be;
            }
            self.result.in_bracket = true;
        }
        self.result.x = bracket_end;
        self.result.y = bracket_end;

        let mut is_t = false;
        let mut has_r = false;
        let mut placed_in_t = false;
        let mut last_t = bracket_end - 1;
        let mut end_t = last_t;
        let mut lslash = bracket_end + 1;
        let mut last_tag: isize = -1;
        let mut found0 = String::new();
        let mut found1 = String::new();
        let mut fpoints0 = (0isize, 0isize);
        let mut fpoints1 = (0isize, 0isize);

        // MUST KILL: signed/unsigned comparisons turn -1 into the last index (matches legacy TagEditor)
        if (bracket_end as usize) == txtlen {
            bracket_end -= 1;
        }
        if (bracket_end as usize) > txtlen {
            bracket_end = txtlen as isize - 1;
        }
        if (bracket_start as usize) > txtlen {
            bracket_start = txtlen as isize - 1;
        }

        let slice_u16 = |a: isize, b: isize| -> String {
            if a < 0 || (a as usize) > txtlen {
                return String::new();
            }
            let start = a as usize;
            let count = (b - a + 1) as usize;
            let end = start.saturating_add(count).min(txtlen);
            String::from_utf16_lossy(&units[start..end])
        };

        let find_t_tag = matches!(
            pattern,
            TagPattern::AllTag(n) | TagPattern::NumberTag(n) | TagPattern::DigitsTag(n)
                if n.starts_with('t')
        );
        let mut i = bracket_end;
        while i >= 0 {
            let ch = units[i as usize];
            if ch == b'\\' as u16 && brkt {
                if i >= bracket_start {
                    last_tag = i;
                }
                let ftag = slice_u16(i + 1, lslash - 1);
                if ftag == "r" {
                    has_r = true;
                }
                if ftag.ends_with(')') && !find_t_tag {
                    if ftag.starts_with("t(") && !find_t_tag {
                        is_t = true;
                        end_t = lslash - 1;
                    } else {
                        let closes = ftag.bytes().filter(|&b| b == b')').count();
                        let opens = ftag.bytes().filter(|&b| b == b'(').count();
                        if closes > opens {
                            let check_end = (lslash as usize).min(txtlen);
                            let last_t_pos = units
                                .windows(3)
                                .rposition(|w| w == [b'\\' as u16, b't' as u16, b'(' as u16]);
                            let last_bs = units[..check_end]
                                .iter()
                                .rposition(|&c| c == b'(' as u16)
                                .map_or(-1isize, |p| p as isize);
                            let last_be = units[..check_end]
                                .iter()
                                .rposition(|&c| c == b')' as u16)
                                .map_or(-1isize, |p| p as isize);
                            if last_t_pos.is_some() && last_bs < last_be {
                                is_t = true;
                                end_t = lslash - 1;
                            }
                        }
                    }
                }
                if ftag.starts_with("t(") && !find_t_tag {
                    if end_t == -1 {
                        end_t = last_t;
                    }
                    if i <= from && from <= end_t {
                        if !found1.is_empty() && fpoints1.1 <= end_t {
                            self.result.x = fpoints1.0;
                            self.result.y = fpoints1.1;
                            self.result.finding = found1;
                            return true;
                        } else if !found0.is_empty() {
                            if fpoints0.1 <= end_t {
                                break;
                            }
                        } else {
                            self.result.x = end_t;
                            self.result.y = end_t;
                            self.result.in_bracket = true;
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
                let is_fn = ftag.starts_with("fn");
                if let Some(mut cap) = match_anchored(pattern, &ftag) {
                    let closes = cap.bytes().filter(|&b| b == b')').count();
                    if (cap.ends_with(')') && !is_fn && (!cap.starts_with('(') || closes >= 2))
                        || cap.ends_with('}')
                    {
                        cap.pop();
                        lslash -= 1;
                    }
                    if found0.is_empty() && !is_t {
                        found0 = cap;
                        fpoints0 = if i < last_tag {
                            (last_tag, last_tag)
                        } else {
                            (i, lslash - 1)
                        };
                    } else {
                        found1 = cap;
                        fpoints1 = (i, lslash - 1);
                    }
                    if !is_t && !found0.is_empty() && i <= from {
                        break;
                    }
                }
                lslash = i;
            } else if ch == b'{' as u16 && i > 0 {
                let before = &units[..i as usize];
                let last_close = before
                    .iter()
                    .rposition(|&c| c == b'}' as u16)
                    .map_or(-1isize, |p| p as isize);
                let last_open = before
                    .iter()
                    .rposition(|&c| c == b'{' as u16)
                    .map_or(-1isize, |p| p as isize);
                if last_close >= last_open {
                    brkt = false;
                    if units[(i - 1) as usize] != b'}' as u16 && has_r {
                        break;
                    }
                } else {
                    lslash = i - 1;
                }
            } else if ch == b'}' as u16 && i > 0 {
                let before = &units[..i as usize];
                let last_close = before
                    .iter()
                    .rposition(|&c| c == b'}' as u16)
                    .map_or(-1isize, |p| p as isize);
                let last_open = before
                    .iter()
                    .rposition(|&c| c == b'{' as u16)
                    .map_or(-1isize, |p| p as isize);
                if last_close < last_open {
                    lslash = i;
                    brkt = true;
                }
            }
            i -= 1;
        }

        if !is_t && !found0.is_empty() {
            if self.result.in_bracket && !placed_in_t {
                self.result.x = fpoints0.0;
                self.result.y = fpoints0.1;
            }
            self.result.finding = found0;
            return true;
        }
        if last_tag >= 0 && self.result.in_bracket && !placed_in_t {
            self.result.x = last_tag;
            self.result.y = last_tag;
        }
        false
    }

    pub fn replace_all(
        &self,
        pattern: TagPattern<'_>,
        tag: &str,
        text: &mut String,
        mut func: impl FnMut(&FindData, &mut String),
        return_pos_when_no_tags: bool,
    ) -> i32 {
        let mut replaces = 0;
        let mut text_position = 0usize;
        let mut need_first_replace = true;
        let units: Vec<u16> = text.encode_utf16().collect();
        let tpos = find_brackets_u16(&units, 0);
        while text_position <= text.len()
            && let Some((rel_start, len_match)) =
                search_backslash_pattern(pattern, &text[text_position..])
        {
            let position = text_position + rel_start;
            let finding = text[position..position + len_match].to_owned();
            let pos_u16 = byte_to_utf16_index(text, position) as isize;
            let len_u16 = finding.encode_utf16().count() as isize;
            let res = FindData {
                finding,
                x: pos_u16,
                y: len_u16,
                in_bracket: true,
            };
            let mut changed_value = String::new();
            func(&res, &mut changed_value);
            if tpos.0 <= pos_u16 && pos_u16 <= tpos.1 {
                need_first_replace = false;
            }
            text.replace_range(position..position + len_match, &changed_value);
            text_position = position + changed_value.len();
            replaces += 1;
        }
        if return_pos_when_no_tags && need_first_replace {
            let pos = usize::from(text.starts_with('{'));
            let res = FindData {
                finding: String::new(),
                x: pos as isize,
                y: pos as isize,
                in_bracket: pos == 1,
            };
            let mut changed_value = String::new();
            func(&res, &mut changed_value);
            let mut inserted = format!("\\{tag}{changed_value}");
            if !res.in_bracket {
                inserted = format!("{{{inserted}}}");
            }
            if !inserted.is_empty() {
                text.insert_str(pos, &inserted);
            }
        }
        replaces
    }

    pub fn replace(&self, replacement: &str, text: &mut String) -> i32 {
        let u16_len = text.encode_utf16().count() as isize;
        let x = self.result.x.clamp(0, u16_len) as usize;
        let y = self.result.y;
        if text.is_empty() {
            text.push('{');
            text.push_str(replacement);
            text.push('}');
            return 1;
        }
        let byte_x = utf16_to_byte_index(text, x);
        if !self.result.in_bracket {
            let wrapped = format!("{{{replacement}}}");
            text.insert_str(byte_x, &wrapped);
            return 1;
        }
        if (x as isize) < y {
            let end_u16 = (y + 1) as usize;
            let byte_end = utf16_to_byte_index(text, end_u16);
            text.replace_range(byte_x..byte_end, replacement);
        } else {
            text.insert_str(byte_x, replacement);
        }
        0
    }

    pub fn get_double(&self) -> Option<f64> {
        to_double(&self.result.finding)
    }

    pub fn get_two_value_double(&self) -> Option<(f64, f64)> {
        let (first, rest) = match self.result.finding.find(',') {
            Some(c) => (&self.result.finding[..c], &self.result.finding[c + 1..]),
            None => (self.result.finding.as_str(), ""),
        };
        Some((to_double(first)?, to_double(rest)?))
    }

    pub fn get_text_result(&self) -> Option<&str> {
        (!self.result.finding.is_empty()).then_some(self.result.finding.as_str())
    }
}

pub fn change_text_u16(text: &mut String, what: &str, in_bracket: bool, x: isize, y: isize) -> i32 {
    let u16_len = text.encode_utf16().count() as isize;
    let px = x.clamp(0, u16_len) as usize;
    let byte_x = utf16_to_byte_index(text, px);
    if !in_bracket {
        let wrapped = format!("{{{what}}}");
        text.insert_str(byte_x, &wrapped);
        return 1;
    }
    if (px as isize) < y {
        let byte_end = utf16_to_byte_index(text, (y + 1) as usize);
        text.replace_range(byte_x..byte_end, what);
    } else {
        text.insert_str(byte_x, what);
    }
    0
}

pub struct Context<'a> {
    pub document: Option<&'a SubtitleDocument>,
    pub styles: Vec<StyleValues>,
    pub width: i32,
    pub height: i32,
    pub time_ms: i32,
    pub timebase: LegacyTimebase,
    pub measure: Option<&'a dyn TextMeasurePort>,
    pub ignore_filtered: bool,
    pub active: Option<Line>,
    pub editor_text: String,
    pub editor_is_translation: bool,
}

impl<'a> Context<'a> {
    /// The script on its own at `time_ms`, with no video window and nothing being edited.
    pub fn of_document(
        document: &'a SubtitleDocument,
        time_ms: i32,
        measure: Option<&'a dyn TextMeasurePort>,
    ) -> Self {
        let script = script_resolution(document);
        Self {
            document: Some(document),
            styles: decode_styles(document),
            width: script.width,
            height: script.height,
            time_ms,
            timebase: LegacyTimebase::default(),
            measure,
            ignore_filtered: false,
            active: None,
            editor_text: String::new(),
            editor_is_translation: false,
        }
    }

    pub fn from_host(host: &'a dyn VisualHost, with_styles: bool) -> Self {
        let session = host.session();
        let mut styles = Vec::new();
        let mut active = None;
        let mut editor_text = String::new();
        let mut editor_is_translation = false;
        let document = session.map(|s| s.document());
        if let Some(s) = session {
            if with_styles {
                styles = decode_styles(s.document());
            }
            if let Some(id) = host.active_line() {
                if let Some(draft) = s.draft_record()
                    && draft.id == id
                {
                    active = Some(draft);
                } else if let Some(line) = s.document().line(id) {
                    active = Some((**line).clone());
                }
            }
            if let Some(ref a) = active {
                editor_is_translation = translation_mode(s) && !a.translation().is_empty();
                let raw = if editor_is_translation {
                    a.translation()
                } else {
                    &a.text
                };
                editor_text = String::from_utf8_lossy(raw).into_owned();
            }
        }
        Self {
            document,
            styles,
            width: host.view().script_width(),
            height: host.view().script_height(),
            time_ms: host.video_time_ms() as i32,
            timebase: host.timebase(),
            measure: host.text_measure(),
            ignore_filtered: host.ignore_filtered(),
            active,
            editor_text,
            editor_is_translation,
        }
    }

    pub fn as_script_state(&self) -> ScriptState<'_> {
        ScriptState {
            document: self.document,
            styles: self.styles.clone(),
            width: self.width,
            height: self.height,
            time_ms: self.time_ms,
            timebase: self.timebase.clone(),
            measure: self.measure,
            ignore_filtered: self.ignore_filtered,
            active: self.active.clone(),
        }
    }
}

pub fn line_text(line: &Line) -> String {
    script_line_text(line)
}

pub fn edits_translation(line: &Line) -> bool {
    script_edits_translation(line)
}

pub fn default_style() -> StyleValues {
    StyleValues {
        name: b"Default".to_vec(),
        fontname: b"Garamond".to_vec(),
        fontsize: b"40".to_vec(),
        primary: decode_colour(b"&H00FFFFFF&"),
        secondary: decode_colour(b"&H00000000&"),
        outline: decode_colour(b"&H00FF0000&"),
        back: decode_colour(b"&H00000000&"),
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        spacing: b"0".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"2".to_vec(),
        alignment: b"2".to_vec(),
        margin_left: b"20".to_vec(),
        margin_right: b"20".to_vec(),
        margin_vertical: b"20".to_vec(),
        encoding: b"1".to_vec(),
        complete: true,
        ..StyleValues::default()
    }
}

pub fn line_style(ctx: &Context<'_>, name: &[u8]) -> StyleValues {
    if !name.is_empty()
        && let Some(s) = ctx.styles.iter().find(|s| s.name == name)
    {
        return s.clone();
    }
    ctx.styles.first().cloned().unwrap_or_else(default_style)
}

pub fn style_number(value: &[u8], initial: f64) -> f64 {
    let s = String::from_utf8_lossy(value);
    to_double(&s).unwrap_or_else(|| {
        let _ = initial;
        f64::from(atoi(&s))
    })
}

pub fn default_position(
    line: &Line,
    style: &StyleValues,
    an: i32,
    width: i32,
    height: i32,
) -> PointF {
    script_default_position(line, style, an, width, height)
}

fn find_pos_move(text: &str) -> Option<(usize, usize, bool, &str)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let (is_move, open) = if bytes[i + 1..].starts_with(b"pos(") {
                (false, i + 5)
            } else if bytes[i + 1..].starts_with(b"move(") {
                (true, i + 6)
            } else {
                i += 1;
                continue;
            };
            if let Some(rel) = bytes[open..].iter().position(|&b| b == b')')
                && rel > 0
            {
                let close = open + rel;
                return Some((i, close + 1 - i, is_move, &text[open..close]));
            }
        }
        i += 1;
    }
    None
}

fn find_an(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'\\'
            && bytes[i + 1] == b'a'
            && bytes[i + 2] == b'n'
            && bytes[i + 3].is_ascii_digit()
        {
            let start = i + 3;
            let mut end = start + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            return Some(&text[start..end]);
        }
        i += 1;
    }
    None
}

fn tokens_legacy(text: &str, delim: char, strtok: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    while start <= text.len() {
        match text[start..].find(delim) {
            Some(rel) => {
                let end = start + rel;
                let tok = &text[start..end];
                if !strtok || !tok.is_empty() {
                    out.push(tok);
                }
                start = end + delim.len_utf8();
            }
            None => {
                let tok = &text[start..];
                if !tok.is_empty() {
                    out.push(tok);
                }
                break;
            }
        }
    }
    out
}

pub fn move_times(ctx: &Context<'_>) -> (i32, i32) {
    let Some(active) = &ctx.active else {
        return (0, 0);
    };
    let tb = &ctx.timebase;
    let start_time = zeroit(start_ms(active));
    let end_time = zeroit(end_ms(active));
    let msstart = tb.ms_at(tb.frame_at(start_time));
    let msend = tb.ms_at(tb.frame_at(end_time) - 1);
    let diff = end_time - start_time;
    (
        (msstart - start_time).abs(),
        diff - (end_time - msend).abs(),
    )
}

pub fn posn_scale(
    ctx: &Context<'_>,
    find: &mut TagFind,
    from_start: bool,
    scale: Option<&mut PointF>,
    an: Option<&mut i32>,
    mut tbl: Option<&mut [f64; 7]>,
) -> PointF {
    let mut ppos = PointF::new(0.0, 0.0);
    let Some(line) = &ctx.active else {
        return ppos;
    };
    let txt = &ctx.editor_text;
    let current_style = line_style(ctx, &line.style);
    let mut foundpos = false;
    if let Some((_, _, _, args)) = find_pos_move(txt)
        && let Some(t) = tbl.as_deref_mut()
    {
        let mut ipos = 0usize;
        for token in tokens_legacy(args, ',', false) {
            if ipos >= 6 {
                break;
            }
            t[ipos] = to_double(token).unwrap_or(0.0);
            ipos += 1;
        }
        t[4] += f64::from(start_ms(line));
        t[5] += f64::from(start_ms(line));
        t[6] = ipos as f64;
        if ipos > 1 {
            ppos.x = t[0] as f32;
            ppos.y = t[1] as f32;
            foundpos = true;
        }
    } else if let Some(t) = tbl.as_deref_mut() {
        t[6] = 0.0;
    }
    if let Some(t) = tbl
        && t[6] < 4.0
    {
        let start_time = zeroit(start_ms(line));
        let (start, end) = move_times(ctx);
        t[4] = f64::from(start_time + start);
        t[5] = f64::from(start_time + end);
    }
    let mode = i32::from(from_start);
    let fscx = if find.find_tag(TagPattern::NumberTag("fscx"), txt, mode) {
        find.get_double()
            .unwrap_or_else(|| style_number(&current_style.scale_x, 100.0))
    } else {
        style_number(&current_style.scale_x, 100.0)
    };
    let fscy = if find.find_tag(TagPattern::NumberTag("fscy"), txt, mode) {
        find.get_double()
            .unwrap_or_else(|| style_number(&current_style.scale_y, 100.0))
    } else {
        style_number(&current_style.scale_y, 100.0)
    };
    if let Some(sc) = scale {
        sc.x = (fscx / 100.0) as f32;
        sc.y = (fscy / 100.0) as f32;
    }
    let tmpan = find_an(txt)
        .map(atoi)
        .unwrap_or_else(|| atoi(&String::from_utf8_lossy(&current_style.alignment)));
    if let Some(out_an) = an {
        *out_an = tmpan;
    }
    if foundpos {
        return ppos;
    }
    default_position(line, &current_style, tmpan, ctx.width, ctx.height)
}

pub fn calc_move_pos(ctx: &Context<'_>, tbl: &mut [f64; 7], start: i32, end: i32) -> PointF {
    let time = ctx.time_ms;
    if tbl[6] < 6.0 {
        tbl[4] = f64::from(start);
        tbl[5] = f64::from(end);
    }
    let tmpt = (f64::from(time) - tbl[4]) as f32;
    let tmpt1 = (tbl[5] - tbl[4]) as f32;
    let actime = tmpt / tmpt1;
    let (distx, disty) = if f64::from(time) < tbl[4] {
        (tbl[0] as f32, tbl[1] as f32)
    } else if f64::from(time) > tbl[5] {
        (tbl[2] as f32, tbl[3] as f32)
    } else {
        (
            (tbl[0] - ((tbl[0] - tbl[2]) * f64::from(actime))) as f32,
            (tbl[1] - ((tbl[1] - tbl[3]) * f64::from(actime))) as f32,
        )
    };
    PointF::new(distx, disty)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinePosition {
    pub pos: PointF,
    pub text_x: isize,
    pub text_y: isize,
    pub put_in_bracket: bool,
}

pub fn line_position(
    ctx: &Context<'_>,
    line: &Line,
    log: &mut dyn FnMut(ToolNotice),
) -> LinePosition {
    let mut out = LinePosition::default();
    let current_style = line_style(ctx, &line.style);
    let txt = line_text(line);
    if let Some((start, len, _, args)) = find_pos_move(&txt) {
        let (first, rest) = match args.find(',') {
            Some(c) => (&args[..c], &args[c + 1..]),
            None => (args, ""),
        };
        let (second, _) = match rest.find(',') {
            Some(c) => (&rest[..c], &rest[c + 1..]),
            None => (rest, ""),
        };
        let posx = to_double(first);
        let posy = to_double(second);
        out.text_x = byte_to_utf16_index(&txt, start) as isize;
        out.text_y = txt[start..start + len].encode_utf16().count() as isize;
        out.pos = PointF::new(posx.unwrap_or(0.0) as f32, posy.unwrap_or(0.0) as f32);
        if posx.is_some() && posy.is_some() {
            return out;
        }
    }
    if txt.starts_with('{') {
        out.text_x = 1;
        out.text_y = 0;
    } else {
        out.text_x = 0;
        out.text_y = 0;
        out.put_in_bracket = true;
    }
    let an = find_an(&txt)
        .map(atoi)
        .unwrap_or_else(|| atoi(&String::from_utf8_lossy(&current_style.alignment)));
    out.pos = default_position(line, &current_style, an, ctx.width, ctx.height);
    let state = ctx.as_script_state();
    let additional = additional_position(&state, line, log);
    out.pos.y += additional.y;
    out
}

pub fn text_size(
    ctx: &Context<'_>,
    line: &Line,
    style: Option<&StyleValues>,
    keep_extra_lead: bool,
    log: &mut dyn FnMut(ToolNotice),
) -> TextSize {
    let state = ctx.as_script_state();
    let fallback = style.cloned().unwrap_or_else(|| {
        let style_name = ctx
            .active
            .as_ref()
            .map_or(line.style.as_slice(), |a| a.style.as_slice());
        script_line_style(&state, style_name)
    });
    script_text_size(&state, line, Some(&fallback), keep_extra_lead, log)
}

pub const CLIP_POINT_FORMAT: &str = "6.2f";

#[derive(Clone, Debug, PartialEq)]
pub struct ClipPoint {
    pub x: f32,
    pub y: f32,
    pub kind: &'static str,
    pub start: bool,
}

pub fn vector_points(vector: &str) -> Vec<ClipPoint> {
    let mut points = Vec::new();
    let mut tmpx = 0.0_f64;
    let mut gotx = false;
    let mut start = false;
    let mut points_after_start = 1;
    let mut kind: &'static str = "m";
    for mut token in tokens_legacy(vector, ' ', true) {
        if token == "p" {
            token = "s";
        }
        if matches!(token, "m" | "l" | "b" | "s") {
            kind = match token {
                "m" => "m",
                "l" => "l",
                "b" => "b",
                _ => "s",
            };
            start = true;
            points_after_start = 1;
        } else if token == "c" {
            start = true;
            continue;
        } else if gotx {
            let Some(tmpy) = to_double(token) else {
                gotx = false;
                continue;
            };
            points.push(ClipPoint {
                x: tmpx as f32,
                y: tmpy as f32,
                kind,
                start,
            });
            gotx = false;
            if kind == "l"
                || (kind == "m" && points_after_start == 1)
                || (kind == "b" && points_after_start == 3)
            {
                if kind == "m" {
                    kind = "l";
                }
                start = true;
                points_after_start = 0;
            } else {
                start = false;
            }
            points_after_start += 1;
        } else if let Some(vx) = to_double(token) {
            tmpx = vx;
            gotx = true;
        }
    }
    points
}

fn rectangle_points(clip: &str, points: &mut Vec<ClipPoint>) -> bool {
    let mut xy = [0.0_f32; 4];
    let mut counter = 0usize;
    let mut is_bad = false;
    for token in tokens_legacy(clip, ',', true) {
        if let Some(value) = to_double(token) {
            if counter < 4 {
                xy[counter] = value as f32;
            }
            counter += 1;
        } else {
            is_bad = true;
        }
    }
    if is_bad {
        return false;
    }
    points.push(ClipPoint {
        x: xy[0],
        y: xy[1],
        kind: "m",
        start: true,
    });
    points.push(ClipPoint {
        x: xy[2],
        y: xy[1],
        kind: "l",
        start: true,
    });
    points.push(ClipPoint {
        x: xy[2],
        y: xy[3],
        kind: "l",
        start: true,
    });
    points.push(ClipPoint {
        x: xy[0],
        y: xy[3],
        kind: "l",
        start: true,
    });
    true
}

fn clip_points(clip: &str, vector_scale: &mut i32) -> Vec<ClipPoint> {
    let mut points = Vec::new();
    let clip_freq = clip.bytes().filter(|&b| b == b',').count();
    if clip_freq >= 3 {
        let _ = rectangle_points(clip, &mut points);
        return points;
    }
    let body = if clip_freq >= 1 {
        let (head, rest) = match clip.find(',') {
            Some(c) => (&clip[..c], &clip[c + 1..]),
            None => (clip, ""),
        };
        let scale = atoi(head);
        if scale > 0 {
            *vector_scale = scale;
        }
        rest
    } else {
        clip
    };
    vector_points(body)
}

fn write_clip(
    find: &TagFind,
    text: &mut String,
    mut newclip: String,
    vector_scale: i32,
    points: &[ClipPoint],
    mut mv: impl FnMut(&ClipPoint) -> (f32, f32),
    format: &str,
) {
    let psize = points.len();
    if psize == 0 {
        return;
    }
    let mut lasttype = "";
    let mut count_b = 0;
    let mut spline = false;
    if vector_scale > 1 {
        let _ = write!(newclip, "{vector_scale},");
    }
    for (i, pos) in points.iter().enumerate() {
        let (x, y) = mv(pos);
        if count_b != 0 && !pos.start {
            newclip.push_str(&getfloat(x, format));
            newclip.push(' ');
            newclip.push_str(&getfloat(y, format));
            newclip.push(' ');
            count_b += 1;
        } else {
            if spline {
                newclip.push_str("c ");
                spline = false;
            }
            if lasttype != pos.kind || pos.kind == "m" {
                newclip.push_str(pos.kind);
                newclip.push(' ');
                lasttype = pos.kind;
            }
            newclip.push_str(&getfloat(x, format));
            newclip.push(' ');
            newclip.push_str(&getfloat(y, format));
            newclip.push(' ');
            if pos.kind == "b" || pos.kind == "s" {
                count_b = 1;
                if pos.kind == "s" {
                    spline = true;
                }
            }
        }
        if pos.kind == "m" && psize > 1 && (i >= psize - 1 || points[i + 1].kind == "m") {
            newclip.push_str("l ");
            newclip.push_str(&getfloat(x, format));
            newclip.push(' ');
            newclip.push_str(&getfloat(y, format));
            newclip.push(' ');
        }
    }
    if spline {
        newclip.push_str("c ");
    }
    while newclip.ends_with(|c: char| c.is_ascii_whitespace()) {
        newclip.pop();
    }
    find.replace(&newclip, text);
}

pub fn rotate_z(point: PointF, sin_of_angle: f32, cos_of_angle: f32, pivot: PointF) -> PointF {
    let x = point.x - pivot.x;
    let y = point.y - pivot.y;
    PointF::new(
        (x * cos_of_angle) - (y * sin_of_angle) + pivot.x,
        (x * sin_of_angle) + (y * cos_of_angle) + pivot.y,
    )
}

pub fn change_org(
    ctx: &Context<'_>,
    find: &mut TagFind,
    text: &mut String,
    line: &Line,
    coordx: f32,
    coordy: f32,
    log: &mut dyn FnMut(ToolNotice),
) {
    let mut orgx = 0.0_f64;
    let mut orgy = 0.0_f64;
    let mut put_in_brackets = false;
    let mut sx;
    let mut sy;
    let search_in = if text.is_empty() {
        ctx.editor_text.as_str()
    } else {
        text.as_str()
    };
    if find.find_tag(TagPattern::OrgClosed, search_in, 1) {
        if let Some((ox, oy)) = find.get_two_value_double() {
            orgx = ox;
            orgy = oy;
        }
        sx = find.result().x;
        sy = find.result().y;
    } else {
        let pos = line_position(ctx, line, log);
        put_in_brackets = pos.put_in_bracket;
        sx = pos.text_x;
        sy = pos.text_y;
        orgx = f64::from(pos.pos.x);
        orgy = f64::from(pos.pos.y);
        if sy == 0 {
            let pos_tag = format!("\\pos({},{})", getfloat3(pos.pos.x), getfloat3(pos.pos.y));
            let append = change_text_u16(text, &pos_tag, !put_in_brackets, sx, sy);
            sx += pos_tag.encode_utf16().count() as isize + append as isize;
            put_in_brackets = false;
        }
        // MUST KILL: sy = sx - 1 makes change_text insert instead of replace
        sy = sx - 1;
    }
    let org_tag = format!(
        "\\org({},{})",
        getfloat3((orgx + f64::from(coordx)) as f32),
        getfloat3((orgy + f64::from(coordy)) as f32)
    );
    change_text_u16(text, &org_tag, !put_in_brackets, sx, sy);
}

pub fn change_clip_scale(
    find: &mut TagFind,
    text: &mut String,
    pivot: PointF,
    scalex: f32,
    scaley: f32,
) {
    if !find.find_tag(TagPattern::ClipClosed, text, 1) {
        return;
    }
    let Some(clip1) = find.get_text_result().map(str::to_owned) else {
        return;
    };
    let (prefix, clip) = match clip1.find('(') {
        Some(c) => (&clip1[..c], &clip1[c + 1..]),
        None => (clip1.as_str(), ""),
    };
    let newclip = format!("\\{prefix}(");
    let mut vector_scale = 1;
    let points = clip_points(clip, &mut vector_scale);
    let units = 2.0_f32.powi(vector_scale - 1);
    let p = PointF::new(pivot.x * units, pivot.y * units);
    write_clip(
        find,
        text,
        newclip,
        vector_scale,
        &points,
        |pos| {
            (
                p.x + ((pos.x - p.x) * scalex) + 0.5,
                p.y + ((pos.y - p.y) * scaley) + 0.5,
            )
        },
        "5.0f",
    );
}

pub fn change_clip_rotation_z(
    find: &mut TagFind,
    text: &mut String,
    pivot: PointF,
    sinus: f32,
    cosinus: f32,
) {
    if !find.find_tag(TagPattern::ClipClosed, text, 1) {
        return;
    }
    let Some(clip1) = find.get_text_result().map(str::to_owned) else {
        return;
    };
    let (prefix, clip) = match clip1.find('(') {
        Some(c) => (&clip1[..c], &clip1[c + 1..]),
        None => (clip1.as_str(), ""),
    };
    let newclip = format!("\\{prefix}(");
    let mut vector_scale = 1;
    let points = clip_points(clip, &mut vector_scale);
    write_clip(
        find,
        text,
        newclip,
        vector_scale,
        &points,
        |pos| {
            let posxy = rotate_z(PointF::new(pos.x, pos.y), sinus, cosinus, pivot);
            (
                (f64::from(posxy.x) + 0.5) as f32,
                (f64::from(posxy.y) + 0.5) as f32,
            )
        },
        "5.0f",
    );
}

pub fn map_clip(find: &mut TagFind, text: &mut String, mut map: impl FnMut(PointF) -> PointF) {
    if !find.find_tag(TagPattern::ClipClosed, text, 1) {
        return;
    }
    let Some(clip1) = find.get_text_result().map(str::to_owned) else {
        return;
    };
    let (prefix, clip) = match clip1.find('(') {
        Some(c) => (&clip1[..c], &clip1[c + 1..]),
        None => (clip1.as_str(), ""),
    };
    let newclip = format!("\\{prefix}(");
    let mut vector_scale = 1;
    let points = clip_points(clip, &mut vector_scale);
    let units = 2.0_f32.powi(vector_scale - 1);
    write_clip(
        find,
        text,
        newclip,
        vector_scale,
        &points,
        |pos| {
            let to = map(PointF::new(pos.x / units, pos.y / units));
            (to.x * units, to.y * units)
        },
        "5.2f",
    );
}

pub fn move_text(pos: PointF, tbl: &[f64; 7], line_start_ms: i32) -> String {
    let pos1 = PointF::new((tbl[2] - tbl[0]) as f32, (tbl[3] - tbl[1]) as f32);
    let start_time = zeroit(line_start_ms);
    format!(
        "\\move({},{},{},{},{},{})",
        getfloat3(pos.x),
        getfloat3(pos.y),
        getfloat3(pos.x + pos1.x),
        getfloat3(pos.y + pos1.y),
        getfloat((tbl[4] - f64::from(start_time)) as f32, "6.0f"),
        getfloat((tbl[5] - f64::from(start_time)) as f32, "6.0f")
    )
}

pub fn draw_arrow(out: &mut Overlay, from: PointF, to: PointF, diff: i32) -> PointF {
    let pdiff = PointF::new(from.x - to.x, from.y - to.y);
    let len = (pdiff.x * pdiff.x + pdiff.y * pdiff.y).sqrt();
    let diff_units = if len == 0.0 {
        PointF::new(0.0, 0.0)
    } else {
        PointF::new(pdiff.x / len, pdiff.y / len)
    };
    let u = out.unit;
    let k = (12 + diff) as f32 * u;
    let pend = PointF::new(to.x + diff_units.x * k, to.y + diff_units.y * k);
    let halfbase = PointF::new(-diff_units.y * 5.0 * u, diff_units.x * 5.0 * u);
    out.polygons.push(OverlayPolygon {
        points: vec![
            PointF::new(
                pend.x - diff_units.x * 12.0 * u,
                pend.y - diff_units.y * 12.0 * u,
            ),
            PointF::new(pend.x + halfbase.x, pend.y + halfbase.y),
            PointF::new(pend.x - halfbase.x, pend.y - halfbase.y),
        ],
        fill: out.handles.fill,
        border: out.handles.border,
        more: Vec::new(),
        above: false,
    });
    pend
}

pub fn line_box(
    ctx: &Context<'_>,
    line: &Line,
    log: &mut dyn FnMut(ToolNotice),
) -> Option<(PointF, PointF)> {
    let style = line_style(ctx, &line.style);
    let ts = text_size(ctx, line, Some(&style), true, log);
    if ts.size.x <= 0.0 || ts.size.y <= 0.0 {
        return None;
    }
    let mut pos = line_position(ctx, line, log).pos;
    let txt = line_text(line);
    if let Some((_, _, true, args)) = find_pos_move(&txt) {
        let mut v = [0.0_f64; 6];
        let mut n = 0usize;
        for token in tokens_legacy(args, ',', false) {
            if n >= v.len() {
                break;
            }
            v[n] = to_double(token).unwrap_or(0.0);
            n += 1;
        }
        if n >= 4 {
            let length = f64::from(end_ms(line) - start_ms(line));
            let mut t1 = if n >= 6 { v[4] } else { 0.0 };
            let mut t2 = if n >= 6 { v[5] } else { length };
            if t1 <= 0.0 && t2 <= 0.0 {
                t1 = 0.0;
                t2 = length;
            }
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            let t = f64::from(ctx.time_ms - start_ms(line));
            let k = if t <= t1 {
                0.0
            } else if t >= t2 {
                1.0
            } else {
                (t - t1) / (t2 - t1)
            };
            pos = PointF::new(
                (v[0] + (v[2] - v[0]) * k) as f32,
                (v[1] + (v[3] - v[1]) * k) as f32,
            );
        }
    }
    let an = find_an(&txt)
        .map(atoi)
        .unwrap_or_else(|| atoi(&String::from_utf8_lossy(&style.alignment)));
    let mut a = PointF::new(pos.x - ts.border.x / 2.0, pos.y - ts.border.y / 2.0);
    let mut b = PointF::new(
        pos.x + ts.size.x + ts.border.x / 2.0,
        pos.y + ts.size.y + ts.border.y / 2.0,
    );
    let dx = if an % 3 == 0 {
        ts.size.x
    } else if an % 3 == 2 {
        ts.size.x / 2.0
    } else {
        0.0
    };
    let dy = if an < 4 {
        ts.size.y
    } else if an < 7 {
        ts.size.y / 2.0
    } else {
        0.0
    };
    a.x -= dx;
    b.x -= dx;
    a.y -= dy;
    b.y -= dy;
    Some((a, b))
}

pub fn draw_rect(out: &mut Overlay, pos: PointF, selected: bool, size: f32) {
    let s = size * out.unit;
    out.polygons.push(OverlayPolygon {
        points: vec![
            PointF::new(pos.x - s, pos.y - s),
            PointF::new(pos.x + s, pos.y - s),
            PointF::new(pos.x + s, pos.y + s),
            PointF::new(pos.x - s, pos.y + s),
        ],
        fill: if selected {
            out.handles.selected_fill
        } else {
            out.handles.fill
        },
        border: out.handles.border,
        more: Vec::new(),
        above: false,
    });
}

pub fn flatten_curve(control: &[PointF; 4], bspline: bool) -> Vec<PointF> {
    let mut table = Vec::new();
    let mut x = [0.0_f32; 4];
    let mut y = [0.0_f32; 4];
    for g in 0..4 {
        x[g] = control[g].x;
        y[g] = control[g].y;
    }
    let (a, b) = if bspline {
        (
            [
                ((x[0] + 4.0 * x[1] + x[2]) as f64 / 6.0) as f32,
                ((-3.0 * x[0] + 3.0 * x[2]) as f64 / 6.0) as f32,
                ((3.0 * x[0] - 6.0 * x[1] + 3.0 * x[2]) as f64 / 6.0) as f32,
                ((-x[0] + 3.0 * x[1] - 3.0 * x[2] + x[3]) as f64 / 6.0) as f32,
            ],
            [
                ((y[0] + 4.0 * y[1] + y[2]) as f64 / 6.0) as f32,
                ((-3.0 * y[0] + 3.0 * y[2]) as f64 / 6.0) as f32,
                ((3.0 * y[0] - 6.0 * y[1] + 3.0 * y[2]) as f64 / 6.0) as f32,
                ((-y[0] + 3.0 * y[1] - 3.0 * y[2] + y[3]) as f64 / 6.0) as f32,
            ],
        )
    } else {
        (
            [
                x[0],
                -3.0 * x[0] + 3.0 * x[1],
                3.0 * x[0] - 6.0 * x[1] + 3.0 * x[2],
                -x[0] + 3.0 * x[1] - 3.0 * x[2] + x[3],
            ],
            [
                y[0],
                -3.0 * y[0] + 3.0 * y[1],
                3.0 * y[0] - 6.0 * y[1] + 3.0 * y[2],
                -y[0] + 3.0 * y[1] - 3.0 * y[2] + y[3],
            ],
        )
    };
    let maxaccel1 = (2.0 * b[2]).abs() + (6.0 * b[3]).abs();
    let maxaccel2 = (2.0 * a[2]).abs() + (6.0 * a[3]).abs();
    let maxaccel = maxaccel1.max(maxaccel2);
    let mut h = if maxaccel > 4.0 {
        (4.0 / maxaccel).sqrt()
    } else {
        1.0
    };
    if h.is_nan() || h < 1.0 / 1024.0 {
        h = 1.0 / 1024.0;
    }
    let mut t = 0.0_f32;
    while f64::from(t) < 1.0 {
        let p_x = a[0] + t * (a[1] + t * (a[2] + t * a[3]));
        let p_y = b[0] + t * (b[1] + t * (b[2] + t * b[3]));
        table.push(PointF::new(p_x, p_y));
        t += h;
    }
    table.push(PointF::new(
        a[0] + a[1] + a[2] + a[3],
        b[0] + b[1] + b[2] + b[3],
    ));
    table
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawingTag {
    pub name: String,
    pub value: String,
    pub start: usize,
}

pub fn parse_drawing_tags(txt: &str, names: &[&str], plain_text: bool) -> Vec<DrawingTag> {
    let mut out = Vec::new();
    let units: Vec<u16> = txt.encode_utf16().collect();
    let len = units.len();
    if len == 0 {
        return out;
    }
    let mut pos = 0usize;
    let mut plain_start = 0usize;
    let mut has_drawing = false;
    let mut tags_block = false;
    let mid = |start: usize, count: usize| -> String {
        let end = start.saturating_add(count).min(len);
        if start >= end {
            String::new()
        } else {
            String::from_utf16_lossy(&units[start..end])
        }
    };
    let is_space = |c: char| c == ' ' || ('\t'..='\r').contains(&c);
    while pos < len {
        let ch = units[pos];
        if ch == b'}' as u16 {
            tags_block = false;
            plain_start = pos + 1;
        } else if ch == b'{' as u16 || pos >= len - 1 {
            tags_block = true;
            if pos >= len - 1 {
                pos += 1;
            }
            if (plain_text || has_drawing) && plain_start < pos {
                out.push(DrawingTag {
                    name: if has_drawing { "pvector" } else { "plain" }.to_owned(),
                    value: mid(plain_start, pos - plain_start),
                    start: plain_start,
                });
            }
        } else if tags_block && ch == b'\\' as u16 {
            pos += 1;
            let slash_pos = units[pos..]
                .iter()
                .position(|&c| c == b'\\' as u16)
                .map(|p| pos + p);
            let bracket_pos = units[pos..]
                .iter()
                .position(|&c| c == b'}' as u16)
                .map(|p| pos + p);
            let tag_end = match (slash_pos, bracket_pos) {
                (None, None) => len,
                (None, Some(b)) => b,
                (Some(s), None) => s,
                (Some(s), Some(b)) => s.min(b),
            };
            let mut tag = mid(pos, tag_end.saturating_sub(pos));
            if tag.ends_with(')') {
                tag.pop();
            }
            for &tag_name in names {
                if let Some(after_prefix) = tag.strip_prefix(tag_name)
                    && let Some(first) = after_prefix.chars().next()
                    && (first == '('
                        || first.is_ascii_digit()
                        || tag_name == "fn"
                        || first == '.'
                        || first == '-'
                        || first == '+')
                {
                    let mut start = pos + tag_name.encode_utf16().count();
                    let value = if tag_name == "p" {
                        let trimmed = after_prefix.trim_matches(is_space);
                        has_drawing = trimmed != "0";
                        trimmed.to_owned()
                    } else if first == '(' {
                        start += 1;
                        let after_open = &after_prefix[1..];
                        after_open.split(')').next().unwrap_or("").to_owned()
                    } else if tag_name != "fn" && to_double(after_prefix).is_none() {
                        after_prefix
                            .chars()
                            .take_while(|&c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+')
                            .collect()
                    } else {
                        after_prefix.to_owned()
                    };
                    out.push(DrawingTag {
                        name: tag_name.to_owned(),
                        value,
                        start,
                    });
                    pos = tag_end.saturating_sub(1);
                    break;
                }
            }
        }
        pos += 1;
    }
    out
}
