use std::borrow::Borrow;

use hikari_subtitle::{Document, Line, LineId, LinePayload};

use crate::text::{is_space, trim_left};

pub const LISTED_SYLLABLES: usize = 20;
pub const LISTED_PROBLEMS: usize = 1000;

const LONGEST_SYLLABLE: i64 = 10_000_000_000;
const KELVIN_UTF8: &[u8] = "K".as_bytes();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KaraokeProblemKind {
    Unclosed,
    NotForAudioEditor,
    EditorOnly,
    TotalNotDuration,
    ZeroLength,
    OutsideLine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaraokeProblem {
    pub line: LineId,
    pub row: usize,
    pub kind: KaraokeProblemKind,
    pub total_ms: i64,
    pub duration_ms: i64,
    pub syllables: Vec<usize>,
    pub syllable_count: usize,
}

impl KaraokeProblem {
    fn new(line: LineId, row: usize, kind: KaraokeProblemKind) -> Self {
        Self {
            line,
            row,
            kind,
            total_ms: 0,
            duration_ms: 0,
            syllables: Vec::new(),
            syllable_count: 0,
        }
    }

    fn note_syllable(&mut self, number: usize) {
        if self.syllables.len() < LISTED_SYLLABLES {
            self.syllables.push(number);
        }
        self.syllable_count += 1;
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaraokeCheck {
    pub problems: Vec<KaraokeProblem>,
    pub unlisted: usize,
}

fn is_template_line(line: &Line) -> bool {
    if !line.comment && line.effect == b"fx" {
        return true;
    }
    let effect = trim_left(&line.effect);
    let end = effect
        .iter()
        .position(|&c| is_space(c))
        .unwrap_or(effect.len());
    let first = &effect[..end];
    first.eq_ignore_ascii_case(b"template")
        || first.eq_ignore_ascii_case(b"code")
        || first.eq_ignore_ascii_case(b"mixin")
}

fn value_or_end(block: &[u8], at: usize) -> bool {
    match block.get(at) {
        None => true,
        Some(&c) => matches!(c, b'\\' | b'}' | b'(' | b'+' | b'-' | b'.') || c.is_ascii_digit(),
    }
}

fn karaoke_value(block: &[u8], i: usize) -> Option<usize> {
    if i + 1 >= block.len() || block[i] != b'\\' || !matches!(block[i + 1], b'k' | b'K') {
        return None;
    }
    let j = i + 2;
    if value_or_end(block, j) {
        return Some(j);
    }
    if block[i + 1] == b'k'
        && matches!(block.get(j), Some(b'f' | b'o'))
        && value_or_end(block, j + 1)
    {
        return Some(j + 1);
    }
    None
}

fn has_karaoke_tag(block: &[u8]) -> bool {
    (0..block.len()).any(|i| karaoke_value(block, i).is_some())
}

// QChar::toLower in Qt maps U+212A KELVIN SIGN to 'k'.
fn editor_k(text: &[u8], i: usize) -> usize {
    if matches!(text.get(i), Some(b'k' | b'K')) {
        return 1;
    }
    if text.get(i..).is_some_and(|s| s.starts_with(KELVIN_UTF8)) {
        KELVIN_UTF8.len()
    } else {
        0
    }
}

fn audio_editor_reads(text: &[u8]) -> bool {
    let last_close = text.iter().rposition(|&b| b == b'}');
    let mut in_block = false;
    for i in 0..text.len() {
        match text[i] {
            b'{' => in_block = true,
            b'}' => in_block = false,
            b'\\' if in_block => {
                let k = editor_k(text, i + 1);
                if k == 0 {
                    continue;
                }
                let mut r = i + 1 + k;
                if text.get(r).is_some_and(|b| b.eq_ignore_ascii_case(&b'f')) {
                    r += 1;
                }
                if text.get(r).is_some_and(|b| b.eq_ignore_ascii_case(&b'o')) {
                    r += 1;
                }
                if text.get(r).is_some_and(u8::is_ascii_digit)
                    && last_close.is_some_and(|close| close > r)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

struct EditorSyllables<'a> {
    text: &'a [u8],
    pos: usize,
    in_block: bool,
}

impl<'a> EditorSyllables<'a> {
    const UNREAD: i64 = i64::MIN;

    fn new(text: &'a [u8]) -> Self {
        Self {
            text,
            pos: 0,
            in_block: false,
        }
    }

    fn next(&mut self) -> Option<i64> {
        while self.pos < self.text.len() {
            let c = self.text[self.pos];
            if c == b'{' {
                self.in_block = true;
                self.pos += 1;
            } else if c == b'}' {
                self.in_block = false;
                self.pos += 1;
            } else if self.in_block
                && c == b'\\'
                && matches!(self.text.get(self.pos + 1), Some(b'k' | b'K'))
            {
                return Some(self.read_tag());
            } else {
                self.pos += 1;
            }
        }
        None
    }

    fn read_tag(&mut self) -> i64 {
        let mut from = self.pos + 2;
        if self.text[self.pos + 1] == b'k' && matches!(self.text.get(from), Some(b'f' | b'o')) {
            from += 1;
        }
        let end = self.text[from..]
            .iter()
            .position(|&b| b == b'}' || b == b'\\')
            .map_or(self.text.len(), |off| from + off);
        self.pos = end;
        if end == self.text.len() {
            return Self::UNREAD;
        }
        let mut i = from;
        while i < end && (self.text[i] == b' ' || (9..=13).contains(&self.text[i])) {
            i += 1;
        }
        let negative = i < end && self.text[i] == b'-';
        if i < end && matches!(self.text[i], b'-' | b'+') {
            i += 1;
        }
        let mut ms = 0i64;
        while i < end && self.text[i].is_ascii_digit() {
            ms = ms
                .saturating_mul(10)
                .saturating_add(i64::from(self.text[i] - b'0') * 10)
                .min(LONGEST_SYLLABLE);
            i += 1;
        }
        if negative { -ms } else { ms }
    }
}

fn syllables_of(text: &[u8], mut each: impl FnMut(Option<i64>)) -> bool {
    let mut unclosed = false;
    let mut pos = 0;
    while pos < text.len() {
        if text[pos] != b'{' {
            pos += 1;
            continue;
        }
        let Some(close_rel) = text[pos..].iter().position(|&b| b == b'}') else {
            unclosed = unclosed || has_karaoke_tag(&text[pos..]);
            break;
        };
        let close = pos + close_rel;
        let block = &text[pos + 1..close];
        let mut i = 0;
        while i + 1 < block.len() {
            let Some(mut j) = karaoke_value(block, i) else {
                i += 1;
                continue;
            };
            let parenthesised = block.get(j) == Some(&b'(');
            if parenthesised {
                j += 1;
                while j < block.len() && (block[j] == b' ' || (9..=13).contains(&block[j])) {
                    j += 1;
                }
            }
            let negative = block.get(j) == Some(&b'-');
            if matches!(block.get(j), Some(b'-' | b'+')) {
                j += 1;
            }
            let mut ms = 0i64;
            let mut digits = false;
            while j < block.len() && block[j].is_ascii_digit() {
                ms = ms
                    .saturating_mul(10)
                    .saturating_add(i64::from(block[j] - b'0') * 10)
                    .min(LONGEST_SYLLABLE);
                j += 1;
                digits = true;
            }
            if block.get(j) == Some(&b'.') {
                j += 1;
                while j < block.len() && block[j].is_ascii_digit() {
                    j += 1;
                    digits = true;
                }
            }
            if !digits {
                unclosed = true;
                each(None);
                i += 1;
                continue;
            }
            if parenthesised && block.get(j) == Some(&b')') {
                j += 1;
            }
            each(Some(if negative { -ms } else { ms }));
            i = j;
        }
        pos = close + 1;
    }
    unclosed
}

pub fn check_karaoke_default<L: Borrow<Line> + Clone + LinePayload>(
    document: &Document<L>,
) -> KaraokeCheck {
    check_karaoke(document, LISTED_PROBLEMS)
}

pub fn check_karaoke<L: Borrow<Line> + Clone + LinePayload>(
    document: &Document<L>,
    limit: usize,
) -> KaraokeCheck {
    let mut check = KaraokeCheck::default();
    let mut add = |problem: KaraokeProblem| {
        if check.problems.len() < limit {
            check.problems.push(problem);
        } else {
            check.unlisted += 1;
        }
    };

    for (row, entry) in document.lines().enumerate() {
        let line = entry.borrow();
        if is_template_line(line) {
            continue;
        }
        let duration =
            line.end.value.microseconds() / 1000 - line.start.value.microseconds() / 1000;
        let mut total = 0i64;
        let mut count = 0usize;
        let mut zero = KaraokeProblem::new(line.id, row, KaraokeProblemKind::ZeroLength);
        let mut outside = KaraokeProblem::new(line.id, row, KaraokeProblemKind::OutsideLine);

        let text: &[u8] = if line.translation.is_empty() {
            &line.text
        } else {
            &line.translation
        };
        let editor_reads = audio_editor_reads(text);
        let after_last_close = text
            .iter()
            .rposition(|&b| b == b'}')
            .map_or(0, |pos| pos + 1);
        let editor_slice = text[after_last_close..]
            .iter()
            .position(|&b| b == b'{')
            .map(|off| after_last_close + off)
            .filter(|&open| has_karaoke_tag(&text[open..]))
            .map_or(text, |open| &text[..open]);
        let mut editor = EditorSyllables::new(editor_slice);
        let mut editor_only = false;

        let unclosed = syllables_of(text, |syllable| {
            if editor_reads && !editor_only {
                let read = editor.next();
                editor_only = read.is_none() || syllable.is_some_and(|s| read != Some(s));
            }
            let Some(length) = syllable else {
                return;
            };
            let start = total;
            total = total.saturating_add(length);
            count += 1;
            if length == 0 {
                zero.note_syllable(count);
            }
            if length < 0 || start < 0 || total < 0 || start > duration || total > duration {
                outside.note_syllable(count);
            }
        });

        editor_only = editor_only || (editor_reads && (count == 0 || editor.next().is_some()));
        if count == 0 && !unclosed && !editor_only {
            continue;
        }
        if unclosed {
            add(KaraokeProblem::new(
                line.id,
                row,
                KaraokeProblemKind::Unclosed,
            ));
        }
        if count > 0 && !editor_reads {
            add(KaraokeProblem::new(
                line.id,
                row,
                KaraokeProblemKind::NotForAudioEditor,
            ));
        }
        if editor_only {
            add(KaraokeProblem::new(
                line.id,
                row,
                KaraokeProblemKind::EditorOnly,
            ));
        }
        if count > 0 && total != duration {
            let mut problem =
                KaraokeProblem::new(line.id, row, KaraokeProblemKind::TotalNotDuration);
            problem.total_ms = total;
            problem.duration_ms = duration;
            add(problem);
        }
        if zero.syllable_count > 0 {
            add(zero);
        }
        if outside.syllable_count > 0 {
            add(outside);
        }
    }

    check
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use hikari_subtitle::{Document, DocumentTime, SharedLine};

    use super::*;
    use crate::load_ass;

    #[derive(Debug, PartialEq, Eq)]
    struct Found {
        row: usize,
        kind: KaraokeProblemKind,
        total_ms: i64,
        duration_ms: i64,
        syllables: Vec<usize>,
    }

    fn sample() -> Document<SharedLine> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/karaoke/checks.ass");
        let raw = fs::read(&path).expect("read karaoke checks fixture");
        Document::new(load_ass(&raw).document)
    }

    fn one_line(times: &str, text: &str, effect: &str) -> Document<SharedLine> {
        let ass = format!(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,{times},Default,,0,0,0,{effect},{text}\n"
        );
        Document::new(load_ass(ass.as_bytes()).document)
    }

    fn one_line_bytes(times: &str, text: &[u8], effect: &str) -> Document<SharedLine> {
        let mut ass = format!(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,{times},Default,,0,0,0,{effect},"
        )
        .into_bytes();
        ass.extend_from_slice(text);
        ass.push(b'\n');
        Document::new(load_ass(&ass).document)
    }

    fn found(document: &Document<SharedLine>) -> Vec<Found> {
        let ids: Vec<LineId> = document.lines().map(|line| line.id).collect();
        check_karaoke_default(document)
            .problems
            .into_iter()
            .map(|p| {
                assert_eq!(p.line, ids[p.row]);
                Found {
                    row: p.row,
                    kind: p.kind,
                    total_ms: p.total_ms,
                    duration_ms: p.duration_ms,
                    syllables: p.syllables,
                }
            })
            .collect()
    }

    fn f(
        row: usize,
        kind: KaraokeProblemKind,
        total_ms: i64,
        duration_ms: i64,
        syllables: &[usize],
    ) -> Found {
        Found {
            row,
            kind,
            total_ms,
            duration_ms,
            syllables: syllables.to_vec(),
        }
    }

    // parity: KaraokeChecks.EachCheckFindsItsLineInTheSample
    #[test]
    fn each_check_finds_its_line_in_the_sample() {
        use KaraokeProblemKind::*;
        let expected = vec![
            f(2, Unclosed, 0, 0, &[]),
            f(3, Unclosed, 0, 0, &[]),
            f(4, TotalNotDuration, 2500, 3000, &[]),
            f(5, ZeroLength, 0, 0, &[2]),
            f(6, TotalNotDuration, 1300, 1000, &[]),
            f(6, OutsideLine, 0, 0, &[2]),
            f(7, OutsideLine, 0, 0, &[1, 2]),
        ];
        assert_eq!(found(&sample()), expected);
    }

    // parity: KaraokeChecks.TemplateCodeAndMixinLinesAreSkipped
    #[test]
    fn template_code_and_mixin_lines_are_skipped() {
        for effect in [
            "template line",
            "Template pre-line all",
            "code once",
            "mixin syl",
            "  template",
        ] {
            assert!(
                check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", r"{\k0}", effect))
                    .problems
                    .is_empty(),
                "effect {effect}"
            );
        }
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k0}{\k100}",
                "karaoke"
            )),
            vec![f(0, KaraokeProblemKind::ZeroLength, 0, 0, &[1])]
        );
    }

    // parity: KaraokeChecks.GeneratedFxLinesAreSkipped
    #[test]
    fn generated_fx_lines_are_skipped() {
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.60",
                r"{\k30}{\kf50}a{\kf50}b",
                "fx"
            ))
            .problems
            .is_empty()
        );
        for effect in ["fx2", "Fx", "karaoke"] {
            assert_eq!(
                found(&one_line(
                    "0:00:00.00,0:00:01.60",
                    r"{\k30}{\kf50}a{\kf50}b",
                    effect
                )),
                vec![f(0, KaraokeProblemKind::TotalNotDuration, 1300, 1600, &[])],
                "effect {effect}"
            );
        }
    }

    // parity: KaraokeChecks.OnlyKaraokeLinesAreChecked
    #[test]
    fn only_karaoke_lines_are_checked() {
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\i1 no karaoke here",
                ""
            ))
            .problems
            .is_empty()
        );
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.00",
                r"plain \k50 outside a block",
                ""
            ))
            .problems
            .is_empty()
        );
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\kt50}absolute time only",
                ""
            ))
            .problems
            .is_empty()
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k100}one {\k20 two",
                ""
            )),
            vec![f(0, KaraokeProblemKind::Unclosed, 0, 0, &[])]
        );
    }

    // parity: KaraokeChecks.SyllablesAddUpInCentiseconds
    #[test]
    fn syllables_add_up_in_centiseconds() {
        use KaraokeProblemKind::*;
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.50",
                r"{\k50\k50}a{\kf50}b",
                ""
            ))
            .problems
            .is_empty()
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.50", r"{\k50}a{\k50}b", "")),
            vec![f(0, TotalNotDuration, 1000, 1500, &[])]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k100}a{\k0}", "")),
            vec![f(0, ZeroLength, 0, 0, &[2])]
        );
        {
            let mut document = one_line("0:00:00.00,0:00:01.00", r"{\k100}a", "");
            let mut edited = (**document.lines().next().expect("line")).clone();
            edited.start.value = DocumentTime::from_microseconds(999);
            edited.end.value = DocumentTime::from_microseconds(1_001_000);
            assert!(document.replace_line(SharedLine::from(edited)));
            assert_eq!(
                found(&document),
                vec![f(0, TotalNotDuration, 1000, 1001, &[])]
            );
        }
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k80}a{\k30}b", "")),
            vec![
                f(0, TotalNotDuration, 1100, 1000, &[]),
                f(0, OutsideLine, 0, 0, &[2]),
            ]
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k50}a{\k-20}b{\k70}c",
                ""
            )),
            vec![f(0, OutsideLine, 0, 0, &[2])]
        );
    }

    // parity: KaraokeChecks.ALineOfManySyllablesListsTheFirstOnes
    #[test]
    fn a_line_of_many_syllables_lists_the_first_ones() {
        let text = r"{\k0}x".repeat(200_000);
        let problems =
            check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", &text, "")).problems;
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0].kind, KaraokeProblemKind::TotalNotDuration);
        assert_eq!(problems[1].kind, KaraokeProblemKind::ZeroLength);
        assert_eq!(problems[1].syllables.len(), LISTED_SYLLABLES);
        assert_eq!(problems[1].syllables.first(), Some(&1));
        assert_eq!(problems[1].syllables.last(), Some(&LISTED_SYLLABLES));
        assert_eq!(problems[1].syllable_count, 200_000);
    }

    // parity: KaraokeChecks.ADocumentOfManyBadLinesListsTheFirstProblems
    #[test]
    fn a_document_of_many_bad_lines_lists_the_first_problems() {
        let mut ass = String::from(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        for _ in 0..3_000 {
            ass.push_str("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k0}a\n");
        }
        let document = Document::new(load_ass(ass.as_bytes()).document);
        let check = check_karaoke_default(&document);
        assert_eq!(check.problems.len(), LISTED_PROBLEMS);
        assert_eq!(check.unlisted, 6_000 - LISTED_PROBLEMS);
        assert_eq!(
            check.problems.last().map(|p| p.row),
            Some(LISTED_PROBLEMS / 2 - 1)
        );
        let all = check_karaoke(&document, 10_000);
        assert_eq!(all.problems.len(), 6_000);
        assert_eq!(all.unlisted, 0);
    }

    // parity: KaraokeChecks.SignedAndOversizedValuesRead
    #[test]
    fn signed_and_oversized_values_read() {
        use KaraokeProblemKind::*;
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k+50}a{\kf+50}b", "")),
            vec![f(0, NotForAudioEditor, 0, 0, &[])]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k+}a{\k100}b", "")),
            vec![f(0, Unclosed, 0, 0, &[])]
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k99999999999999999999999}a{\k99999999999999999999999}b",
                ""
            )),
            vec![
                f(0, TotalNotDuration, 20_000_000_000, 1000, &[]),
                f(0, OutsideLine, 0, 0, &[1, 2]),
            ]
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k(50)}a{\kf(+50)}b",
                ""
            )),
            vec![f(0, NotForAudioEditor, 0, 0, &[])]
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                "{\\k( 50)}a{\\kf(\t +50)}b",
                ""
            )),
            vec![f(0, NotForAudioEditor, 0, 0, &[])]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k(  )}a{\k100}b", "")),
            vec![f(0, Unclosed, 0, 0, &[])]
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k50.5}a{\K49.5}b",
                ""
            )),
            vec![f(0, TotalNotDuration, 990, 1000, &[])]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k12.34}a", "")),
            vec![f(0, TotalNotDuration, 120, 1000, &[])]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k(}a{\k100}b", "")),
            vec![f(0, Unclosed, 0, 0, &[])]
        );
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\keep}text {\kfoo\Kx}more",
                ""
            ))
            .problems
            .is_empty()
        );
        assert_eq!(
            found(&one_line(
                "0:00:00.00,0:00:01.00",
                r"{\k50\keep}a{\k50}b",
                ""
            )),
            vec![f(0, EditorOnly, 0, 0, &[])]
        );
        assert!(
            check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", r"{\keep unclosed", ""))
                .problems
                .is_empty()
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k100}a{\ko\i1}b", "")),
            vec![f(0, Unclosed, 0, 0, &[])]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k+100}a{\kf", "")),
            vec![
                f(0, Unclosed, 0, 0, &[]),
                f(0, NotForAudioEditor, 0, 0, &[]),
            ]
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k+100}a{\kfo", "")),
            vec![f(0, NotForAudioEditor, 0, 0, &[])]
        );
    }

    // parity: KaraokeChecks.TagsOnlyTheAudioEditorReadsAreFlagged
    #[test]
    fn tags_only_the_audio_editor_reads_are_flagged() {
        use KaraokeProblemKind::*;
        for text in [r"{\kfo50}x", r"{\KF50}x", r"{\kO50}x", r"{\KFO50}x"] {
            assert_eq!(
                found(&one_line("0:00:00.00,0:00:00.50", text, "")),
                vec![f(0, EditorOnly, 0, 0, &[])],
                "text {text}"
            );
        }
        assert_eq!(
            found(&one_line_bytes(
                "0:00:00.00,0:00:00.50",
                b"{\\\xE2\x84\xAA50}x",
                ""
            )),
            vec![f(0, EditorOnly, 0, 0, &[])]
        );
        assert!(
            check_karaoke_default(&one_line_bytes(
                "0:00:00.00,0:00:00.50",
                b"{\\k+50}a{\\\xE2\x84\xAA50}b",
                ""
            ))
            .problems
            .is_empty()
        );
        assert!(
            check_karaoke_default(&one_line_bytes(
                "0:00:00.00,0:00:01.00",
                b"{\\\xE2\x84\xAA}x \xE2\x84\xAA50",
                ""
            ))
            .problems
            .is_empty()
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k100}a{\kfo50}b", "")),
            vec![f(0, EditorOnly, 0, 0, &[])]
        );
        for text in [
            r"{\k100}a{\keep}b",
            r"{\k50}a{\kt50}b",
            r"{\k50}a{\k(50)}b",
            r"{\k50}a{\k 50}b",
            r"{\k50}a{\KF50}b",
            r"{\k100}a{\keep",
        ] {
            assert!(
                found(&one_line("0:00:00.00,0:00:01.00", text, ""))
                    .iter()
                    .any(|p| p.kind == EditorOnly),
                "text {text}"
            );
        }
        for text in [r"{\k100}a{\k}b", r"{\k100}a{\k50"] {
            assert_eq!(
                found(&one_line("0:00:00.00,0:00:01.00", text, "")),
                vec![f(0, Unclosed, 0, 0, &[])],
                "text {text}"
            );
        }
        for text in [
            r"{\k50}a{\k+50}b",
            r"{\k50}a{\k50.9}b",
            r"{\k50}a{\k50\i1}b",
            r"{\k50}a{\kf50}b",
        ] {
            assert!(
                check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", text, ""))
                    .problems
                    .is_empty(),
                "text {text}"
            );
        }
        for text in [
            r"{\k50}a{\K50}b",
            r"{\kf50}a{\ko50}b",
            r"{\kfoo}x",
            r"{\kfo}x",
            r"{\kfo50x",
        ] {
            assert!(
                check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", text, ""))
                    .problems
                    .is_empty(),
                "text {text}"
            );
        }
    }

    // parity: KaraokeChecks.LinesTheAudioEditorCannotReadAreFlagged
    #[test]
    fn lines_the_audio_editor_cannot_read_are_flagged() {
        use KaraokeProblemKind::*;
        assert!(
            check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", r"{\k+50}a{\K50}b", ""))
                .problems
                .is_empty()
        );
        for text in [
            r"{\k(50)}a{\k50}b",
            r"{\K(50)}a{\kf50}b",
            r"{\i1\ko50}a{\k(50)}b",
        ] {
            assert_eq!(
                found(&one_line("0:00:00.00,0:00:01.00", text, "")),
                vec![f(0, EditorOnly, 0, 0, &[])],
                "text {text}"
            );
        }
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:01.00", r"{\k+1}a{\k(99)}b", "")),
            vec![f(0, NotForAudioEditor, 0, 0, &[])]
        );
        assert!(
            check_karaoke_default(&one_line("0:00:00.00,0:00:01.00", r"{\i1}plain", ""))
                .problems
                .is_empty()
        );
    }

    // parity: KaraokeChecks.TranslatedLinesAreCheckedOnTheirTranslation
    #[test]
    fn translated_lines_are_checked_on_their_translation() {
        let ass = "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
                   Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                   Comment: 0,0:00:00.00,0:00:01.00,O,,0,0,0,,{\\k0}orig\n\
                   Dialogue: 0,0:00:00.00,0:00:01.00,T,,0,0,0,,{\\k50}tr{\\k40}ans\n";
        let document = Document::new(load_ass(ass.as_bytes()).document);
        assert_eq!(document.lines().count(), 1);
        assert!(
            !document
                .lines()
                .next()
                .expect("line")
                .translation
                .is_empty()
        );
        assert_eq!(
            found(&document),
            vec![f(0, KaraokeProblemKind::TotalNotDuration, 900, 1000, &[])]
        );
    }

    // parity: KaraokeChecks.MultiHighlightHashSyllablesAreSyllables
    #[test]
    fn multi_highlight_hash_syllables_are_syllables() {
        use KaraokeProblemKind::*;
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:01.15",
                r"{\k15}外{\k16}道{\k13}攻{\k9}撃、{\k7}#{\k6}腐{\k9}#{\k9}#{\k12}蝕{\k12}攻{\k7}撃",
                ""
            ))
            .problems
            .is_empty()
        );
        assert!(
            check_karaoke_default(&one_line(
                "0:00:00.00,0:00:00.30",
                r"{\i1\kf20}撃{\K10}＃",
                ""
            ))
            .problems
            .is_empty()
        );
        assert_eq!(
            found(&one_line("0:00:00.00,0:00:00.30", r"{\k20}撃{\k0}#", "")),
            vec![
                f(0, TotalNotDuration, 200, 300, &[]),
                f(0, ZeroLength, 0, 0, &[2]),
            ]
        );
    }
}
