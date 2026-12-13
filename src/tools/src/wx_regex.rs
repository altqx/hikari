use hikari_seams::{
    CompiledRegex, RegexCompileError, RegexEngine, RegexFlags, RegexMatch, RegexMatchError,
    RegexSyntax,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WxFlavor {
    Advanced,
    Extended,
    Basic,
}

fn skip_bracket_expression(chars: &[char], mut it: usize) -> usize {
    let end = chars.len();
    it += 1;
    if it < end && chars[it] == '^' {
        it += 1;
    }
    if it < end && chars[it] == ']' {
        it += 1;
    }
    while it < end {
        let c = chars[it];
        if c == ']' {
            break;
        }
        if c == '[' {
            it += 1;
            if it == end {
                break;
            }
            let c2 = chars[it];
            if matches!(c2, ':' | '.' | '=') {
                it += 1;
                while it < end {
                    if chars[it] == c2 {
                        it += 1;
                        if it == end || chars[it] == ']' {
                            break;
                        }
                    }
                    it += 1;
                }
                if it == end {
                    break;
                }
            }
        }
        it += 1;
    }
    it
}

pub fn convert_from_basic(bre: &str) -> String {
    let chars: Vec<char> = bre.chars().collect();
    let mut ere = String::with_capacity(bre.len());
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SinceStart {
        NoneYet,
        OnlyCaret,
        Some,
    }
    #[derive(Clone, Copy)]
    enum BreAction {
        Append,
        Escape,
        Skip,
    }
    let mut prev_backslash = false;
    let mut prev_since = SinceStart::NoneYet;
    let mut it = 0;
    while it < chars.len() {
        let c = chars[it];
        let mut cur_backslash = false;
        let mut cur_since = SinceStart::Some;
        let mut action = BreAction::Append;
        if prev_backslash {
            action = BreAction::Escape;
            match c {
                '(' => {
                    cur_since = SinceStart::NoneYet;
                    action = BreAction::Append;
                }
                ')' | '{' | '}' => action = BreAction::Append,
                '<' | '>' => {
                    ere.push_str("[[:");
                    ere.push(c);
                    ere.push_str(":]]");
                    action = BreAction::Skip;
                }
                _ => {}
            }
        } else {
            match c {
                '\\' => {
                    cur_backslash = true;
                    action = BreAction::Skip;
                }
                '^' => {
                    if prev_since == SinceStart::NoneYet {
                        cur_since = SinceStart::OnlyCaret;
                    } else {
                        action = BreAction::Escape;
                    }
                }
                '*' => {
                    if matches!(prev_since, SinceStart::NoneYet | SinceStart::OnlyCaret) {
                        action = BreAction::Escape;
                    }
                }
                '$' => {
                    action = BreAction::Escape;
                    let next = it + 1;
                    if next == chars.len()
                        || (chars[next] == '\\' && next + 1 < chars.len() && chars[next + 1] == ')')
                    {
                        action = BreAction::Append;
                    }
                }
                '|' | '+' | '?' | '(' | ')' | '{' | '}' => action = BreAction::Escape,
                '[' => {
                    let start = it;
                    it = skip_bracket_expression(&chars, it);
                    for &ch in &chars[start..it] {
                        ere.push(ch);
                    }
                    if it == chars.len() {
                        return ere;
                    }
                    ere.push(chars[it]);
                    prev_backslash = cur_backslash;
                    prev_since = cur_since;
                    it += 1;
                    continue;
                }
                _ => {}
            }
        }
        match action {
            BreAction::Append => ere.push(c),
            BreAction::Escape => {
                ere.push('\\');
                ere.push(c);
            }
            BreAction::Skip => {}
        }
        prev_backslash = cur_backslash;
        prev_since = cur_since;
        it += 1;
    }
    if prev_backslash {
        ere.push('\\');
    }
    ere
}

fn convert_word_boundaries(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let mut chars = expr.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let Some(next) = chars.next() else {
                out.push('\\');
                break;
            };
            match next {
                'm' => out.push_str("[[:<:]]"),
                'M' => out.push_str("[[:>:]]"),
                'y' => out.push_str("\\b"),
                'Y' => out.push_str("\\B"),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn opts_to_str(i: bool, m: bool, s: bool, x: bool) -> String {
    let mut out = String::new();
    if i {
        out.push('i');
    }
    if m {
        out.push('m');
    }
    if s {
        out.push('s');
    }
    if x {
        out.push('x');
    }
    out
}

/// Converts a wxRegEx pattern into PCRE2 syntax and matching [`RegexFlags`].
pub fn convert_wx_pattern(pattern: &str, match_case: bool) -> (String, RegexFlags) {
    convert_wx_pattern_with_flags(pattern, WxFlavor::Advanced, !match_case, false)
}

/// Converts a wxRegEx pattern with explicit syntax flavor and option flags into PCRE2 syntax and [`RegexFlags`].
pub fn convert_wx_pattern_with_flags(
    pattern: &str,
    mut flavor: WxFlavor,
    ignore_case: bool,
    newline: bool,
) -> (String, RegexFlags) {
    let mut expr = pattern.to_owned();
    let mut literal = false;
    if let Some(rest) = expr.strip_prefix("***:") {
        flavor = WxFlavor::Advanced;
        expr = rest.to_owned();
    } else if let Some(rest) = expr.strip_prefix("***=") {
        flavor = WxFlavor::Extended;
        literal = true;
        expr = format!("\\Q{rest}");
    }
    if flavor == WxFlavor::Advanced && expr.starts_with("(?") {
        let bytes = expr.as_bytes();
        let mut opts_i = false;
        let mut opts_m = false;
        let mut opts_s = false;
        let mut opts_x = false;
        let mut neg_i = false;
        let mut neg_m = false;
        let mut neg_s = false;
        let mut neg_x = false;
        let mut extra = String::new();
        #[derive(Clone, Copy)]
        enum Syntax {
            None,
            Basic,
            Extended,
            Literal,
        }
        let mut syntax = Syntax::None;
        for (idx, &b) in bytes.iter().enumerate().skip(2) {
            if b == b')' {
                let mut opts_str = extra;
                opts_str.push_str(&opts_to_str(opts_i, opts_m, opts_s, opts_x));
                let neg_str = opts_to_str(neg_i, neg_m, neg_s, neg_x);
                if !neg_str.is_empty() {
                    opts_str.push('-');
                    opts_str.push_str(&neg_str);
                }
                let tail = &expr[idx + 1..];
                let rebuilt = if opts_str.is_empty() {
                    tail.to_owned()
                } else {
                    format!("(?{opts_str}){tail}")
                };
                let prefix_len = if opts_str.is_empty() {
                    0
                } else {
                    opts_str.len() + 3
                };
                match syntax {
                    Syntax::None => {
                        flavor = WxFlavor::Advanced;
                        expr = rebuilt;
                    }
                    Syntax::Basic => {
                        flavor = WxFlavor::Basic;
                        expr = rebuilt;
                    }
                    Syntax::Extended => {
                        flavor = WxFlavor::Extended;
                        expr = rebuilt;
                    }
                    Syntax::Literal => {
                        flavor = WxFlavor::Extended;
                        literal = true;
                        let mut with_q = String::with_capacity(rebuilt.len() + 2);
                        with_q.push_str(&rebuilt[..prefix_len]);
                        with_q.push_str("\\Q");
                        with_q.push_str(&rebuilt[prefix_len..]);
                        expr = with_q;
                    }
                }
                break;
            }
            if !b.is_ascii_lowercase() {
                break;
            }
            match b {
                b'b' => syntax = Syntax::Basic,
                b'e' => syntax = Syntax::Extended,
                b'q' => syntax = Syntax::Literal,
                b'm' | b'n' => {
                    neg_m = false;
                    opts_m = true;
                    neg_s = true;
                }
                b'p' => neg_s = true,
                b'w' => {
                    neg_m = false;
                    neg_s = false;
                    opts_m = true;
                    opts_s = true;
                }
                b'c' => neg_i = true,
                b't' => neg_x = true,
                b's' => {
                    neg_s = false;
                    opts_s = true;
                }
                b'i' => {
                    neg_i = false;
                    opts_i = true;
                }
                b'x' => {
                    neg_x = false;
                    opts_x = true;
                }
                other => extra.push(other as char),
            }
        }
    }
    if !literal {
        expr = match flavor {
            WxFlavor::Basic => convert_from_basic(&expr),
            WxFlavor::Advanced => convert_word_boundaries(&expr),
            WxFlavor::Extended => expr,
        };
    }
    let flags = RegexFlags {
        syntax: RegexSyntax::Pcre,
        case_insensitive: ignore_case,
        multiline: newline,
        dot_all: !newline,
        unicode: true,
    };
    (expr, flags)
}

pub fn compile_wx_regex(
    engine: &dyn RegexEngine,
    pattern: &str,
    match_case: bool,
) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
    let (converted, flags) = convert_wx_pattern(pattern, match_case);
    engine.compile(&converted, flags)
}

pub fn utf8_to_utf16_units(s: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(s.len());
    s[..clamped].encode_utf16().count()
}

pub fn utf16_units_to_utf8(s: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (byte_idx, ch) in s.char_indices() {
        if units >= utf16_offset {
            return byte_idx;
        }
        units += ch.len_utf16();
    }
    s.len()
}

fn expand_wx_replacement(
    subject: &str,
    matched: &RegexMatch,
    rep_chars: &[char],
    replacement: &str,
    may_have_backrefs: bool,
) -> String {
    if !may_have_backrefs {
        return replacement.to_owned();
    }
    let mut text_new = String::new();
    let mut p = 0;
    while p < rep_chars.len() {
        let mut group_idx: Option<usize> = None;
        if rep_chars[p] == '\\' {
            p += 1;
            if p < rep_chars.len() && rep_chars[p].is_ascii_digit() {
                let mut index = 0_usize;
                while p < rep_chars.len() && rep_chars[p].is_ascii_digit() {
                    index = index
                        .saturating_mul(10)
                        .saturating_add((rep_chars[p] as u32 - '0' as u32) as usize);
                    p += 1;
                }
                p -= 1;
                group_idx = Some(index);
            } else if p >= rep_chars.len() {
                text_new.push('\\');
                break;
            }
        } else if rep_chars[p] == '&' {
            group_idx = Some(0);
        }
        if let Some(index) = group_idx {
            let span = if index == 0 {
                Some(matched.range.clone())
            } else {
                matched.groups.get(index).cloned().flatten()
            };
            if let Some(span) = span
                && span.end <= subject.len()
            {
                text_new.push_str(&subject[span]);
            }
        } else {
            text_new.push(rep_chars[p]);
        }
        p += 1;
    }
    text_new
}

pub fn wx_regex_replace(
    regex: &dyn CompiledRegex,
    subject: &str,
    replacement: &str,
    max_matches: usize,
) -> (String, usize, Option<RegexMatchError>) {
    let mut result = String::with_capacity(subject.len() + subject.len() / 4);
    let may_have_backrefs = replacement.contains(['\\', '&']);
    let mut match_start = 0_usize;
    let mut count = 0_usize;
    let mut last_error = None;
    let rep_chars: Vec<char> = replacement.chars().collect();

    while (max_matches == 0 || count < max_matches) && match_start <= subject.len() {
        let m = match regex.find_at(subject, match_start) {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(err) => {
                last_error = Some(err);
                break;
            }
        };
        let expanded =
            expand_wx_replacement(subject, &m, &rep_chars, replacement, may_have_backrefs);

        result.push_str(&subject[match_start..m.range.start]);
        result.push_str(&expanded);
        count += 1;
        let len = m.range.end - m.range.start;
        match_start = m.range.end;
        if len == 0 {
            if match_start >= subject.len() {
                match_start = subject.len() + 1;
                break;
            }
            if let Some(ch) = subject[match_start..].chars().next() {
                result.push(ch);
                match_start += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    if match_start <= subject.len() {
        result.push_str(&subject[match_start..]);
    }
    (result, count, last_error)
}

/// Performs wxRegEx-style replacement by searching each remaining tail slice with `not_bol` set after the first match.
pub fn wx_regex_replace_slices<F>(
    subject: &str,
    replacement: &str,
    max_matches: usize,
    mut find_slice: F,
) -> (String, usize, Option<RegexMatchError>)
where
    F: FnMut(&str, bool) -> Result<Option<RegexMatch>, RegexMatchError>,
{
    let mut result = String::with_capacity(subject.len() + subject.len() / 4);
    let may_have_backrefs = replacement.contains(['\\', '&']);
    let mut match_start = 0_usize;
    let mut count = 0_usize;
    let mut last_error = None;
    let rep_chars: Vec<char> = replacement.chars().collect();

    while (max_matches == 0 || count < max_matches) && match_start <= subject.len() {
        let slice = &subject[match_start..];
        let m = match find_slice(slice, count > 0) {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(err) => {
                last_error = Some(err);
                break;
            }
        };
        let expanded = expand_wx_replacement(slice, &m, &rep_chars, replacement, may_have_backrefs);

        result.push_str(&slice[..m.range.start]);
        result.push_str(&expanded);
        count += 1;
        let len = m.range.end - m.range.start;
        match_start += m.range.end;
        if len == 0 {
            if match_start >= subject.len() {
                match_start = subject.len() + 1;
                break;
            }
            if let Some(ch) = subject[match_start..].chars().next() {
                result.push(ch);
                match_start += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    if match_start <= subject.len() {
        result.push_str(&subject[match_start..]);
    }
    (result, count, last_error)
}
