use crate::id::HssId;
use crate::import::parse_k_tag_at;
use crate::model::{
    BlockMeta, KanjiGroup, KaraokeBlock, KaraokeHighlight, KaraokeSyllable, KaraokeTag,
};
use hikari_subtitle::DocumentTime;

/// `\k` durations are whole centiseconds, so their sum can miss the block's by this much.
const ROUNDING_CS: u64 = 1;
const READING_MARKS: [char; 2] = ['|', '｜'];
const HIGHLIGHT_MARKS: [char; 2] = ['#', '＃'];

/// Whether `text` has readings, highlights or inline-fx, which don't render.
pub fn has_karaoke_marks(text: &str) -> bool {
    text.contains([READING_MARKS, HIGHLIGHT_MARKS].as_flattened()) || text.contains("\\-")
}

/// Whether an `.ass` Line with this karaoke text shows readings or `#` marks, which a block doesn't draw.
pub fn draws_karaoke_marks(text: &str) -> bool {
    let mut pieces = read_karaoke_text(text).pieces.into_iter();
    pieces.any(|piece| split_reading(&piece.text).1.is_some() || is_highlight(&piece.text))
}

impl KaraokeSyllable {
    pub fn new(offset_cs: u64, text: impl Into<String>) -> Self {
        Self {
            offset_cs,
            text: text.into(),
            highlights: Vec::new(),
            fx: None,
            word_break_after: false,
            extra_fields: Vec::new(),
            leading_comments: Vec::new(),
            word_break_comments: Vec::new(),
        }
    }

    /// The text without its reading.
    pub fn base(&self) -> &str {
        split_reading(&self.text).0
    }

    pub fn reading(&self) -> Option<&str> {
        split_reading(&self.text).1
    }

    pub fn set_reading(&mut self, reading: Option<&str>) {
        let base = self.base().to_owned();
        self.text = match reading {
            Some(reading) => format!("{base}|{reading}"),
            None => base,
        };
    }
}

pub(crate) const fn duration_cs(start: DocumentTime, end: DocumentTime) -> u64 {
    let duration = end.microseconds() - start.microseconds();
    if duration > 0 {
        duration as u64 / 10_000
    } else {
        0
    }
}

impl KaraokeBlock {
    pub const fn duration_cs(&self) -> u64 {
        duration_cs(self.start, self.end)
    }

    /// The Aegisub karaoke text of the main line, with `\k` tags, `#` highlights and `\-` inline-fx.
    pub fn source_text(&self) -> String {
        self.source_text_and_starts().0
    }

    /// The source text, with where the text of each syllable starts in it, in bytes.
    pub fn source_text_and_starts(&self) -> (String, Vec<usize>) {
        let mut out = String::new();
        let mut starts = Vec::with_capacity(self.syllables.len());
        self.push_lead_in(&mut out);
        for (i, syllable) in self.syllables.iter().enumerate() {
            let end = self.offset_after(i).max(syllable.offset_cs);
            let sung = syllable.highlights.first();
            let sung = sung.map_or(end, |first| first.offset_cs.max(syllable.offset_cs));
            self.push_tag(&mut out, sung - syllable.offset_cs, syllable.fx.as_deref());
            starts.push(out.len());
            let (base, reading) = split_reading(&syllable.text);
            out.push_str(base);
            if syllable.word_break_after {
                out.push(' ');
            }
            push_reading(&mut out, reading);
            for (h, highlight) in syllable.highlights.iter().enumerate() {
                let next = syllable.highlights.get(h + 1).map_or(end, |n| n.offset_cs);
                self.push_tag(&mut out, next.saturating_sub(highlight.offset_cs), None);
                out.push('#');
                push_reading(&mut out, highlight.reading.as_deref());
            }
        }
        (out, starts)
    }

    /// [`Self::source_text`] without the pause after the last syllable, which no template takes for a syllable.
    pub fn sung_text(&self) -> String {
        let mut text = self.source_text();
        let is_pause = |last: &KaraokeSyllable| {
            last.text.is_empty() && last.fx.is_none() && last.highlights.is_empty()
        };
        if self.syllables.len() > 1
            && self.syllables.last().is_some_and(is_pause)
            && let Some(tag) = text.rfind('{')
        {
            text.truncate(tag);
        }
        text
    }

    /// The kanji line's karaoke text, with one `\k` tag for each group. A group over no syllables has no tag.
    pub fn kanji_source_text(&self) -> String {
        let mut out = String::new();
        for (duration, text) in self.timed_kanji() {
            if let Some(duration) = duration {
                self.push_tag(&mut out, duration, None);
            }
            out.push_str(text);
        }
        out
    }

    /// For each `\k` tag of [`Self::kanji_source_text`], how many `\k` tags of [`Self::source_text`] it spans.
    pub fn kanji_tag_spans(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.kanji.len() + 1);
        let timed = || self.kanji.iter().filter(|group| group.syllable_count > 0);
        if self.boundary_cs(0) > 0 && !self.syllables.is_empty() && timed().next().is_some() {
            out.push(1);
        }
        let mut syllables = self.syllables.iter();
        out.extend(timed().map(|group| {
            let spanned = syllables.by_ref().take(group.syllable_count as usize);
            spanned
                .map(|syllable| 1 + syllable.highlights.len())
                .sum::<usize>()
        }));
        out
    }

    /// The main line's text as it renders: without readings and inline-fx, highlights in their syllable.
    pub fn rendered_text(&self) -> String {
        let mut out = String::new();
        self.push_lead_in(&mut out);
        for (i, syllable) in self.syllables.iter().enumerate() {
            let duration = self.offset_after(i).saturating_sub(syllable.offset_cs);
            self.push_tag(&mut out, duration, None);
            out.push_str(syllable.base());
            if syllable.word_break_after {
                out.push(' ');
            }
        }
        out
    }

    /// The kanji line's text as it renders, like [`Self::rendered_text`].
    pub fn rendered_kanji_text(&self) -> String {
        let mut groups: Vec<(Option<u64>, &str)> = Vec::new();
        for (duration, text) in self.timed_kanji() {
            let base = split_reading(text).0;
            match (duration, groups.last_mut()) {
                (Some(more), Some((Some(total), _))) if is_highlight(text) => *total += more,
                _ => groups.push((duration, base)),
            }
        }
        let mut out = String::new();
        for (duration, base) in groups {
            if let Some(duration) = duration {
                self.push_tag(&mut out, duration, None);
            }
            out.push_str(base);
        }
        out
    }

    /// Reads [`source_text`](Self::source_text) or any other karaoke text back into the syllables. The block has one
    /// tag kind: text that mixes them keeps the present one. The kanji groups stay with their syllables.
    pub fn set_source_text(&mut self, text: &str) {
        let read = read_karaoke_text(text);
        if !read.tags.is_empty() && !read.tags.contains(&self.tag) {
            self.tag = read.tags[0];
        }
        self.set_syllables(syllables_of(read.pieces, self.duration_cs()));
    }

    /// Puts `syllables` in, and keeps the comments, extra fields and kanji groups of those that stay.
    pub fn set_syllables(&mut self, mut syllables: Vec<KaraokeSyllable>) {
        let places = Places::between(&self.syllables, &syllables);
        for (i, old) in self.syllables.iter_mut().enumerate() {
            let Some(new) = places.same(i).and_then(|at| syllables.get_mut(at)) else {
                continue;
            };
            new.leading_comments = std::mem::take(&mut old.leading_comments);
            new.extra_fields = std::mem::take(&mut old.extra_fields);
            if new.word_break_after {
                new.word_break_comments = std::mem::take(&mut old.word_break_comments);
            }
        }
        let mut old_end = 0;
        let mut new_end = 0;
        for group in &mut self.kanji {
            old_end += group.syllable_count as usize;
            let end = places
                .boundary(old_end, &self.syllables, &syllables)
                .max(new_end);
            if group.syllable_count > 0 {
                group.syllable_count = (end - new_end) as u32;
                new_end = end;
            }
        }
        self.syllables = syllables;
    }

    /// Reads [`kanji_source_text`](Self::kanji_source_text) or the kanji timer's text into groups. Text without karaoke
    /// tags keeps the groups when it is theirs, else it is one group over no syllables.
    pub fn set_kanji_source_text(&mut self, text: &str) {
        let read = read_karaoke_text(text);
        let plain = read.pieces.iter().all(|piece| piece.duration.is_none());
        if plain {
            let kept: String = self.kanji.iter().map(|group| group.text.as_str()).collect();
            if kept != text {
                self.kanji = vec![KanjiGroup {
                    syllable_count: 0,
                    text: text.to_owned(),
                }];
            }
            return;
        }
        let mut groups = Vec::with_capacity(read.pieces.len());
        let mut at = 0u64;
        let mut syllable = 0usize;
        for (i, piece) in read.pieces.into_iter().enumerate() {
            let duration = piece.duration.unwrap_or(0);
            at = at.saturating_add(duration);
            let is_lead_in = self.syllables.first().is_some_and(|s| s.offset_cs == at);
            if i == 0 && piece.text.is_empty() && at > 0 && is_lead_in {
                continue;
            }
            let end = match piece.duration {
                Some(_) => self.syllable_ending_at(at, syllable),
                None => syllable,
            };
            groups.push(KanjiGroup {
                syllable_count: (end - syllable) as u32,
                text: piece.text,
            });
            syllable = end;
        }
        self.kanji = groups;
    }

    /// A Line with `\k` tags as a block; the Line's other fields are the caller's to set.
    pub fn from_source_text(id: HssId, start: DocumentTime, end: DocumentTime, text: &str) -> Self {
        let (tag, syllables) = karaoke_of_text(text, duration_cs(start, end));
        Self {
            id,
            start,
            end,
            style: String::new(),
            layer: 0,
            actor: String::new(),
            effect: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            group: None,
            comment: false,
            tag,
            syllables,
            kanji_style: None,
            kanji: Vec::new(),
            kanji_skip: false,
            translation_style: None,
            translation: None,
            meta: BlockMeta::edited_default(),
        }
    }

    /// Sets the inline-fx of the syllables `first..=last`; the ones after them keep theirs.
    pub fn set_inline_fx(&mut self, first: usize, last: usize, name: Option<&str>) {
        let last = last.min(self.syllables.len().saturating_sub(1));
        if first > last || self.syllables.is_empty() {
            return;
        }
        let running = |syllables: &[KaraokeSyllable]| -> String {
            let set = syllables.iter().rev().find_map(|s| s.fx.clone());
            set.unwrap_or_default()
        };
        let before = running(&self.syllables[..first]);
        let after = running(&self.syllables[..=last]);
        let wanted = name.unwrap_or_default();
        for syllable in &mut self.syllables[first..=last] {
            syllable.fx = None;
        }
        if wanted != before {
            self.syllables[first].fx = Some(wanted.to_owned());
        }
        if let Some(next) = self.syllables.get_mut(last + 1)
            && next.fx.is_none()
            && wanted != after
        {
            next.fx = Some(after);
        }
    }

    /// The inline-fx that runs at `syllable`.
    pub fn inline_fx_at(&self, syllable: usize) -> Option<&str> {
        let until = self.syllables.get(..=syllable)?;
        let set = until.iter().rev().find_map(|s| s.fx.as_deref());
        set.filter(|name| !name.is_empty())
    }

    fn offset_after(&self, syllable: usize) -> u64 {
        let next = self.syllables.get(syllable + 1);
        next.map_or_else(|| self.duration_cs(), |next| next.offset_cs)
    }

    fn push_lead_in(&self, out: &mut String) {
        if let Some(first) = self.syllables.first()
            && first.offset_cs > 0
        {
            self.push_tag(out, first.offset_cs, None);
        }
    }

    fn push_tag(&self, out: &mut String, duration_cs: u64, fx: Option<&str>) {
        let tag = self.tag.as_str();
        out.push_str(&format!("{{\\{tag}{duration_cs}"));
        if let Some(fx) = fx {
            out.push_str("\\-");
            out.push_str(fx);
        }
        out.push('}');
    }

    /// Where the syllable `index` starts, or the end of the block after the last one.
    fn boundary_cs(&self, index: usize) -> u64 {
        let start = self.syllables.get(index).map(|s| s.offset_cs);
        start.unwrap_or_else(|| self.duration_cs())
    }

    fn timed_kanji(&self) -> Vec<(Option<u64>, &str)> {
        let mut out = Vec::with_capacity(self.kanji.len() + 1);
        let is_timed = self.kanji.iter().any(|group| group.syllable_count > 0);
        if is_timed && self.boundary_cs(0) > 0 && !self.syllables.is_empty() {
            out.push((Some(self.boundary_cs(0)), ""));
        }
        let mut syllable = 0usize;
        for group in &self.kanji {
            let end = (syllable + group.syllable_count as usize).min(self.syllables.len());
            let duration = self
                .boundary_cs(end)
                .saturating_sub(self.boundary_cs(syllable));
            let is_timed = group.syllable_count > 0;
            out.push((is_timed.then_some(duration), group.text.as_str()));
            syllable = end;
        }
        out
    }

    /// How many syllables have ended at `at_cs`, more than `after` when there are more.
    fn syllable_ending_at(&self, at_cs: u64, after: usize) -> usize {
        let count = self.syllables.len();
        (after + 1..=count)
            .min_by_key(|&end| self.boundary_cs(end).abs_diff(at_cs))
            .unwrap_or(count)
    }
}

/// How the syllables of an edited block follow from the ones before: those at both ends that stayed the same.
struct Places {
    before: usize,
    after: usize,
    old: usize,
    new: usize,
}

impl Places {
    fn between(old: &[KaraokeSyllable], new: &[KaraokeSyllable]) -> Self {
        let same = |(a, b): &(&KaraokeSyllable, &KaraokeSyllable)| a.text == b.text;
        let before = old.iter().zip(new).take_while(same).count();
        let ends = old[before..].iter().rev().zip(new[before..].iter().rev());
        Self {
            before,
            after: ends.take_while(same).count(),
            old: old.len(),
            new: new.len(),
        }
    }

    fn same(&self, old: usize) -> Option<usize> {
        if self.old == self.new || old < self.before {
            Some(old)
        } else if old >= self.old - self.after {
            Some(self.new - (self.old - old))
        } else {
            None
        }
    }

    fn boundary(&self, end: usize, old: &[KaraokeSyllable], new: &[KaraokeSyllable]) -> usize {
        let end = end.min(self.old);
        if self.old == self.new || end <= self.before {
            return end;
        }
        if end >= self.old - self.after {
            return self.new - (self.old - end);
        }
        let at = old[end].offset_cs;
        (self.before..=self.new - self.after)
            .min_by_key(|&i| new.get(i).map_or(u64::MAX, |s| s.offset_cs.abs_diff(at)))
            .unwrap_or(self.before)
    }
}

fn push_reading(out: &mut String, reading: Option<&str>) {
    if let Some(reading) = reading {
        out.push('|');
        out.push_str(reading);
    }
}

/// The first of `marks` outside an override block.
fn find_outside_blocks(text: &str, marks: [char; 2]) -> Option<(usize, char)> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == '{' && text[at..].contains('}') {
            chars.by_ref().find(|&(_, c)| c == '}');
        } else if marks.contains(&c) {
            return Some((at, c));
        }
    }
    None
}

fn split_reading(text: &str) -> (&str, Option<&str>) {
    match find_outside_blocks(text, READING_MARKS) {
        Some((at, mark)) => (&text[..at], Some(&text[at + mark.len_utf8()..])),
        None => (text, None),
    }
}

fn is_highlight(text: &str) -> bool {
    text.strip_prefix(HIGHLIGHT_MARKS)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(READING_MARKS))
}

fn has_visible_text(text: &str) -> bool {
    let mut rest = text;
    while let Some(after) = rest.strip_prefix('{') {
        match after.split_once('}') {
            Some((_, after)) => rest = after,
            None => return true,
        }
    }
    !rest.is_empty()
}

/// The text under one `\k` tag, or before the first one.
#[derive(Debug, Default)]
pub(crate) struct Piece {
    pub duration: Option<u64>,
    fx: Option<String>,
    pub text: String,
}

#[derive(Debug, Default)]
pub(crate) struct KaraokeText {
    pub tags: Vec<KaraokeTag>,
    pub pieces: Vec<Piece>,
}

pub(crate) fn read_karaoke_text(text: &str) -> KaraokeText {
    let mut out = KaraokeText::default();
    let mut piece = Piece::default();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|at| open + at) else {
            break;
        };
        piece.text.push_str(&rest[..open]);
        let block = &rest[open + 1..close];
        rest = &rest[close + 1..];
        let mut kept = String::new();
        let mut at = 0;
        while let Some(tag_at) = block[at..].find('\\').map(|found| at + found) {
            kept.push_str(&block[at..tag_at]);
            let next = block[tag_at + 1..].find('\\');
            let end = next.map_or(block.len(), |found| tag_at + 1 + found);
            if let Some((tag, duration, _)) = parse_k_tag_at(block, tag_at) {
                out.pieces.push(std::mem::take(&mut piece));
                piece.duration = Some(duration);
                out.tags.push(tag);
            } else if let Some(name) = block[tag_at..end].strip_prefix("\\-") {
                piece.fx = Some(name.to_owned());
            } else {
                kept.push_str(&block[tag_at..end]);
            }
            at = end;
        }
        kept.push_str(&block[at..]);
        if !kept.is_empty() || block.is_empty() {
            piece.text.push_str(&format!("{{{kept}}}"));
        }
    }
    piece.text.push_str(rest);
    out.pieces.push(piece);

    let first = &out.pieces[0];
    if out.pieces.len() > 1 && !has_visible_text(&first.text) {
        let lead = out.pieces.remove(0);
        out.pieces[0].text.insert_str(0, &lead.text);
        if out.pieces[0].fx.is_none() {
            out.pieces[0].fx = lead.fx;
        }
    }
    out
}

/// Takes the space before the reading, or at the end, off `text`. More than one stay for the next syllable.
fn take_word_break(text: &mut String) -> usize {
    let (base, reading) = split_reading(text);
    let sung = base.trim_end_matches(' ');
    let read = reading.map(|reading| reading.trim_end_matches(' '));
    let spaces = (base.len() - sung.len()) + reading.map_or(0, str::len) - read.map_or(0, str::len);
    if spaces > 0 {
        let mut trimmed = sung.to_owned();
        push_reading(&mut trimmed, read);
        *text = trimmed;
    }
    spaces
}

/// A last syllable that ends before the block does is followed by an empty one, so that it keeps its duration.
fn syllables_of(pieces: Vec<Piece>, duration_cs: u64) -> Vec<KaraokeSyllable> {
    let mut out: Vec<KaraokeSyllable> = Vec::with_capacity(pieces.len());
    let mut at = 0u64;
    let mut carried = String::new();
    let is_timed = pieces.iter().any(|piece| piece.duration.is_some());
    for piece in pieces {
        let mut text = std::mem::take(&mut carried) + &piece.text;
        let spaces = take_word_break(&mut text);
        if spaces > 1 {
            carried = " ".repeat(spaces - 1);
        }
        match out.last_mut() {
            Some(sung) if piece.fx.is_none() && is_highlight(&text) => {
                sung.highlights.push(KaraokeHighlight {
                    offset_cs: at,
                    reading: split_reading(&text).1.map(str::to_owned),
                });
                sung.word_break_after |= spaces > 0;
            }
            _ => out.push(KaraokeSyllable {
                fx: piece.fx,
                word_break_after: spaces > 0,
                ..KaraokeSyllable::new(at, text)
            }),
        }
        at = at.saturating_add(piece.duration.unwrap_or(0));
    }
    if is_timed && at + ROUNDING_CS < duration_cs {
        out.push(KaraokeSyllable::new(at, ""));
    }
    let is_lead_in = |first: &KaraokeSyllable, next: &KaraokeSyllable| {
        let has_nothing =
            first.text.is_empty() && first.fx.is_none() && first.highlights.is_empty();
        has_nothing && !first.word_break_after && next.offset_cs > 0
    };
    if let [first, next, ..] = out.as_slice()
        && is_lead_in(first, next)
    {
        out.remove(0);
    }
    out
}

/// The tag kind of the first `\k` tag of `text`, and its syllables in a block that lasts `duration_cs`.
pub(crate) fn karaoke_of_text(text: &str, duration_cs: u64) -> (KaraokeTag, Vec<KaraokeSyllable>) {
    let read = read_karaoke_text(text);
    let tag = read.tags.first().copied().unwrap_or_default();
    (tag, syllables_of(read.pieces, duration_cs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HssBlock, encode_block, parse_hss};

    fn block(body: &str) -> KaraokeBlock {
        let file = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\n\n[karaoke r6m2q4za] 1 3\nstyle: K\n{body}"
        );
        match parse_hss(file.as_bytes()).document.blocks.remove(0) {
            HssBlock::Karaoke(block) => block,
            other => panic!("{other:?}"),
        }
    }

    fn body(block: &KaraokeBlock) -> String {
        let mut block = block.clone();
        block.meta.edited = true;
        let text = String::from_utf8(encode_block(&HssBlock::Karaoke(block))).unwrap();
        text.split_once("style: K\n")
            .unwrap()
            .1
            .trim_end()
            .to_owned()
            + "\n"
    }

    #[test]
    fn aegisub_text_and_blocks_give_each_other() {
        let cases = [
            ("{\\k60}ki{\\k140}mi", "~ 0 ki\n~ 60 mi\n"),
            (
                "{\\kf20}{\\kf30\\-paint}a |あ{\\kf50}#|し{\\kf100}{\\c&HFF&}ta|た",
                "tag: kf\n~ 20 a|あ\n  + 50 |し\n  fx: paint\n/\n~ 100 {\\c&HFF&}ta|た\n",
            ),
            (
                "{\\k0}hey{\\k20}you {\\k80} ",
                "~ 0 hey\n~ 0 you\n/\n~ 20\n/\n~ 100\n",
            ),
        ];
        for (text, expected) in cases {
            let mut read = block("~ 0 old\n");
            read.set_source_text(text);
            assert_eq!(body(&read), expected, "{text}");
            let ends_early = text.contains("hey");
            let shown = text.to_owned() + if ends_early { "{\\k100}" } else { "" };
            assert_eq!(read.source_text(), shown);
            assert_eq!(block(expected).source_text(), shown);
        }
        assert_eq!(
            block(cases[1].1).rendered_text(),
            "{\\kf20}{\\kf80}a {\\kf100}{\\c&HFF&}ta"
        );
        let mut read = block("~ 0 old\n");
        read.set_source_text("{\\an8}{\\1c&HFF&\\K60\\bord3}ka  {\\k100}ri{\\i1}n{\\k40}＃｜ん");
        assert_eq!(
            read.source_text(),
            "{\\k60}{\\an8}{\\1c&HFF&\\bord3}ka {\\k100} ri{\\i1}n{\\k40}#|ん"
        );
    }

    #[test]
    fn an_edit_keeps_comments_extra_fields_and_the_kanji_of_the_other_syllables() {
        let mut edited = block(
            "# first\n~ 0 ki\n~ 40 mi\n  x-mark: 1\n~ 80 no\n~ 120 ta\nkanji-style: J\nkanji:\n  2 君\n  2 の田\n",
        );
        edited.set_source_text("{\\k40}ki{\\k20}m{\\k20}i{\\k40}no{\\k80}ta");
        assert_eq!(
            body(&edited),
            "# first\n~ 0 ki\n~ 40 m\n~ 60 i\n~ 80 no\n~ 120 ta\nkanji-style: J\nkanji:\n  3 君\n  2 の田\n"
        );
        edited.set_source_text("{\\k40}ki{\\k40}mi{\\k120}nota");
        assert_eq!(edited.kanji_source_text(), "{\\k80}君{\\k120}の田");
    }

    #[test]
    fn the_kanji_timers_text_gives_groups_that_make_it_again() {
        let mut timed = block("~ 20 a\n~ 50 shi\n~ 90 ta\n~ 140 no\nkanji-style: J\n");
        let text = "{\\k20}{\\k30}明日|あ{\\k40}#|し{\\k50}#|た{\\k60}の";
        timed.set_kanji_source_text(text);
        assert_eq!(
            body(&timed),
            "~ 20 a\n~ 50 shi\n~ 90 ta\n~ 140 no\nkanji-style: J\nkanji:\n  1 明日|あ\n  1 #|し\n  1 #|た\n  1 の\n"
        );
        assert_eq!(timed.kanji_source_text(), text);
        assert_eq!(timed.rendered_kanji_text(), "{\\k20}{\\k120}明日{\\k60}の");
        timed.set_kanji_source_text("明日の");
        assert_eq!(timed.kanji_source_text(), "明日の");
    }

    #[test]
    fn inline_fx_on_some_syllables_leaves_the_others_as_they_were() {
        let mut edited = block("~ 0 a\n  fx: one\n~ 40 b\n~ 80 c\n~ 120 d\n");
        edited.set_inline_fx(1, 2, Some("two"));
        let fx = |block: &KaraokeBlock| -> Vec<Option<String>> {
            (0..4)
                .map(|i| block.inline_fx_at(i).map(str::to_owned))
                .collect()
        };
        let name = |name: &str| Some(name.to_owned());
        assert_eq!(
            fx(&edited),
            [name("one"), name("two"), name("two"), name("one")]
        );
        edited.set_inline_fx(0, 1, None);
        assert_eq!(fx(&edited), [None, None, name("two"), name("one")]);
        edited.set_inline_fx(0, 3, None);
        assert_eq!(body(&edited), "~ 0 a\n~ 40 b\n~ 80 c\n~ 120 d\n");
    }
}
