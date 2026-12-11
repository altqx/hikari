use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingWord {
    pub surface: Vec<u16>,
    pub reading: Vec<u16>,
}

pub type ReadingAnalyzer<'a> = &'a dyn Fn(&[u16]) -> Vec<ReadingWord>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FuriganaRun {
    pub begin: usize,
    pub end: usize,
    pub base: Vec<u16>,
    pub suggested: Vec<u16>,
    pub typed: Option<Vec<u16>>,
}

impl FuriganaRun {
    pub fn reading(&self) -> &[u16] {
        self.typed.as_deref().unwrap_or(&self.suggested)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FuriganaSyllable {
    pub base: Vec<u16>,
    pub reading: Vec<u16>,
    pub sequence_break: u16,
}

// MUST KILL: step cap, past which a split that exists still reports none
const SPLIT_STEPS: usize = 1usize << 22;

fn code_point_at(s: &[u16], i: usize) -> (u32, usize) {
    let c = s[i];
    if (0xD800..0xDC00).contains(&c) && i + 1 < s.len() && (0xDC00..0xE000).contains(&s[i + 1]) {
        let cp = 0x10000 + ((u32::from(c) - 0xD800) << 10) + (u32::from(s[i + 1]) - 0xDC00);
        return (cp, 2);
    }
    (u32::from(c), 1)
}

fn has_kanji(s: &[u16]) -> bool {
    let mut i = 0;
    while i < s.len() {
        let (cp, n) = code_point_at(s, i);
        if is_kanji(cp) {
            return true;
        }
        i += n;
    }
    false
}

const fn is_small_kana(c: u16) -> bool {
    matches!(
        c,
        0x3041
            | 0x3043
            | 0x3045
            | 0x3047
            | 0x3049
            | 0x3083
            | 0x3085
            | 0x3087
            | 0x308E
            | 0x30A1
            | 0x30A3
            | 0x30A5
            | 0x30A7
            | 0x30A9
            | 0x30E3
            | 0x30E5
            | 0x30E7
            | 0x30EE
    )
}

#[derive(Clone, Copy)]
struct Segment {
    begin: usize,
    end: usize,
    kanji: bool,
}

fn segments(s: &[u16]) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let (cp, n) = code_point_at(s, i);
        let kanji = is_kanji(cp);
        if out.last().is_none_or(|last| last.kanji != kanji) {
            out.push(Segment {
                begin: i,
                end: i,
                kanji,
            });
        }
        i += n;
        if let Some(last) = out.last_mut() {
            last.end = i;
        }
    }
    out
}

fn split_inner(
    surface: &[u16],
    segs: &[Segment],
    reading: &[u16],
    out: &mut Vec<Vec<u16>>,
) -> bool {
    let mut kana = vec![Vec::new(); segs.len()];
    for (k, seg) in segs.iter().enumerate() {
        if !seg.kanji {
            kana[k] = hiragana(&surface[seg.begin..seg.end]);
        }
    }
    let mut at = vec![0usize; segs.len() + 1];
    let mut taken = vec![0usize; segs.len()];
    let mut failed: HashSet<u64> = HashSet::new();
    let reading_len_plus_one = (reading.len() + 1) as u64;
    let mut k = 0usize;
    let mut again = false;
    for steps in 0.. {
        if steps == SPLIT_STEPS {
            return false;
        }
        let place_k = (k as u64) * reading_len_plus_one + (at[k] as u64);
        let mut on = false;
        if k == segs.len() {
            if at[k] == reading.len() {
                break;
            }
        } else if again {
            if segs[k].kanji && at[k] + taken[k] < reading.len() {
                taken[k] += 1;
                at[k + 1] = at[k] + taken[k];
                on = true;
            }
        } else if !failed.contains(&place_k) {
            if !segs[k].kanji && reading[at[k]..].starts_with(&kana[k]) {
                at[k + 1] = at[k] + kana[k].len();
                on = true;
            } else if segs[k].kanji && at[k] < reading.len() {
                taken[k] = 1;
                at[k + 1] = at[k] + 1;
                on = true;
            }
        }
        if on {
            k += 1;
            again = false;
            continue;
        }
        failed.insert(place_k);
        if k == 0 {
            return false;
        }
        k -= 1;
        again = true;
    }
    for (s, seg) in segs.iter().enumerate() {
        if seg.kanji {
            out.push(reading[at[s]..at[s] + taken[s]].to_vec());
        }
    }
    true
}

fn plain_pieces(text: &[u16]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < text.len() {
        if text[i] == b'{' as u16 {
            if let Some(rel) = text[i..].iter().position(|&c| c == b'}' as u16) {
                let shut = i + rel;
                if i > start {
                    out.push((start, i));
                }
                i = shut + 1;
                start = i;
                continue;
            }
        } else if text[i] == b'\\' as u16
            && i + 1 < text.len()
            && (text[i + 1] == b'N' as u16
                || text[i + 1] == b'n' as u16
                || text[i + 1] == b'h' as u16)
        {
            if i > start {
                out.push((start, i));
            }
            i += 2;
            start = i;
            continue;
        }
        i += 1;
    }
    if text.len() > start {
        out.push((start, text.len()));
    }
    out
}

fn find_subslice(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() || needle.len() > haystack.len() - from {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|rel| from + rel)
}

fn word_runs(surface: &[u16], reading: &[u16], at: usize, out: &mut Vec<FuriganaRun>) {
    let segs = segments(surface);
    let kana = hiragana(reading);
    let mut parts = Vec::new();
    if kana.is_empty() || split_inner(surface, &segs, &kana, &mut parts) {
        let mut part_idx = 0usize;
        for seg in &segs {
            if seg.kanji {
                let suggested = if kana.is_empty() {
                    Vec::new()
                } else {
                    let s = std::mem::take(&mut parts[part_idx]);
                    part_idx += 1;
                    s
                };
                out.push(FuriganaRun {
                    begin: at + seg.begin,
                    end: at + seg.end,
                    base: surface[seg.begin..seg.end].to_vec(),
                    suggested,
                    typed: None,
                });
            }
        }
        return;
    }
    let first = if segs[0].kanji { 0 } else { 1 };
    let last = if segs[segs.len() - 1].kanji {
        segs.len() - 1
    } else {
        segs.len() - 2
    };
    let mut rest: &[u16] = &kana;
    if first == 1 {
        let lead = hiragana(&surface[0..segs[0].end]);
        if rest.starts_with(&lead) && rest.len() > lead.len() {
            rest = &rest[lead.len()..];
        }
    }
    if last + 1 < segs.len() {
        let tail = hiragana(&surface[segs[segs.len() - 1].begin..]);
        if rest.ends_with(&tail) && rest.len() > tail.len() {
            rest = &rest[..rest.len() - tail.len()];
        }
    }
    out.push(FuriganaRun {
        begin: at + segs[first].begin,
        end: at + segs[last].end,
        base: surface[segs[first].begin..segs[last].end].to_vec(),
        suggested: rest.to_vec(),
        typed: None,
    });
}

pub const fn is_kanji(c: u32) -> bool {
    (c >= 0x3400 && c <= 0x4DBF)
        || (c >= 0x4E00 && c <= 0x9FFF)
        || (c >= 0xF900 && c <= 0xFAFF)
        || (c >= 0x20000 && c <= 0x2FA1F)
        || (c >= 0x30000 && c <= 0x323AF)
        || c == 0x3005
        || c == 0x3006
        || c == 0x3007
        || c == 0x30F5
        || c == 0x30F6
}

pub fn hiragana(text: &[u16]) -> Vec<u16> {
    text.iter()
        .map(|&c| {
            if (0x30A1..=0x30F6).contains(&c) || c == 0x30FD || c == 0x30FE {
                c - 0x60
            } else {
                c
            }
        })
        .collect()
}

pub fn split_reading(surface: &[u16], reading: &[u16]) -> Option<Vec<Vec<u16>>> {
    let mut out = Vec::new();
    let kana = hiragana(reading);
    if !split_inner(surface, &segments(surface), &kana, &mut out) {
        return None;
    }
    Some(out)
}

pub fn suggest_readings(text: &[u16], analyze: Option<ReadingAnalyzer<'_>>) -> Vec<FuriganaRun> {
    let mut out = Vec::new();
    let Some(analyze) = analyze else {
        return out;
    };
    for (begin, end) in plain_pieces(text) {
        let piece = &text[begin..end];
        if !has_kanji(piece) {
            continue;
        }
        let mut cursor = 0usize;
        for word in analyze(piece) {
            let Some(at) = find_subslice(piece, &word.surface, cursor) else {
                continue;
            };
            cursor = at + word.surface.len();
            if has_kanji(&word.surface) {
                word_runs(&word.surface, &word.reading, begin + at, &mut out);
            }
        }
    }
    out
}

pub fn keep_typed_readings(
    mut fresh: Vec<FuriganaRun>,
    previous: &[FuriganaRun],
) -> Vec<FuriganaRun> {
    let mut next = 0usize;
    for run in &mut fresh {
        for (j, prev) in previous.iter().enumerate().skip(next) {
            if prev.base == run.base {
                run.typed = prev.typed.clone();
                next = j + 1;
                break;
            }
        }
    }
    fresh
}

pub fn morae(kana: &[u16]) -> Vec<Vec<u16>> {
    let mut out: Vec<Vec<u16>> = Vec::new();
    for &c in kana {
        if is_small_kana(c)
            && let Some(last) = out.last_mut()
        {
            last.push(c);
        } else {
            out.push(vec![c]);
        }
    }
    out
}

pub fn run_syllables(
    base: &[u16],
    pieces: &[Vec<u16>],
    sequence_break: u16,
) -> Vec<FuriganaSyllable> {
    if pieces.is_empty() {
        return vec![FuriganaSyllable {
            base: base.to_vec(),
            reading: Vec::new(),
            sequence_break: 0,
        }];
    }
    let mut out = Vec::with_capacity(pieces.len());
    out.push(FuriganaSyllable {
        base: base.to_vec(),
        reading: pieces[0].clone(),
        sequence_break,
    });
    for piece in &pieces[1..] {
        out.push(FuriganaSyllable {
            base: vec![b'#' as u16],
            reading: piece.clone(),
            sequence_break: 0,
        });
    }
    out
}

pub fn syllable_text(syllable: &FuriganaSyllable) -> Vec<u16> {
    if syllable.reading.is_empty() {
        return syllable.base.clone();
    }
    let mut out = Vec::with_capacity(syllable.base.len() + 2 + syllable.reading.len());
    out.extend_from_slice(&syllable.base);
    out.push(b'|' as u16);
    if syllable.sequence_break != 0 {
        out.push(syllable.sequence_break);
    }
    out.extend_from_slice(&syllable.reading);
    out
}

pub fn parse_syllable(text: &[u16]) -> FuriganaSyllable {
    let mut out = FuriganaSyllable::default();
    let bar = text.iter().position(|&c| c == b'|' as u16 || c == 0xFF5C);
    let base_slice = match bar {
        Some(pos) => &text[..pos],
        None => text,
    };
    out.base = if base_slice == [0xFF03] {
        vec![b'#' as u16]
    } else {
        base_slice.to_vec()
    };
    let Some(bar_pos) = bar else {
        return out;
    };
    let mut reading = &text[bar_pos + 1..];
    if let Some(&c) = reading.first()
        && (c == b'!' as u16 || c == 0xFF01 || c == b'<' as u16 || c == 0xFF1C)
    {
        out.sequence_break = if c == b'!' as u16 || c == 0xFF01 {
            b'!' as u16
        } else {
            b'<' as u16
        };
        reading = &reading[1..];
    }
    out.reading = reading.to_vec();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn u16s(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn dictionary(words: Vec<(&str, &str)>) -> impl Fn(&[u16]) -> Vec<ReadingWord> {
        let entries: Vec<(Vec<u16>, Vec<u16>)> =
            words.into_iter().map(|(s, r)| (u16s(s), u16s(r))).collect();
        move |text: &[u16]| {
            let mut out = Vec::new();
            let mut i = 0;
            while i < text.len() {
                let mut best = 0usize;
                let mut reading: Option<&[u16]> = None;
                for (surface, kana) in &entries {
                    if surface.len() > best && text[i..].starts_with(surface) {
                        best = surface.len();
                        reading = Some(kana.as_slice());
                    }
                }
                if let Some(kana) = reading {
                    out.push(ReadingWord {
                        surface: text[i..i + best].to_vec(),
                        reading: kana.to_vec(),
                    });
                    i += best;
                } else {
                    out.push(ReadingWord {
                        surface: text[i..i + 1].to_vec(),
                        reading: Vec::new(),
                    });
                    i += 1;
                }
            }
            out
        }
    }

    fn run(begin: usize, base: &str, suggested: &str, typed: Option<&str>) -> FuriganaRun {
        let b = u16s(base);
        let end = begin + b.len();
        FuriganaRun {
            begin,
            end,
            base: b,
            suggested: u16s(suggested),
            typed: typed.map(u16s),
        }
    }

    // parity: Furigana.KanjiAndKatakana
    #[test]
    fn kanji_and_katakana() {
        assert!(is_kanji('漢' as u32));
        assert!(is_kanji('々' as u32));
        assert!(is_kanji('ヶ' as u32));
        assert!(is_kanji('𠮟' as u32));
        assert!(!is_kanji('か' as u32));
        assert!(!is_kanji('カ' as u32));
        assert!(!is_kanji('A' as u32));
        assert_eq!(hiragana(&u16s("エイエン")), u16s("えいえん"));
        assert_eq!(hiragana(&u16s("ヴァ・ーヽ")), u16s("ゔぁ・ーゝ"));
    }

    // parity: Furigana.AWordsReadingSplitsOverItsKanjiRuns
    #[test]
    fn a_words_reading_splits_over_its_kanji_runs() {
        assert_eq!(
            split_reading(&u16s("抱きしめ"), &u16s("ダキシメ")),
            Some(vec![u16s("だ")])
        );
        assert_eq!(
            split_reading(&u16s("生まれ変わっ"), &u16s("ウマレカワッ")),
            Some(vec![u16s("う"), u16s("か")])
        );
        assert_eq!(
            split_reading(&u16s("一人"), &u16s("ヒトリ")),
            Some(vec![u16s("ひとり")])
        );
        assert_eq!(
            split_reading(&u16s("気持ち"), &u16s("きもち")),
            Some(vec![u16s("きも")])
        );
        assert_eq!(
            split_reading(&u16s("お母さん"), &u16s("オカアサン")),
            Some(vec![u16s("かあ")])
        );
        assert_eq!(
            split_reading(&u16s("日ノ出"), &u16s("ヒノデ")),
            Some(vec![u16s("ひ"), u16s("で")])
        );
        assert_eq!(split_reading(&u16s("春は来"), &u16s("ハルワキ")), None);
        assert_eq!(split_reading(&u16s("夢"), &u16s("")), None);
    }

    // parity: Furigana.ASplitOfManyKanjiAndKanaIsQuick
    #[test]
    fn a_split_of_many_kanji_and_kana_is_quick() {
        let mut surface = Vec::new();
        let mut reading = Vec::new();
        let ka = u16s("漢あ");
        let aaa = u16s("あああ");
        for _ in 0..16 {
            surface.extend_from_slice(&ka);
            reading.extend_from_slice(&aaa);
        }
        let mut bad = reading.clone();
        bad.extend_from_slice(&u16s("い"));
        assert_eq!(split_reading(&surface, &bad), None);
        let parts = split_reading(&surface, &reading).expect("split exists");
        assert_eq!(parts.len(), 16);
        assert_eq!(parts[0], u16s("あ"));
        assert_eq!(parts[15], u16s("あああああああああああああああああ"));

        for _ in 0..3000 {
            surface.extend_from_slice(&ka);
            reading.extend_from_slice(&aaa);
        }
        let mut bad_big = reading;
        bad_big.extend_from_slice(&u16s("い"));
        assert_eq!(split_reading(&surface, &bad_big), None);
    }

    // parity: Furigana.RunsOfALinesText
    #[test]
    fn runs_of_a_lines_text() {
        let analyze = dictionary(vec![
            ("永遠", "エイエン"),
            ("に", "ニ"),
            ("続く", "ツヅク"),
            ("夢", "ユメ"),
            ("を", "ヲ"),
            ("見", "ミ"),
        ]);
        let text = u16s("{\\k20}永遠{\\k10}に{\\k30}続く\\N夢を{\\k5}見");
        let runs = suggest_readings(&text, Some(&analyze));
        assert_eq!(runs.len(), 4);
        assert_eq!(
            runs[0],
            run(
                find_subslice(&text, &u16s("永遠"), 0).unwrap(),
                "永遠",
                "えいえん",
                None
            )
        );
        assert_eq!(
            runs[1],
            run(
                find_subslice(&text, &u16s("続"), 0).unwrap(),
                "続",
                "つづ",
                None
            )
        );
        assert_eq!(
            runs[2],
            run(
                find_subslice(&text, &u16s("夢"), 0).unwrap(),
                "夢",
                "ゆめ",
                None
            )
        );
        assert_eq!(
            runs[3],
            run(
                find_subslice(&text, &u16s("見"), 0).unwrap(),
                "見",
                "み",
                None
            )
        );
        assert_eq!(&text[runs[1].begin..runs[1].end], u16s("続").as_slice());
    }

    // parity: Furigana.LineBreaksEndAPiece
    #[test]
    fn line_breaks_end_a_piece() {
        let pieces: RefCell<Vec<Vec<u16>>> = RefCell::new(Vec::new());
        let analyze = |piece: &[u16]| {
            pieces.borrow_mut().push(piece.to_vec());
            Vec::new()
        };
        suggest_readings(&u16s("二\\N人\\h三\\n四{\\b1}五"), Some(&analyze));
        assert_eq!(
            *pieces.borrow(),
            vec![u16s("二"), u16s("人"), u16s("三"), u16s("四"), u16s("五")]
        );
        pieces.borrow_mut().clear();
        suggest_readings(&u16s("かな\\N{漢"), Some(&analyze));
        assert_eq!(*pieces.borrow(), vec![u16s("{漢")]);
    }

    // parity: Furigana.AWordWithoutAReadingOrASplit
    #[test]
    fn a_word_without_a_reading_or_a_split() {
        let analyze = dictionary(vec![("春は来", "ハルワキ"), ("お春は", "オハルワ")]);
        let runs = suggest_readings(&u16s("魑魅"), Some(&analyze));
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0], run(0, "魑", "", None));
        assert_eq!(runs[1], run(1, "魅", "", None));

        let runs = suggest_readings(&u16s("春は来"), Some(&analyze));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0], run(0, "春は来", "はるわき", None));

        let runs = suggest_readings(&u16s("お春は"), Some(&analyze));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0], run(1, "春", "はるわ", None));
    }

    // parity: Furigana.AKanjiOutsideTheBasicPlane
    #[test]
    fn a_kanji_outside_the_basic_plane() {
        let analyze = dictionary(vec![("𠮟る", "シカル")]);
        let runs = suggest_readings(&u16s("𠮟る"), Some(&analyze));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0], run(0, "𠮟", "しか", None));
        assert_eq!(runs[0].end, 2);
    }

    // parity: Furigana.NoAnalyserNoRuns
    #[test]
    fn no_analyser_no_runs() {
        assert!(suggest_readings(&u16s("漢字"), None).is_empty());
    }

    // parity: Furigana.ATypedReadingIsNeverReplaced
    #[test]
    fn a_typed_reading_is_never_replaced() {
        let analyze = dictionary(vec![
            ("永遠", "エイエン"),
            ("夢", "ユメ"),
            ("運命", "ウンメイ"),
        ]);
        let mut runs = suggest_readings(&u16s("永遠の夢"), Some(&analyze));
        assert_eq!(runs.len(), 2);
        runs[0].typed = Some(u16s("とわ"));
        assert_eq!(runs[0].reading(), u16s("とわ").as_slice());
        assert_eq!(runs[1].reading(), u16s("ゆめ").as_slice());

        let mut again = keep_typed_readings(
            suggest_readings(&u16s("運命と永遠の夢"), Some(&analyze)),
            &runs,
        );
        assert_eq!(again.len(), 3);
        assert_eq!(again[0], run(0, "運命", "うんめい", None));
        assert_eq!(again[1], run(3, "永遠", "えいえん", Some("とわ")));
        assert_eq!(again[1].reading(), u16s("とわ").as_slice());
        assert_eq!(again[2], run(6, "夢", "ゆめ", None));

        again[2].typed = Some(Vec::new());
        again = keep_typed_readings(
            suggest_readings(&u16s("運命と永遠の夢"), Some(&analyze)),
            &again,
        );
        assert!(again[2].reading().is_empty());

        again = keep_typed_readings(suggest_readings(&u16s("運命の夢"), Some(&analyze)), &again);
        assert_eq!(again.len(), 2);
        assert_eq!(again[1], run(3, "夢", "ゆめ", Some("")));

        again = keep_typed_readings(
            suggest_readings(&u16s("運命の夢と永遠"), Some(&analyze)),
            &again,
        );
        assert_eq!(again.len(), 3);
        assert_eq!(again[1], run(3, "夢", "ゆめ", Some("")));
        assert_eq!(again[2], run(5, "永遠", "えいえん", None));
    }

    // parity: Furigana.Morae
    #[test]
    fn morae_splits_kana_into_morae() {
        assert_eq!(morae(&u16s("きょう")), vec![u16s("きょ"), u16s("う")]);
        assert_eq!(
            morae(&u16s("がっこう")),
            vec![u16s("が"), u16s("っ"), u16s("こ"), u16s("う")]
        );
        assert_eq!(
            morae(&u16s("らーめん")),
            vec![u16s("ら"), u16s("ー"), u16s("め"), u16s("ん")]
        );
        assert_eq!(
            morae(&u16s("ふぁいと")),
            vec![u16s("ふぁ"), u16s("い"), u16s("と")]
        );
        assert_eq!(morae(&u16s("ゃあ")), vec![u16s("ゃ"), u16s("あ")]);
        assert!(morae(&[]).is_empty());
    }

    // parity: Furigana.TheStockFuriganaSyntax
    #[test]
    fn the_stock_furigana_syntax() {
        let mut text = Vec::new();
        for (base, reading, br) in [
            ("中", "ちゅう", 0u16),
            ("国", "ごく", 0u16),
            ("魂", "たましい", b'!' as u16),
        ] {
            for syllable in run_syllables(&u16s(base), &morae(&u16s(reading)), br) {
                text.extend_from_slice(&u16s("{\\k10}"));
                text.extend_from_slice(&syllable_text(&syllable));
            }
        }
        assert_eq!(
            text,
            u16s(
                "{\\k10}中|ちゅ{\\k10}#|う{\\k10}国|ご{\\k10}#|く{\\k10}魂|!た{\\k10}#|ま{\\k10}#|し{\\k10}#|い"
            )
        );

        assert_eq!(
            syllable_text(&run_syllables(&u16s("永遠"), &[u16s("とわ")], 0)[0]),
            u16s("永遠|とわ")
        );
        let bare = run_syllables(&u16s("魑"), &[], 0);
        assert_eq!(bare.len(), 1);
        assert_eq!(syllable_text(&bare[0]), u16s("魑"));
        assert_eq!(
            syllable_text(&FuriganaSyllable {
                base: u16s("夢"),
                reading: Vec::new(),
                sequence_break: b'!' as u16,
            }),
            u16s("夢")
        );
    }

    // parity: Furigana.SyllablesReadBack
    #[test]
    fn syllables_read_back() {
        assert_eq!(
            parse_syllable(&u16s("魂|!た")),
            FuriganaSyllable {
                base: u16s("魂"),
                reading: u16s("た"),
                sequence_break: b'!' as u16,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("中|<ちゅ")),
            FuriganaSyllable {
                base: u16s("中"),
                reading: u16s("ちゅ"),
                sequence_break: b'<' as u16,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("#|う")),
            FuriganaSyllable {
                base: u16s("#"),
                reading: u16s("う"),
                sequence_break: 0,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("魂｜！た")),
            FuriganaSyllable {
                base: u16s("魂"),
                reading: u16s("た"),
                sequence_break: b'!' as u16,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("＃｜う")),
            FuriganaSyllable {
                base: u16s("#"),
                reading: u16s("う"),
                sequence_break: 0,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("国｜＜ご")),
            FuriganaSyllable {
                base: u16s("国"),
                reading: u16s("ご"),
                sequence_break: b'<' as u16,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("好き！")),
            FuriganaSyllable {
                base: u16s("好き！"),
                reading: Vec::new(),
                sequence_break: 0,
            }
        );
        assert_eq!(
            parse_syllable(&u16s("#")),
            FuriganaSyllable {
                base: u16s("#"),
                reading: Vec::new(),
                sequence_break: 0,
            }
        );
        for text in ["中|ちゅ", "#|う", "魂|!た", "夢"] {
            assert_eq!(syllable_text(&parse_syllable(&u16s(text))), u16s(text));
        }
    }
}
