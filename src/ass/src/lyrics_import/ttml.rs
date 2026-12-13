use std::collections::BTreeMap;

use crate::text::{trim, valid_utf8};

use super::xml::{
    Namespace, XmlNode, XmlReader, attribute, attribute_line, code_point_name, is_xml_space,
    local_name,
};
use super::{
    ImportedLyrics, LATEST_LYRICS_TIME, LyricLine, LyricSheet, LyricWord, LyricsFormat,
    LyricsProblem, LyricsProblemKind, MAX_LYRICS_FILE_SIZE, line_at, literal_text, lyrics_budget,
    lyrics_document, spend,
};

const KEPT_SPACE: u8 = 1;

fn foreign(node: &XmlNode) -> bool {
    !node.is_text() && node.ns != Namespace::Ttml && node.ns != Namespace::None
}

fn is_ttml(node: &XmlNode, local: &str) -> bool {
    !node.is_text()
        && (node.ns == Namespace::Ttml || node.ns == Namespace::None)
        && local_name(&node.name) == local
}

fn ttml_time(text: &str) -> Option<i64> {
    let text = std::str::from_utf8(trim(text.as_bytes())).ok()?;
    let decimal = |s: &str| -> Option<f64> {
        if s.is_empty() {
            return None;
        }
        let mut dot = false;
        let mut whole_digit = false;
        let mut fraction_digit = false;
        let mut whole = 0.0_f64;
        let mut scale = 1.0_f64;
        let mut fraction = 0.0_f64;
        for b in s.bytes() {
            if b == b'.' && !dot {
                dot = true;
            } else if b.is_ascii_digit() {
                if dot {
                    fraction_digit = true;
                    scale /= 10.0;
                    fraction += f64::from(b - b'0') * scale;
                } else {
                    whole_digit = true;
                    whole = (whole * 10.0 + f64::from(b - b'0')).min(1e15);
                }
            } else {
                return None;
            }
        }
        (whole_digit && fraction_digit == dot).then_some(whole + fraction)
    };
    let ms = |seconds: f64| -> Option<i64> {
        if seconds * 1000.0 > LATEST_LYRICS_TIME as f64 {
            return None;
        }
        Some((seconds * 1000.0).round() as i64)
    };
    for (unit, factor) in [("ms", 0.001), ("h", 3600.0), ("m", 60.0), ("s", 1.0)] {
        if let Some(num) = text.strip_suffix(unit) {
            let n = decimal(num)?;
            return ms(n * factor);
        }
    }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut seconds = 0.0_f64;
    for (i, &part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        if !last && part.contains('.') {
            return None;
        }
        let n = decimal(part)?;
        if i > 0 && n >= 60.0 {
            return None;
        }
        seconds = seconds * 60.0 + n;
    }
    ms(seconds)
}

fn collapsed(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut space = false;
    for &c in text {
        if is_xml_space(c) {
            space = true;
            continue;
        }
        if space {
            out.push(b' ');
        }
        space = false;
        out.push(c);
    }
    if space {
        out.push(b' ');
    }
    out
}

fn preserves(node: &XmlNode, inherited: bool) -> bool {
    for (name, value) in &node.attributes {
        if name == "xml:space" {
            return match value.as_str() {
                "preserve" => true,
                "default" => false,
                _ => inherited,
            };
        }
    }
    inherited
}

fn blank(c: u8) -> bool {
    is_xml_space(c) || c == KEPT_SPACE
}

fn trim_blank_left(mut text: &[u8]) -> &[u8] {
    while let Some(&first) = text.first() {
        if !blank(first) {
            break;
        }
        text = &text[1..];
    }
    text
}

fn finished(text: &[u8], leading: bool, trailing: bool) -> Vec<u8> {
    let mut from = 0;
    let mut to = text.len();
    while leading && from < to && blank(text[from]) {
        from += 1;
    }
    while trailing && to > from && blank(text[to - 1]) {
        to -= 1;
    }
    let mut out = Vec::with_capacity(text.len());
    for (i, &b) in text.iter().enumerate() {
        let edge = i < from || i >= to;
        if b == KEPT_SPACE {
            if edge {
                out.extend_from_slice(b"\\h");
            } else {
                out.push(b' ');
            }
        } else if !edge {
            out.push(b);
        }
    }
    out
}

fn readable(text: &[u8]) -> Vec<u8> {
    let replaced: Vec<u8> = text
        .iter()
        .map(|&b| if b == KEPT_SPACE { b' ' } else { b })
        .collect();
    trim(&replaced).to_vec()
}

fn lyric_text(raw: &[u8], preserve: bool) -> Vec<u8> {
    if !preserve {
        return literal_text(&collapsed(raw));
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut from = 0;
    while from <= raw.len() {
        let (end, next) = line_at(raw, from);
        let piece: Vec<u8> = raw[from..end]
            .iter()
            .map(|&b| {
                if b == b' ' || b == b'\t' {
                    KEPT_SPACE
                } else {
                    b
                }
            })
            .collect();
        if from > 0 {
            out.extend_from_slice(b"\\N");
        }
        out.extend_from_slice(&literal_text(&piece));
        from = next;
    }
    out
}

fn append_text(to: &mut Vec<u8>, text: &[u8], preserve: bool) {
    for &c in text {
        if preserve || c != b' ' || to.last() != Some(&b' ') {
            to.push(c);
        }
    }
}

#[derive(Default)]
struct Words {
    words: Vec<LyricWord>,
    lines: Vec<usize>,
    ends: Vec<Option<i64>>,
    own: Vec<bool>,
    leading: Vec<u8>,
    plain: Vec<u8>,
    text_of: Option<usize>,
    timed_begin: Option<i64>,
    line_begin: Option<i64>,
}

struct Background<'a> {
    node: &'a XmlNode,
    preserve: bool,
    begin: Option<i64>,
    end: Option<i64>,
}

struct TtmlReader {
    sheet: LyricSheet,
    agents: BTreeMap<String, Vec<u8>>,
    over_at: Option<usize>,
}

impl TtmlReader {
    fn new(budget: usize) -> Self {
        Self {
            sheet: LyricSheet::new(LyricsFormat::Ttml, budget),
            agents: BTreeMap::new(),
            over_at: None,
        }
    }

    fn read(mut self, root: &XmlNode) -> Result<LyricSheet, LyricsProblem> {
        if !is_ttml(root, "tt") {
            return Err(LyricsProblem::new(
                LyricsProblemKind::NotTtml,
                root.line,
                format!("<{}>", root.name),
            ));
        }
        self.read_head(root)?;
        for child in &root.children {
            if is_ttml(child, "body") {
                self.paragraphs(child, Some(0), None, preserves(root, false))?;
            }
        }
        if self.sheet.lines.is_empty() {
            return Err(LyricsProblem::new(LyricsProblemKind::NoLyrics, 0, []));
        }
        Ok(self.sheet)
    }

    fn charge(&mut self, bytes: usize, line: usize) -> bool {
        self.sheet.spent = self.sheet.spent.saturating_add(bytes);
        if self.over_at.is_none() && self.sheet.spent > self.sheet.budget {
            self.over_at = Some(line);
        }
        self.over_at.is_none()
    }

    fn over_budget(&self) -> LyricsProblem {
        LyricsProblem::new(LyricsProblemKind::TooLarge, self.over_at.unwrap_or(0), [])
    }

    fn all_text(&mut self, node: &XmlNode) -> Vec<u8> {
        let mut out = Vec::new();
        for child in &node.children {
            if child.is_text() {
                if self.charge(child.text.len(), child.line) {
                    out.extend_from_slice(child.text.as_bytes());
                }
            } else if is_ttml(child, "br") {
                out.push(b' ');
            } else if !foreign(child) && attribute(child, "role", Namespace::TtmlMetadata).is_none()
            {
                let inner = self.all_text(child);
                if self.charge(inner.len(), child.line) {
                    out.extend_from_slice(&inner);
                }
            }
        }
        out
    }

    fn lyric(&mut self, text: &XmlNode, preserve: bool, copies: usize) -> Vec<u8> {
        let cost = (1 + copies).saturating_mul(4 * text.text.len() + 2);
        if !self.charge(cost, text.line) {
            return Vec::new();
        }
        lyric_text(text.text.as_bytes(), preserve)
    }

    fn span_text(&mut self, node: &XmlNode, preserve: bool) -> Vec<u8> {
        let preserve = preserves(node, preserve);
        let mut out = Vec::new();
        for child in &node.children {
            if child.is_text() {
                let piece = self.lyric(child, preserve, 1);
                append_text(&mut out, &piece, preserve);
            } else if is_ttml(child, "br") {
                out.extend_from_slice(b"\\N");
            } else if !foreign(child) && attribute(child, "role", Namespace::TtmlMetadata).is_none()
            {
                let inner = self.span_text(child, preserve);
                if self.charge(inner.len(), child.line) {
                    append_text(&mut out, &inner, preserves(child, preserve));
                }
            }
        }
        out
    }

    fn read_head(&mut self, root: &XmlNode) -> Result<(), LyricsProblem> {
        let mut music_name: Option<Vec<u8>> = None;
        for child in &root.children {
            if is_ttml(child, "head") {
                self.visit_head(child, &mut music_name);
            }
        }
        if self.over_at.is_some() {
            return Err(self.over_budget());
        }
        if self.sheet.title.is_none()
            && let Some(name) = music_name
        {
            self.sheet.title = Some(name);
        }
        Ok(())
    }

    fn text_of_head_node(&mut self, node: &XmlNode) -> Vec<u8> {
        let text = if self.over_at.is_some() {
            Vec::new()
        } else {
            self.all_text(node)
        };
        if self.charge(text.len() + 64, node.line) {
            text
        } else {
            Vec::new()
        }
    }

    fn visit_head(&mut self, node: &XmlNode, music_name: &mut Option<Vec<u8>>) {
        let metadata = |n: &XmlNode, local: &str| {
            matches!(
                n.ns,
                Namespace::TtmlMetadata | Namespace::Ttml | Namespace::None
            ) && local_name(&n.name) == local
        };
        let local = local_name(&node.name);
        if metadata(node, "title") && self.sheet.title.is_none() {
            let text = self.text_of_head_node(node);
            let title = collapsed(&text);
            let trimmed = trim(&title);
            if !trimmed.is_empty() {
                self.sheet.title = Some(trimmed.to_vec());
            }
        }
        if local == "meta"
            && attribute(node, "key", Namespace::None) == Some("musicName")
            && music_name.is_none()
            && self.over_at.is_none()
        {
            let value = attribute(node, "value", Namespace::None).unwrap_or("");
            if self.charge(value.len() + 64, node.line) {
                let title = collapsed(value.as_bytes());
                let trimmed = trim(&title);
                if !trimmed.is_empty() {
                    *music_name = Some(trimmed.to_vec());
                }
            }
        }
        if metadata(node, "agent") {
            let id = attribute(node, "id", Namespace::Xml);
            for child in &node.children {
                if let Some(agent_id) = id
                    && metadata(child, "name")
                {
                    let text = self.text_of_head_node(child);
                    let name = collapsed(&text);
                    self.agents
                        .insert(agent_id.to_string(), trim(&name).to_vec());
                }
            }
        }
        if foreign(node) {
            return;
        }
        for child in &node.children {
            if !child.is_text() && !is_ttml(child, "body") {
                self.visit_head(child, music_name);
            }
        }
    }

    fn time_attr(node: &XmlNode, which: &str) -> Result<Option<i64>, LyricsProblem> {
        let Some(value) = attribute(node, which, Namespace::None) else {
            return Ok(None);
        };
        ttml_time(value).map(Some).ok_or_else(|| {
            LyricsProblem::new(
                LyricsProblemKind::UnreadableTime,
                attribute_line(node, which, Namespace::None),
                value.as_bytes(),
            )
        })
    }

    fn times(
        node: &XmlNode,
        inherited_begin: Option<i64>,
    ) -> Result<(Option<i64>, Option<i64>), LyricsProblem> {
        let begin = Self::time_attr(node, "begin")?;
        let mut end = Self::time_attr(node, "end")?;
        let dur = Self::time_attr(node, "dur")?;
        if let Some(from) = begin.or(inherited_begin)
            && let Some(d) = dur
        {
            let by_dur = from.saturating_add(d);
            if by_dur > LATEST_LYRICS_TIME && end.is_none() {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::UnreadableTime,
                    attribute_line(node, "dur", Namespace::None),
                    attribute(node, "dur", Namespace::None)
                        .unwrap_or("")
                        .as_bytes(),
                ));
            }
            end = Some(end.map_or(by_dur, |e| e.min(by_dur)));
        }
        if let (Some(b), Some(e)) = (begin, end)
            && e < b
        {
            let which = if attribute(node, "end", Namespace::None).is_some() {
                "end"
            } else {
                "dur"
            };
            return Err(LyricsProblem::new(
                LyricsProblemKind::EndBeforeBegin,
                attribute_line(node, which, Namespace::None),
                attribute(node, which, Namespace::None)
                    .unwrap_or("")
                    .as_bytes(),
            ));
        }
        Ok((begin, end))
    }

    fn end_within(own: Option<i64>, inherited: Option<i64>) -> Option<i64> {
        match (own, inherited) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    fn within(
        node: &XmlNode,
        own: (Option<i64>, Option<i64>),
        begin: Option<i64>,
        end: Option<i64>,
    ) -> Result<(Option<i64>, Option<i64>), LyricsProblem> {
        let from = match (own.0, begin) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let to = Self::end_within(own.1, end);
        if let (Some(f), Some(t)) = (from, to)
            && t < f
        {
            let which = if own.0 == Some(f) {
                "begin"
            } else if attribute(node, "end", Namespace::None).is_some() {
                "end"
            } else {
                "dur"
            };
            return Err(LyricsProblem::new(
                LyricsProblemKind::OutsideParent,
                attribute_line(node, which, Namespace::None),
                attribute(node, which, Namespace::None)
                    .unwrap_or("")
                    .as_bytes(),
            ));
        }
        Ok((from, to))
    }

    fn timed(node: &XmlNode) -> bool {
        attribute(node, "begin", Namespace::None).is_some()
            || attribute(node, "end", Namespace::None).is_some()
            || attribute(node, "dur", Namespace::None).is_some()
    }

    fn has_timed_span(node: &XmlNode) -> bool {
        for child in &node.children {
            if !child.is_text()
                && !foreign(child)
                && attribute(child, "role", Namespace::TtmlMetadata).is_none()
                && (Self::timed(child) || Self::has_timed_span(child))
            {
                return true;
            }
        }
        false
    }

    fn backgrounds_in<'a>(
        node: &'a XmlNode,
        backgrounds: &mut Vec<Background<'a>>,
        preserve: bool,
        begin: Option<i64>,
        end: Option<i64>,
    ) {
        for child in &node.children {
            if child.is_text() || foreign(child) {
                continue;
            }
            let role = attribute(child, "role", Namespace::TtmlMetadata);
            if role == Some("x-bg") {
                backgrounds.push(Background {
                    node: child,
                    preserve,
                    begin,
                    end,
                });
            } else if role.is_none() {
                Self::backgrounds_in(child, backgrounds, preserves(child, preserve), begin, end);
            }
        }
    }

    fn add_text(into: &mut Words, text: &[u8], preserve: bool) {
        append_text(&mut into.plain, text, preserve);
        if let Some(last) = into.words.last_mut() {
            append_text(&mut last.text, text, preserve);
        } else {
            append_text(&mut into.leading, text, preserve);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect<'a>(
        &mut self,
        node: &'a XmlNode,
        into: &mut Words,
        backgrounds: &mut Vec<Background<'a>>,
        preserve: bool,
        span_id: Option<usize>,
        span_begin: Option<i64>,
        span_end: Option<i64>,
    ) -> Result<(), LyricsProblem> {
        for child in &node.children {
            if foreign(child) {
                continue;
            }
            if child.is_text() {
                let text = self.lyric(child, preserve, 2);
                if self.over_at.is_some() {
                    return Err(self.over_budget());
                }
                let lyric = trim_blank_left(&text);
                if span_begin.is_none()
                    || lyric.is_empty()
                    || (into.text_of == span_id && !into.words.is_empty())
                {
                    Self::add_text(into, &text, preserve);
                    continue;
                }
                if lyric.len() < text.len() {
                    Self::add_text(into, &text[..text.len() - lyric.len()], false);
                }
                let Some(mut begin) = span_begin else {
                    Self::add_text(into, &text, preserve);
                    continue;
                };
                if let Some(last) = into.words.last() {
                    let prev_end = into.ends.last().copied().flatten().unwrap_or(last.begin);
                    begin = begin.max(prev_end);
                }
                append_text(&mut into.plain, lyric, preserve);
                into.words.push(LyricWord {
                    begin,
                    end: 0,
                    text: lyric.to_vec(),
                });
                into.ends.push(span_end);
                into.lines.push(child.line);
                into.own.push(true);
                into.text_of = span_id;
                continue;
            }
            let role = attribute(child, "role", Namespace::TtmlMetadata);
            if role == Some("x-bg") {
                backgrounds.push(Background {
                    node: child,
                    preserve,
                    begin: span_begin,
                    end: span_end,
                });
                continue;
            }
            if role.is_some() {
                continue;
            }
            if is_ttml(child, "br") {
                Self::add_text(into, b"\\N", preserve);
                continue;
            }
            let inherited_begin = span_begin.or(into.line_begin);
            if is_ttml(child, "span")
                && (attribute(child, "begin", Namespace::None).is_some()
                    || (Self::timed(child) && inherited_begin.is_some()))
                && !Self::has_timed_span(child)
            {
                let own = Self::times(child, inherited_begin)?;
                let t = Self::within(child, own, inherited_begin, span_end)?;
                let Some(mut begin) = t.0 else {
                    continue;
                };
                if own.0.is_none()
                    && let Some(last) = into.words.last()
                {
                    let prev_end = into.ends.last().copied().flatten().unwrap_or(last.begin);
                    begin = begin.max(prev_end);
                }
                let kept = preserves(child, preserve);
                let text = self.span_text(child, preserve);
                if !self.charge(2 * text.len(), child.line) {
                    return Err(self.over_budget());
                }
                let word = trim_blank_left(&text);
                if word.len() < text.len() {
                    Self::add_text(into, &text[..text.len() - word.len()], false);
                }
                Self::backgrounds_in(child, backgrounds, kept, Some(begin), t.1);
                if word.is_empty() {
                    continue;
                }
                if own.0.is_some()
                    && let Some(prev_begin) = into.timed_begin
                    && begin < prev_begin
                {
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::TimeGoesBack,
                        attribute_line(child, "begin", Namespace::None),
                        attribute(child, "begin", Namespace::None)
                            .unwrap_or("")
                            .as_bytes(),
                    ));
                }
                append_text(&mut into.plain, word, kept);
                into.words.push(LyricWord {
                    begin,
                    end: 0,
                    text: word.to_vec(),
                });
                into.ends.push(t.1);
                into.lines.push(child.line);
                into.own.push(false);
                into.timed_begin = Some(begin);
                into.text_of = None;
                continue;
            }
            let mut inner_span = span_id;
            let mut inner_begin = span_begin;
            let mut inner_end = span_end;
            if Self::timed(child) {
                let own = Self::times(child, inherited_begin)?;
                let t = Self::within(child, own, inherited_begin, span_end)?;
                if t.0.is_some() {
                    inner_span = Some(child.id);
                    inner_begin = t.0;
                }
                inner_end = t.1;
            }
            self.collect(
                child,
                into,
                backgrounds,
                preserves(child, preserve),
                inner_span,
                inner_begin,
                inner_end,
            )?;
        }
        Ok(())
    }

    fn join_untimed(words: &mut Words, end: Option<i64>) {
        let mut n = words.words.len();
        if n > 1 && words.own[n - 1] {
            let last_end = words.ends[n - 1].or(end);
            if last_end.is_none_or(|e| e <= words.words[n - 1].begin) {
                let tail = std::mem::take(&mut words.words[n - 1].text);
                words.words[n - 2].text.extend_from_slice(&tail);
                n -= 1;
            }
        }
        let mut joins = vec![false; n];
        let mut next = n;
        for i in (0..n).rev() {
            if next < n && words.own[i] && words.words[i].begin >= words.words[next].begin {
                joins[i] = true;
            } else {
                next = i;
            }
        }
        let mut kept = 0;
        let mut before: Vec<u8> = Vec::new();
        for i in 0..n {
            if joins[i] {
                before.extend_from_slice(&words.words[i].text);
                continue;
            }
            if !before.is_empty() {
                let mut combined = std::mem::take(&mut before);
                combined.extend_from_slice(&words.words[i].text);
                words.words[i].text = combined;
            }
            if kept != i {
                words.words.swap(kept, i);
                words.ends[kept] = words.ends[i];
                words.lines[kept] = words.lines[i];
                words.own[kept] = words.own[i];
            }
            kept += 1;
        }
        words.words.truncate(kept);
        words.ends.truncate(kept);
        words.lines.truncate(kept);
        words.own.truncate(kept);
    }

    fn line(
        &mut self,
        node: &XmlNode,
        begin: Option<i64>,
        end: Option<i64>,
        actor: Vec<u8>,
        inherited: bool,
        background: bool,
    ) -> Result<(), LyricsProblem> {
        let own = Self::times(node, begin)?;
        let t = if background {
            Self::within(
                node,
                own,
                if own.0.is_some() { None } else { begin },
                if own.1.is_some() { None } else { end },
            )?
        } else {
            Self::within(node, own, begin, end)?
        };
        let begin = t.0;
        let end = t.1;
        let mut words = Words {
            line_begin: begin,
            ..Words::default()
        };
        let mut backgrounds = Vec::new();
        let preserve = preserves(node, inherited);
        let spans = begin.is_some() && Self::has_timed_span(node);
        self.collect(
            node,
            &mut words,
            &mut backgrounds,
            preserve,
            spans.then_some(node.id),
            if spans { begin } else { None },
            end,
        )?;
        Self::join_untimed(&mut words, end);

        let mut out = LyricLine {
            actor: actor.clone(),
            ..LyricLine::default()
        };
        if words.words.is_empty() {
            let has_text = !words.plain.iter().all(|&b| blank(b));
            out.text = finished(&words.plain, true, true);
            if has_text {
                let (Some(b), Some(e)) = (begin, end) else {
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::MissingTime,
                        node.line,
                        readable(&words.plain),
                    ));
                };
                out.start = b;
                out.end = e;
                self.add_line(out, node.line)?;
            }
        } else {
            let count = words.words.len();
            for i in 0..count {
                let last = i + 1 == count;
                let word_end = words.ends[i].or(if last {
                    end
                } else {
                    Some(words.words[i + 1].begin)
                });
                let Some(we) = word_end else {
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::MissingTime,
                        words.lines[i],
                        words.words[i].text.clone(),
                    ));
                };
                if we < words.words[i].begin {
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::MissingTime,
                        words.lines[i],
                        words.words[i].text.clone(),
                    ));
                }
                words.words[i].end = we;
            }
            if !words.leading.is_empty() {
                let mut combined = words.leading;
                combined.extend_from_slice(&words.words[0].text);
                words.words[0].text = combined;
            }
            for (i, word) in words.words.iter_mut().enumerate() {
                word.text = finished(&word.text, i == 0, i + 1 == count);
            }
            let first_begin = words.words[0].begin;
            let last_end = words.words.last().map_or(first_begin, |word| word.end);
            out.start = match (own.0, begin) {
                (Some(_), Some(b)) => b.min(first_begin),
                _ => first_begin,
            };
            out.end = match (own.1, end) {
                (Some(_), Some(e)) => e.max(last_end),
                _ => last_end,
            };
            out.words = words.words;
            self.add_line(out, node.line)?;
        }

        for bg in backgrounds {
            let bg_actor = self.actor_of(bg.node, &actor);
            self.line(
                bg.node,
                bg.begin.or(begin),
                bg.end.or(end),
                bg_actor,
                bg.preserve,
                true,
            )?;
        }
        Ok(())
    }

    fn actor_of(&self, node: &XmlNode, inherited: &[u8]) -> Vec<u8> {
        let Some(agent) = attribute(node, "agent", Namespace::TtmlMetadata) else {
            return inherited.to_vec();
        };
        self.agents
            .get(agent)
            .filter(|name| !name.is_empty())
            .cloned()
            .unwrap_or_else(|| agent.as_bytes().to_vec())
    }

    fn add_line(&mut self, line: LyricLine, at: usize) -> Result<(), LyricsProblem> {
        let word_bytes: usize = line.words.iter().map(|w| w.text.len()).sum();
        if !spend(
            &mut self.sheet,
            line.text.len() + word_bytes,
            line.actor.len(),
            line.words.len(),
        ) {
            return Err(LyricsProblem::new(LyricsProblemKind::TooLarge, at, []));
        }
        self.sheet.lines.push(line);
        Ok(())
    }

    fn paragraphs(
        &mut self,
        node: &XmlNode,
        begin: Option<i64>,
        end: Option<i64>,
        inherited: bool,
    ) -> Result<(), LyricsProblem> {
        let preserve = preserves(node, inherited);
        let own = Self::times(node, begin)?;
        let t = Self::within(node, own, begin, end)?;
        let begin = t.0;
        let end = t.1;
        for child in &node.children {
            if child.is_text() {
                continue;
            }
            if is_ttml(child, "p") {
                let actor = self.actor_of(child, b"");
                self.line(child, begin, end, actor, preserve, false)?;
            } else if foreign(child) {
                continue;
            } else {
                self.paragraphs(child, begin, end, preserve)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn read_ttml(bytes: &[u8]) -> Result<ImportedLyrics, LyricsProblem> {
    if bytes.len() > MAX_LYRICS_FILE_SIZE {
        return Err(LyricsProblem::new(LyricsProblemKind::TooLarge, 0, []));
    }
    let mut line = 1usize;
    let mut from = 0usize;
    while from <= bytes.len() {
        let (newline, next) = line_at(bytes, from);
        if !valid_utf8(&bytes[from..newline]) {
            return Err(LyricsProblem::new(LyricsProblemKind::NotUtf8, line, []));
        }
        let mut i = from;
        while i < newline {
            let b = bytes[i];
            if b < 0x20 && b != 0x9 && b != 0xD {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::NotWellFormed,
                    line,
                    code_point_name(u32::from(b)),
                ));
            }
            if b == 0xEF && i + 2 < newline && bytes[i + 1] == 0xBF && (bytes[i + 2] & 0xFE) == 0xBE
            {
                let cp = if bytes[i + 2] == 0xBE { 0xFFFE } else { 0xFFFF };
                return Err(LyricsProblem::new(
                    LyricsProblemKind::NotWellFormed,
                    line,
                    code_point_name(cp),
                ));
            }
            i += 1;
        }
        from = next;
        line += 1;
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| LyricsProblem::new(LyricsProblemKind::NotUtf8, 1, []))?;
    let root = XmlReader::new(text).document()?;
    let mut sheet = TtmlReader::new(lyrics_budget(bytes.len())).read(&root)?;
    sheet.format = LyricsFormat::Ttml;
    Ok(lyrics_document(sheet))
}
