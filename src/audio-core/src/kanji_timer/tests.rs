use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hikari_ass::{SaveOptions, encode_ass, extradata_value, load_ass};
use hikari_document::{DocumentSession, LineId, SubtitleDocument};

use super::*;
use crate::kana::{is_kana, kana_readings, romaji_to_hiragana};
use crate::karaoke_split::ascii_space;

fn u(utf8: &str) -> Vec<u16> {
    utf8.encode_utf16().collect()
}

fn s(text: &[u16]) -> String {
    String::from_utf16_lossy(text)
}

fn classes() -> KaraokeCharClass {
    KaraokeCharClass {
        space: Some(Arc::new(|ch| ch == 0x3000 || ascii_space(ch))),
        ..KaraokeCharClass::default()
    }
}

fn groups_str(gs: &[KanjiGroup]) -> String {
    let mut out = String::new();
    for g in gs {
        out.push_str(&format!("{}:{} ", g.syllables, g.characters));
    }
    out
}

const KIMI: &str =
    "{\\k18}ki{\\k22}mi {\\k30}no {\\k20}ko{\\k25}e {\\k35}ga {\\k22}ki{\\k18}ko{\\k20}e{\\k60}ru";
const KIMI_KANJI: &str = "君の声が聞こえる";
const KIMI_OUT: &str = "{\\k40}君{\\k30}の{\\k45}声{\\k35}が{\\k22}聞{\\k18}こ{\\k20}え{\\k60}る";

const GEDOU: &str = "{\\k15}ge{\\k16}dou {\\k13}kou{\\k9}ge{\\k7}ki, {\\k6}fu{\\k9}sho{\\k9}ku {\\k12}kou{\\k12}ge{\\k7}ki";
const GEDOU_KANJI: &str = "外道攻撃、腐蝕攻撃";
const GEDOU_MULTI: &str =
    "{\\k15}外{\\k16}道{\\k13}攻{\\k9}撃、{\\k7}#{\\k6}腐{\\k9}#{\\k9}#{\\k12}蝕{\\k12}攻{\\k7}撃";
const GEDOU_GROUPS: &[KanjiGroup] = &[
    KanjiGroup {
        syllables: 1,
        characters: 1,
    },
    KanjiGroup {
        syllables: 1,
        characters: 1,
    },
    KanjiGroup {
        syllables: 1,
        characters: 1,
    },
    KanjiGroup {
        syllables: 2,
        characters: 2,
    },
    KanjiGroup {
        syllables: 3,
        characters: 1,
    },
    KanjiGroup {
        syllables: 1,
        characters: 1,
    },
    KanjiGroup {
        syllables: 1,
        characters: 1,
    },
    KanjiGroup {
        syllables: 1,
        characters: 1,
    },
];

fn total(text: &[u16]) -> i32 {
    kanji_syllables(text, 0, 0).iter().map(|syl| syl.cs).sum()
}

fn line(id: u64, text: &str, start_ms: i32, end_ms: i32) -> KanjiTimerLine {
    KanjiTimerLine {
        id: LineId(id),
        text: u(text),
        start_ms,
        end_ms,
        skipped: false,
    }
}

fn dictionary(utf8: &[(&str, &str)]) -> OwnedReadingAnalyzer {
    let words: Vec<(Vec<u16>, Vec<u16>)> = utf8.iter().map(|(k, v)| (u(k), u(v))).collect();
    Arc::new(move |text: &[u16]| {
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let mut best = 0usize;
            let mut reading: Option<&[u16]> = None;
            for (surface, kana) in &words {
                if surface.len() > best && text[i..].starts_with(surface) {
                    best = surface.len();
                    reading = Some(kana.as_slice());
                }
            }
            let take = if best > 0 { best } else { 1 };
            out.push(ReadingWord {
                surface: text[i..i + take].to_vec(),
                reading: reading.map_or_else(Vec::new, |r| r.to_vec()),
            });
            i += take;
        }
        out
    })
}

fn unidic() -> OwnedReadingAnalyzer {
    dictionary(&[
        ("君", "キミ"),
        ("声", "コエ"),
        ("聞こえる", "キコエル"),
        ("永遠", "エイエン"),
        ("愛", "アイ"),
        ("二人", "フタリ"),
    ])
}

fn readings_str(timer: &KanjiTimer) -> String {
    let mut out = String::new();
    let v = timer.view().expect("view");
    for r in &v.readings {
        let mut base = Vec::new();
        for unit in &v.kanji.units[r.begin..r.end] {
            base.extend_from_slice(&unit.text);
        }
        out.push_str(&s(&base));
        out.push('|');
        out.push_str(&s(r.reading()));
        if r.sung {
            out.push('*');
        }
        out.push(' ');
    }
    out
}

fn furigana_timer(romaji: &str, kanji: &str, multi: bool) -> KanjiTimer {
    let mut timer = KanjiTimer::new(classes());
    timer.set_furigana(true);
    timer.set_multi(multi);
    timer.set_dictionary(Some(unidic()));
    timer.set_lines(
        vec![line(1, romaji, 0, 3000)],
        vec![line(2, kanji, 0, 3000)],
    );
    timer
}

const SPACES: &[&str] = &[" ", "\u{3000}", "\u{00A0}", "\t", "\\h", "\\N", "\\n"];

const SKIP_SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 360

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Romaji,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,8,10,10,10,1
Style: Kanji,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Romaji,,0,0,0,,{\\k50}yu{\\k50}me
Dialogue: 0,0:00:00.00,0:00:00.00,Kanji,,0,0,0,,夢
Dialogue: 0,0:00:02.00,0:00:03.00,Romaji,,0,0,0,,{\\k50}ho{\\k50}shi
Dialogue: 0,0:00:00.00,0:00:00.00,Kanji,,0,0,0,,星
";

fn open_script(script: &str) -> DocumentSession {
    DocumentSession::new(
        SubtitleDocument::new(load_ass(script.as_bytes()).document),
        false,
    )
}

fn saved_text(session: &DocumentSession) -> String {
    let bytes = encode_ass(session.document().parts(), SaveOptions::default());
    String::from_utf8(bytes).expect("utf8")
}

fn timer_on(session: &DocumentSession) -> KanjiTimer {
    let mut timer = KanjiTimer::new(classes());
    let (romaji, kanji) = kanji_timer_lines(session.document(), b"Romaji", b"Kanji");
    timer.set_lines(romaji, kanji);
    timer
}

fn skip_mark(session: &DocumentSession, row: usize) -> Option<Vec<u8>> {
    let line = session.document().lines().nth(row)?;
    extradata_value(&line.extra, KANJI_SKIP_KEY).map(|v| v.to_vec())
}

fn skipped_and_applied() -> DocumentSession {
    let mut session = open_script(SKIP_SCRIPT);
    let mut timer = timer_on(&session);
    assert!(timer.skip_romaji());
    let line0 = session.document().lines().next().unwrap().id;
    assert_eq!(timer.pending_skips(), vec![(line0, true)]);
    apply_kanji_timer(&timer, &mut session).expect("apply");
    timer.applied();
    assert!(!timer.has_pending());
    assert_eq!(timer.pairs().len(), 3);
    session
}

fn extradata_fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/aegisub-extradata")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

// parity: Kana.ReadingsLongestKanaFirstWithTheVariants
#[test]
fn kana_readings_longest_kana_first_with_the_variants() {
    let readings = kana_readings(&u("しゃべる"));
    assert!(readings.len() >= 4);
    assert_eq!(readings[0].length, 2);
    assert_eq!(s(&readings[0].romaji), "sha");
    assert_eq!(s(&readings[1].romaji), "sya");
    assert_eq!(readings[2].length, 1);
    assert_eq!(s(&readings[2].romaji), "shi");
    assert_eq!(s(&kana_readings(&u("キ"))[0].romaji), "ki");
    let ha: Vec<String> = kana_readings(&u("は"))
        .iter()
        .map(|r| s(&r.romaji))
        .collect();
    assert_eq!(ha, vec!["ha", "wa"]);
    assert!(kana_readings(&u("漢")).is_empty());
}

// parity: Kana.SmallTsuReadsAsTheNextConsonantAndTheLongMarkAsAVowel
#[test]
fn kana_small_tsu_reads_as_the_next_consonant_and_the_long_mark_as_a_vowel() {
    let tsu = kana_readings(&u("っか"));
    assert_eq!(tsu.len(), 1);
    assert_eq!(s(&tsu[0].romaji), "k");
    assert_eq!(s(&kana_readings(&u("っち"))[0].romaji), "t");
    assert!(kana_readings(&u("っ")).len() > 5);
    assert_eq!(kana_readings(&u("ー")).len(), 5);
    assert!(is_kana('ー' as u32));
    assert!(!is_kana('君' as u32));
}

// parity: Kana.RomajiToHiragana
#[test]
fn kana_romaji_to_hiragana() {
    assert_eq!(s(&romaji_to_hiragana(&u("kikoeru")).unwrap()), "きこえる");
    assert_eq!(
        s(&romaji_to_hiragana(&u("Issho ni")).unwrap()),
        "いっしょに"
    );
    assert_eq!(s(&romaji_to_hiragana(&u("kanji")).unwrap()), "かんじ");
    assert_eq!(s(&romaji_to_hiragana(&u("matchi")).unwrap()), "まっち");
    assert_eq!(s(&romaji_to_hiragana(&u("kon'ya")).unwrap()), "こんや");
    assert_eq!(s(&romaji_to_hiragana(&u("wo")).unwrap()), "を");
    assert_eq!(s(&romaji_to_hiragana(&u("tōi")).unwrap()), "とい");
    assert!(romaji_to_hiragana(&u("love")).is_none());
    assert!(romaji_to_hiragana(&u("")).is_none());
}

// parity: KanjiTimer.KaraokeTags
#[test]
fn karaoke_tags() {
    assert!(has_karaoke_tags(&u("{\\k10}a")));
    assert!(has_karaoke_tags(&u("{\\i1\\kf5}a")));
    assert!(has_karaoke_tags(&u("{\\K12}a")));
    assert!(has_karaoke_tags(&u("{\\ko7}a")));
    assert!(!has_karaoke_tags(&u("{\\kt10}a")));
    assert!(!has_karaoke_tags(&u("\\k10 a")));
    assert!(!has_karaoke_tags(&u("plain")));
}

// parity: KanjiTimer.SyllablesAreKa1sWithTheirTimeAndTag
#[test]
fn syllables_are_ka1s_with_their_time_and_tag() {
    let syls = kanji_syllables(&u("{\\k18}ki{\\kf22}mi {\\ko30}no"), 1000, 2000);
    assert_eq!(syls.len(), 3);
    assert_eq!(s(&syls[0].text), "ki");
    assert_eq!(s(&syls[1].text), "mi ");
    assert_eq!(syls[1].cs, 22);
    assert_eq!(s(&syls[1].tag), "kf");
    assert_eq!(s(&syls[2].tag), "ko");
    assert_eq!(total(&u(KIMI)), 270);
}

// parity: KanjiTimer.KanjiTextDropsItsKaraokeTagsOnly
#[test]
fn kanji_text_drops_its_karaoke_tags_only() {
    let k = kanji_text(&u("{\\i1\\k10}星{\\k20}を\\N数"));
    assert_eq!(s(&k.text), "{\\i1}星を\\N数");
    assert_eq!(k.units.len(), 3);
    assert_eq!(s(&k.units[0].text), "星");
    assert_eq!(k.units[0].begin, 5);
    assert_eq!(s(&k.units[2].text), "数");
    assert_eq!(s(&kanji_text(&u("{\\kt5}a")).text), "{\\kt5}a");
}

// parity: KanjiTimer.ARowKeepsTheSpacesBetweenWords
#[test]
fn a_row_keeps_the_spaces_between_words() {
    assert_eq!(
        s(&kanji_row_text(&u(
            "{\\k30}yu{\\k30}me {\\k20}wo {\\k30}mi{\\k20}te {\\k30}i{\\k40}ta"
        ))),
        "yume wo mite ita"
    );
    assert_eq!(
        s(&kanji_row_text(&u(
            "{\\kf30}ho{\\kf25}shi{\\i1} {\\kf30}wo"
        ))),
        "hoshi wo"
    );
    assert_eq!(
        s(&kanji_row_text(&u("{\\k10}la\\N{\\k10}la\\h{\\k10}la"))),
        "la la la"
    );
    assert_eq!(
        s(&kanji_row_text(&u("{\\k10}la  \u{3000}{\\k10}la"))),
        "la la"
    );
    assert_eq!(s(&kanji_row_text(&u("{\\i1}星を\\N数えて"))), "星を 数えて");
    assert_eq!(s(&kanji_row_text(&u("夢を見ていた"))), "夢を見ていた");
    assert_eq!(s(&kanji_row_text(&u(" {\\k10}la "))), "la");
}

// parity: KanjiTimer.SuggestsTheWholeLineAsAegisubWould
#[test]
fn suggests_the_whole_line_as_aegisub_would() {
    let syls = kanji_syllables(&u(KIMI), 0, 0);
    let kanji = kanji_text(&u(KIMI_KANJI));
    let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
    assert_eq!(groups_str(&sug.groups), "2:1 1:1 2:1 1:1 1:1 1:1 1:1 1:1 ");
    assert!(sug.clean);
    assert_eq!(
        s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
        KIMI_OUT
    );
}

// parity: KanjiTimer.AKanjiReadingSeveralKanaAndADoubleConsonant
#[test]
fn a_kanji_reading_several_kana_and_a_double_consonant() {
    let syls = kanji_syllables(&u("{\\k20}i{\\k10}s{\\k30}sho {\\k40}ni"), 0, 0);
    let sug = suggest_groups(&syls, 0, &kanji_text(&u("一緒に")), 0, &classes());
    assert_eq!(groups_str(&sug.groups), "2:1 1:1 1:1 ");
    let kana = suggest_groups(&syls, 0, &kanji_text(&u("いっしょに")), 0, &classes());
    assert_eq!(groups_str(&kana.groups), "1:1 1:1 1:2 1:1 ");
    assert!(kana.clean);
}

// parity: KanjiTimer.RunningOutOfKanjiIsACheck
#[test]
fn running_out_of_kanji_is_a_check() {
    let syls = kanji_syllables(
        &u("{\\k30}ho{\\k25}shi {\\k30}wo {\\k20}ka{\\k22}zo{\\k18}e{\\k40}te {\\k55}yo"),
        0,
        0,
    );
    let sug = suggest_groups(&syls, 0, &kanji_text(&u("星を数えて")), 0, &classes());
    assert_eq!(groups_str(&sug.groups), "2:1 1:1 2:1 1:1 2:1 ");
    assert!(!sug.clean);
    let left = suggest_groups(
        &kanji_syllables(&u("{\\k50}yu{\\k50}me"), 0, 0),
        0,
        &kanji_text(&u("ゆめを")),
        0,
        &classes(),
    );
    assert_eq!(groups_str(&left.groups), "1:1 1:1 ");
    assert!(!left.clean);
    assert!(
        suggest_groups(
            &kanji_syllables(&u("{\\k50}yu{\\k50}me"), 0, 0),
            0,
            &kanji_text(&u("夢")),
            0,
            &classes()
        )
        .clean
    );
}

// parity: KanjiTimer.ALineBreakInASyllableIsASpace
#[test]
fn a_line_break_in_a_syllable_is_a_space() {
    for esc in ["\\N", "\\n", "\\h"] {
        let syls = kanji_syllables(&u(&format!("{{\\k10}}a{esc}{{\\k20}}b")), 0, 0);
        let kanji = kanji_text(&u(&format!("a{esc}b")));
        let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
        assert_eq!(groups_str(&sug.groups), "1:1 1:1 ", "{esc}");
        assert!(sug.clean, "{esc}");
        assert_eq!(
            s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
            format!("{{\\k10}}a{esc}{{\\k20}}b"),
            "{esc}"
        );
    }
}

// parity: KanjiTimer.AnApostrophizedNIsReadWhole
#[test]
fn an_apostrophized_n_is_read_whole() {
    let syls = kanji_syllables(&u("{\\k10}n'{\\k20}a"), 0, 0);
    let kanji = kanji_text(&u("んあ"));
    let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
    assert_eq!(groups_str(&sug.groups), "1:1 1:1 ");
    assert!(sug.clean);
    assert_eq!(
        s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
        "{\\k10}ん{\\k20}あ"
    );
}

// parity: KanjiTimer.ABlankSyllableWithinAReadingIsInItsGroup
#[test]
fn a_blank_syllable_within_a_reading_is_in_its_group() {
    let syls = kanji_syllables(&u("{\\k10}ki{\\k5}{\\k20}mi{\\k30}no"), 0, 0);
    let kanji = kanji_text(&u("君の"));
    let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
    assert_eq!(groups_str(&sug.groups), "3:1 1:1 ");
    assert_eq!(
        s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
        "{\\k35}君{\\k30}の"
    );
    let next = kanji_syllables(&u("{\\k10}ki{\\k5}{\\k30}no"), 0, 0);
    assert_eq!(
        groups_str(&suggest_groups(&next, 0, &kanji, 0, &classes()).groups),
        "2:1 1:1 "
    );
}

// parity: KanjiTimer.OutputKeepsTheTagLettersAndTheLinesOwnTags
#[test]
fn output_keeps_the_tag_letters_and_the_lines_own_tags() {
    let syls = kanji_syllables(&u("{\\kf30}ho{\\kf25}shi {\\kf30}wo {\\kf55}yo"), 0, 0);
    let kanji = kanji_text(&u("{\\i1\\k99}星を{\\b1}"));
    assert_eq!(
        s(&kanji_output(
            &syls,
            &kanji,
            &[
                KanjiGroup {
                    syllables: 2,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 0
                },
            ],
            false,
            None,
        )),
        "{\\i1\\kf55}星{\\kf30}を{\\b1\\kf55}"
    );
    assert_eq!(
        s(&kanji_output(
            &syls,
            &kanji,
            &[
                KanjiGroup {
                    syllables: 2,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 0
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 1
                },
            ],
            false,
            None,
        )),
        "{\\i1\\kf55}星{\\kf30}{\\kf55}を{\\b1}"
    );
}

// parity: KanjiTimer.LeftoverKanjiJoinTheLastGroup
#[test]
fn leftover_kanji_join_the_last_group() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![line(1, "{\\k50}yu{\\k50}me", 0, 1000)],
        vec![line(2, "ゆめを", 0, 1000)],
    );
    assert_eq!(timer.current(), 0);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Check);
    assert!(timer.accept_line());
    let pending = timer.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(s(&pending[0].1), "{\\k50}ゆ{\\k50}めを");
}

// parity: KanjiTimer.PairsByTimeWithLinesLeftAlone
#[test]
fn pairs_by_time_with_lines_left_alone() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![
            line(1, "{\\k50}yu{\\k50}me", 0, 1000),
            line(3, "{\\k50}la {\\k50}la", 1000, 2000),
            line(5, "{\\k50}ho{\\k50}shi", 2000, 3000),
        ],
        vec![
            line(2, "夢", 0, 1000),
            line(6, "星", 2010, 3000),
            line(7, "（間奏）", 3000, 4000),
        ],
    );
    let pairs = timer.pairs();
    assert_eq!(pairs.len(), 4);
    assert_eq!(pairs[0].kanji.as_ref().unwrap().id.0, 2);
    assert_eq!(pairs[1].status, KanjiTimerStatus::NoKanji);
    assert_eq!(pairs[2].romaji.as_ref().unwrap().id.0, 5);
    assert_eq!(pairs[2].kanji.as_ref().unwrap().id.0, 6);
    assert_eq!(pairs[3].status, KanjiTimerStatus::NoRomaji);
}

// parity: KanjiTimer.ALineWithinItsPartnerStaysPaired
#[test]
fn a_line_within_its_partner_stays_paired() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![
            line(1, "{\\k50}yu{\\k50}me", 0, 1000),
            line(3, "{\\k100}ho{\\k100}shi", 1000, 3000),
        ],
        vec![line(2, "夢", 0, 3000), line(4, "星", 1000, 3000)],
    );
    let pairs = timer.pairs();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].romaji.as_ref().unwrap().id.0, 1);
    assert_eq!(pairs[0].kanji.as_ref().unwrap().id.0, 2);
    assert_eq!(pairs[1].romaji.as_ref().unwrap().id.0, 3);
    assert_eq!(pairs[1].kanji.as_ref().unwrap().id.0, 4);
    timer.set_lines(
        vec![
            line(1, "{\\k50}la{\\k50}la", 0, 1000),
            line(3, "{\\k100}ho{\\k100}shi", 1000, 3000),
        ],
        vec![line(2, "星", 900, 3000)],
    );
    assert_eq!(timer.pairs().len(), 2);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::NoKanji);
    assert_eq!(timer.pairs()[1].romaji.as_ref().unwrap().id.0, 3);
}

// parity: KanjiTimer.AFirstGroupThatRanOutIsACheck
#[test]
fn a_first_group_that_ran_out_is_a_check() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![line(1, "{\\k10}a{\\k20}b", 0, 300)],
        vec![line(2, "a", 0, 300)],
    );
    assert_eq!(timer.pairs().len(), 1);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Check);
    assert_eq!(timer.accept_all_suggestions(), 0);
    assert!(timer.pending().is_empty());
}

// parity: KanjiTimer.ManyLinesPairQuickly
#[test]
fn many_lines_pair_quickly() {
    let mut romaji = Vec::with_capacity(20_000);
    let mut kanji = Vec::with_capacity(20_000);
    for i in 0..20_000i32 {
        romaji.push(line((2 * i + 1) as u64, "{\\k10}a", i * 100, i * 100 + 50));
        kanji.push(line((2 * i + 2) as u64, "あ", i * 100 + 50, i * 100 + 100));
    }
    let mut timer = KanjiTimer::new(classes());
    let start = Instant::now();
    timer.set_lines(romaji, kanji);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(timer.pairs().len(), 20_000);
    assert_eq!(timer.pairs()[1].kanji.as_ref().unwrap().id.0, 4);
}

// parity: KanjiTimer.PairsByOrderWithoutAnyOverlap
#[test]
fn pairs_by_order_without_any_overlap() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![
            line(1, "{\\k50}yu{\\k50}me", 0, 1000),
            line(3, "{\\k50}ho{\\k50}shi", 2000, 3000),
        ],
        vec![line(2, "夢", 0, 0), line(4, "星", 0, 0)],
    );
    assert_eq!(timer.pairs().len(), 2);
    assert_eq!(timer.pairs()[1].kanji.as_ref().unwrap().id.0, 4);
    assert!(timer.skip_romaji());
    assert_eq!(timer.pairs().len(), 3);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::NoKanji);
    assert_eq!(timer.pairs()[1].romaji.as_ref().unwrap().id.0, 3);
    assert_eq!(timer.pairs()[1].kanji.as_ref().unwrap().id.0, 2);
    assert_eq!(timer.current(), 1);
    assert!(timer.undo());
    assert_eq!(timer.pairs().len(), 2);
}

// parity: KanjiTimer.KeysLinkUnlinkAndAccept
#[test]
fn keys_link_unlink_and_accept() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_suggest(false);
    timer.set_lines(
        vec![line(1, KIMI, 0, 2700)],
        vec![line(2, KIMI_KANJI, 0, 2700)],
    );
    let v = timer.view().expect("view");
    assert_eq!(
        v.selection,
        KanjiGroup {
            syllables: 1,
            characters: 1
        }
    );
    assert!(!v.can_accept);
    assert!(timer.grow_syllables());
    assert!(timer.enter());
    assert!(timer.enter());
    assert!(timer.grow_syllables());
    assert!(timer.enter());
    assert_eq!(groups_str(&timer.view().unwrap().linked), "2:1 1:1 2:1 ");
    assert!(timer.unlink());
    assert_eq!(
        timer.view().unwrap().selection,
        KanjiGroup {
            syllables: 2,
            characters: 1
        }
    );
    assert!(timer.shrink_characters());
    assert!(!timer.shrink_characters());
    assert!(timer.grow_characters());
    for _ in 0..6 {
        assert!(timer.enter());
    }
    assert!(timer.enter());
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Done);
    assert_eq!(timer.pending().len(), 1);
    assert_eq!(s(&timer.pending()[0].1), KIMI_OUT);
}

// parity: KanjiTimer.AcceptLineTakesTheSuggestionAndUndoRedo
#[test]
fn accept_line_takes_the_suggestion_and_undo_redo() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![
            line(1, KIMI, 0, 2700),
            line(3, "{\\k50}yu{\\k50}me", 3000, 4000),
        ],
        vec![line(2, KIMI_KANJI, 0, 2700), line(4, "夢", 3000, 4000)],
    );
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Suggested);
    assert!(timer.view().unwrap().can_accept);
    assert_eq!(s(timer.view().unwrap().output.as_ref().unwrap()), KIMI_OUT);
    assert!(timer.accept_line());
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Done);
    assert_eq!(timer.current(), 1);
    assert!(timer.undo());
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Suggested);
    assert_eq!(timer.current(), 0);
    assert!(timer.redo());
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Done);
    assert!(timer.previous());
    assert_eq!(timer.view().unwrap().linked.len(), 8);
    assert!(timer.unlink());
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Suggested);
}

// parity: KanjiTimer.UndoKeepsWhatEachStepChanged
#[test]
fn undo_keeps_what_each_step_changed() {
    let mut romaji = Vec::with_capacity(2000);
    let mut kanji = Vec::with_capacity(2000);
    for i in 0..2000i32 {
        romaji.push(line(
            (2 * i + 1) as u64,
            "{\\k10}ka{\\k10}na",
            i * 100,
            i * 100 + 50,
        ));
        kanji.push(line(
            (2 * i + 2) as u64,
            "かな",
            i * 100 + 50,
            i * 100 + 100,
        ));
    }
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(romaji, kanji);
    for _ in 0..300 {
        assert!(timer.grow_syllables());
        assert!(timer.shrink_syllables());
    }
    let mut undone = 0;
    while timer.undo() {
        undone += 1;
    }
    assert_eq!(undone, 500);
    assert_eq!(groups_str(&[timer.view().unwrap().selection]), "1:1 ");
    while timer.redo() {}
    assert_eq!(groups_str(&[timer.view().unwrap().selection]), "1:1 ");
    assert!(timer.choose(1));
    assert!(timer.link());
    assert!(timer.undo());
    assert_eq!(timer.current(), 1);
    assert!(timer.view().unwrap().linked.is_empty());
    assert!(timer.undo());
    assert_eq!(timer.current(), 0);
    assert!(timer.redo());
    assert!(timer.redo());
    assert_eq!(timer.current(), 1);
    assert_eq!(timer.view().unwrap().linked.len(), 1);
}

// parity: KanjiTimer.ClicksEndTheGroupOrReopenALinkedOne
#[test]
fn clicks_end_the_group_or_reopen_a_linked_one() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![line(1, KIMI, 0, 2700)],
        vec![line(2, KIMI_KANJI, 0, 2700)],
    );
    assert!(timer.link());
    assert!(timer.link());
    assert!(timer.click_character(3));
    assert_eq!(
        timer.view().unwrap().selection,
        KanjiGroup {
            syllables: 2,
            characters: 2
        }
    );
    assert!(timer.click_syllable(5));
    assert_eq!(
        timer.view().unwrap().selection,
        KanjiGroup {
            syllables: 3,
            characters: 2
        }
    );
    assert!(timer.click_character(0));
    assert!(timer.view().unwrap().linked.is_empty());
    assert_eq!(
        timer.view().unwrap().selection,
        KanjiGroup {
            syllables: 2,
            characters: 1
        }
    );
}

// parity: KanjiTimer.AcceptAllTakesTheCleanSuggestionsAndApplyMarksThem
#[test]
fn accept_all_takes_the_clean_suggestions_and_apply_marks_them() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_lines(
        vec![
            line(1, KIMI, 0, 2700),
            line(3, "{\\k50}yu{\\k50}me", 3000, 4000),
        ],
        vec![line(2, KIMI_KANJI, 0, 2700), line(4, "ゆめを", 3000, 4000)],
    );
    assert_eq!(timer.pairs()[1].status, KanjiTimerStatus::Check);
    assert_eq!(timer.accept_all_suggestions(), 1);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Done);
    assert_eq!(timer.pairs()[1].status, KanjiTimerStatus::Check);
    assert_eq!(timer.current(), 1);
    let pending = timer.pending();
    assert_eq!(pending.len(), 1);
    timer.applied();
    timer.set_lines(
        vec![
            line(1, KIMI, 0, 2700),
            line(3, "{\\k50}yu{\\k50}me", 3000, 4000),
        ],
        vec![line(2, KIMI_OUT, 0, 2700), line(4, "ゆめを", 3000, 4000)],
    );
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Applied);
    assert!(timer.pending().is_empty());
    timer.set_lines(
        vec![
            line(1, KIMI, 0, 2700),
            line(3, "{\\k50}yu{\\k50}me", 3000, 4000),
        ],
        vec![line(2, "君の声", 0, 2700), line(4, "ゆめを", 3000, 4000)],
    );
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Changed);
}

// parity: KanjiTimer.EveryOutputAddsUpToTheRomaji
#[test]
fn every_output_adds_up_to_the_romaji() {
    let song = [
        (KIMI, KIMI_KANJI),
        (
            "{\\k20}to{\\k25}o{\\k15}i {\\k30}so{\\k20}ra {\\k12}no {\\k18}mu{\\k14}ko{\\k16}u {\\k40}e",
            "遠い空の向こうへ",
        ),
        (
            "{\\k30}a{\\k20}shi{\\k25}ta {\\k15}e {\\k22}ha{\\k18}shi{\\k12}ri{\\k16}da{\\k60}su",
            "明日へ走り出す",
        ),
        (
            "{\\k30}ho{\\k25}shi {\\k30}wo {\\k20}ka{\\k22}zo{\\k18}e{\\k40}te {\\k55}yo",
            "星を数えて",
        ),
    ];
    for (romaji, kanji) in song {
        let syls = kanji_syllables(&u(romaji), 0, 0);
        let text = kanji_text(&u(kanji));
        let sug = suggest_groups(&syls, 0, &text, 0, &classes()).groups;
        let out = kanji_output(&syls, &text, &sug, false, None);
        assert_eq!(total(&out), total(&u(romaji)), "{}", s(&out));
        let multi = kanji_output(&syls, &text, &sug, true, None);
        assert_eq!(total(&multi), total(&u(romaji)), "{}", s(&multi));
        assert_eq!(
            kanji_syllables(&multi, 0, 0).len(),
            syls.len(),
            "{}",
            s(&multi)
        );
        assert_eq!(kanji_text(&multi).text, text.text, "{}", s(&multi));
        if s(&multi).contains('#') {
            assert_eq!(
                groups_str(&kanji_text(&multi).tagged),
                groups_str(&sug),
                "{}",
                s(&multi)
            );
        }
    }
}

// parity: KanjiTimer.MultiHighlightWritesAHashForEachFurtherSyllable
#[test]
fn multi_highlight_writes_a_hash_for_each_further_syllable() {
    let syls = kanji_syllables(&u(GEDOU), 0, 0);
    let kanji = kanji_text(&u(GEDOU_KANJI));
    assert_eq!(
        s(&kanji_output(&syls, &kanji, GEDOU_GROUPS, true, None)),
        GEDOU_MULTI
    );
    assert_eq!(
        s(&kanji_output(&syls, &kanji, GEDOU_GROUPS, false, None)),
        "{\\k15}外{\\k16}道{\\k13}攻{\\k16}撃、{\\k24}腐{\\k12}蝕{\\k12}攻{\\k7}撃"
    );
    assert_eq!(total(&u(GEDOU_MULTI)), total(&u(GEDOU)));
}

// parity: KanjiTimer.MultiHighlightKeepsEachSyllablesLettersAndTheLinesTags
#[test]
fn multi_highlight_keeps_each_syllables_letters_and_the_lines_tags() {
    let syls = kanji_syllables(&u("{\\kf30}ho{\\K25}shi {\\ko30}wo {\\kf55}yo"), 0, 0);
    let kanji = kanji_text(&u("{\\i1\\k99}星を{\\b1}"));
    assert_eq!(
        s(&kanji_output(
            &syls,
            &kanji,
            &[
                KanjiGroup {
                    syllables: 2,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 0
                },
            ],
            true,
            None,
        )),
        "{\\i1\\kf30}星{\\K25}#{\\ko30}を{\\b1\\kf55}"
    );
    let between = kanji_text(&u("星{\\i1}を"));
    assert_eq!(
        s(&kanji_output(
            &syls,
            &between,
            &[
                KanjiGroup {
                    syllables: 2,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 2,
                    characters: 1
                },
            ],
            true,
            None,
        )),
        "{\\kf30}星{\\K25}#{\\i1\\ko30}を{\\kf55}#"
    );
}

// parity: KanjiTimer.MultiHighlightLeavesSingleBlankAndLeftoverAsTheyWere
#[test]
fn multi_highlight_leaves_single_blank_and_leftover_as_they_were() {
    let syls = kanji_syllables(&u("{\\k10}a{\\k5} {\\k5} {\\k20}b"), 0, 0);
    let kanji = kanji_text(&u("AB"));
    assert_eq!(
        s(&kanji_output(
            &syls,
            &kanji,
            &[
                KanjiGroup {
                    syllables: 1,
                    characters: 1
                },
                KanjiGroup {
                    syllables: 2,
                    characters: 0
                },
                KanjiGroup {
                    syllables: 1,
                    characters: 1
                },
            ],
            true,
            None,
        )),
        "{\\k10}A{\\k10}{\\k20}B"
    );
    let geki = kanji_syllables(&u("{\\k20}ge{\\k10}ki"), 0, 0);
    assert_eq!(
        s(&kanji_output(
            &geki,
            &kanji_text(&u("撃！")),
            &[KanjiGroup {
                syllables: 2,
                characters: 1
            }],
            true,
            None,
        )),
        "{\\k20}撃！{\\k10}#"
    );
    let mut timer = KanjiTimer::new(classes());
    timer.set_multi(true);
    timer.set_lines(
        vec![line(1, "{\\k20}ge{\\k10}ki", 0, 300)],
        vec![line(2, "撃！", 0, 300)],
    );
    assert!(timer.click_syllable(1));
    assert!(timer.enter());
    assert!(timer.enter());
    assert_eq!(timer.pending().len(), 1);
    assert_eq!(s(&timer.pending()[0].1), "{\\k20}撃！{\\k10}#");
}

// parity: KanjiTimer.HashSyllablesReadBackAsTheirGroups
#[test]
fn hash_syllables_read_back_as_their_groups() {
    let read = kanji_text(&u(GEDOU_MULTI));
    assert_eq!(s(&read.text), GEDOU_KANJI);
    assert_eq!(read.units.len(), 9);
    assert_eq!(groups_str(&read.tagged), groups_str(GEDOU_GROUPS));
    let wide = kanji_text(&u("{\\i1\\k20}撃{\\k10\\b1}＃{\\k5}を"));
    assert_eq!(s(&wide.text), "{\\i1}撃{\\b1}を");
    assert_eq!(groups_str(&wide.tagged), "2:1 1:1 ");
    for text in ["{\\k10}#{\\k5}a", "{\\k10}a{\\k5}#b", "a#", "{\\k10}a#"] {
        let kanji = kanji_text(&u(text));
        assert!(s(&kanji.text).contains('#'), "{text}");
        assert!(kanji.tagged.is_empty(), "{text}");
    }
    let before = kanji_text(&u("前{\\k10}撃{\\k5}#"));
    assert_eq!(s(&before.text), "前撃");
    assert!(before.tagged.is_empty());
    assert!(kanji_text(&u(KIMI_OUT)).tagged.is_empty());
}

// parity: KanjiTimer.ALineOfManyHashSyllablesReadsQuickly
#[test]
fn a_line_of_many_hash_syllables_reads_quickly() {
    let mut text = String::from("{\\k1}撃");
    for _ in 0..256_000 {
        text.push_str("{\\k1}#");
    }
    let line = u(&text);
    let start = Instant::now();
    let read = kanji_text(&line);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(s(&read.text), "撃");
    assert_eq!(read.tagged.len(), 1);
    assert_eq!(
        read.tagged[0],
        KanjiGroup {
            syllables: 256_001,
            characters: 1,
        }
    );
}

// parity: KanjiTimer.ALineWithHashSyllablesOpensWithItsGroupsLinked
#[test]
fn a_line_with_hash_syllables_opens_with_its_groups_linked() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_multi(true);
    timer.set_lines(
        vec![line(1, GEDOU, 0, 1150)],
        vec![line(2, GEDOU_MULTI, 0, 1150)],
    );
    let v = timer.view().expect("view");
    assert_eq!(groups_str(&v.linked), groups_str(GEDOU_GROUPS));
    assert!(v.can_accept);
    assert_eq!(s(v.output.as_ref().unwrap()), GEDOU_MULTI);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Suggested);
    assert!(timer.unlink());
    assert_eq!(
        timer.view().unwrap().selection,
        KanjiGroup {
            syllables: 1,
            characters: 1
        }
    );
    assert!(timer.undo());
    timer.set_multi(false);
    assert!(timer.enter());
    assert_eq!(timer.pending().len(), 1);
    assert_eq!(
        s(&timer.pending()[0].1),
        "{\\k15}外{\\k16}道{\\k13}攻{\\k16}撃、{\\k24}腐{\\k12}蝕{\\k12}攻{\\k7}撃"
    );

    let mut reopened = KanjiTimer::new(classes());
    reopened.set_lines(
        vec![line(1, GEDOU, 0, 1150)],
        vec![line(2, GEDOU_MULTI, 0, 1150)],
    );
    let edited = format!("{{\\k16}}ge{}", &GEDOU[8..]);
    reopened.set_lines(
        vec![line(1, &edited, 0, 1150)],
        vec![line(2, GEDOU_MULTI, 0, 1150)],
    );
    assert_eq!(reopened.pairs()[0].status, KanjiTimerStatus::Suggested);
    assert_eq!(
        groups_str(&reopened.view().unwrap().linked),
        groups_str(GEDOU_GROUPS)
    );

    let mut other = KanjiTimer::new(classes());
    other.set_lines(
        vec![line(1, KIMI, 0, 2700)],
        vec![line(2, "{\\k40}君{\\k30}#{\\k45}の", 0, 2700)],
    );
    assert!(other.view().unwrap().linked.is_empty());
}

// parity: KanjiTimer.MultiHighlightIsAppliedAndStaysApplied
#[test]
fn multi_highlight_is_applied_and_stays_applied() {
    let mut timer = KanjiTimer::new(classes());
    timer.set_multi(true);
    timer.set_lines(
        vec![line(1, KIMI, 0, 2700)],
        vec![line(2, KIMI_KANJI, 0, 2700)],
    );
    assert!(timer.accept_line());
    assert_eq!(timer.pending().len(), 1);
    let out = s(&timer.pending()[0].1);
    assert_eq!(
        out,
        "{\\k18}君{\\k22}#{\\k30}の{\\k20}声{\\k25}#{\\k35}が{\\k22}聞{\\k18}こ{\\k20}え{\\k60}る"
    );
    timer.applied();
    timer.set_lines(vec![line(1, KIMI, 0, 2700)], vec![line(2, &out, 0, 2700)]);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Applied);
    timer.set_multi(false);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Applied);
    assert!(timer.pending().is_empty());
}

// parity: KanjiTimer.FuriganaIsTheSungKanaOverEachKanjiRun
#[test]
fn furigana_is_the_sung_kana_over_each_kanji_run() {
    let mut timer = furigana_timer(KIMI, KIMI_KANJI, false);
    assert_eq!(readings_str(&timer), "君|きみ* 声|こえ* 聞|き* ");
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k40}君|きみ{\\k30}の{\\k45}声|こえ{\\k35}が{\\k22}聞|き{\\k18}こ{\\k20}え{\\k60}る"
    );
    assert!(timer.accept_line());
    assert_eq!(
        s(&timer.pending()[0].1),
        "{\\k40}君|きみ{\\k30}の{\\k45}声|こえ{\\k35}が{\\k22}聞|き{\\k18}こ{\\k20}え{\\k60}る"
    );
    timer.set_furigana(false);
    assert_eq!(s(&timer.pending()[0].1), KIMI_OUT);
}

// parity: KanjiTimer.APoeticReadingIsSungAndTheDictionarysIsKeptBeside
#[test]
fn a_poetic_reading_is_sung_and_the_dictionarys_is_kept_beside() {
    let mut timer = furigana_timer("{\\k30}to{\\k35}wa {\\k40}ni", "永遠に", false);
    assert_eq!(readings_str(&timer), "永|と* 遠|わ* ");
    for r in &timer.view().unwrap().readings {
        assert_eq!(s(&r.dictionary), "えいえん");
        assert!(r.differs);
    }
    assert!(timer.grow_syllables());
    assert!(timer.grow_characters());
    let v = timer.view().unwrap();
    assert_eq!(v.readings.len(), 1);
    assert_eq!(s(&v.readings[0].suggested), "とわ");
    assert!(v.readings[0].sung);
    assert_eq!(s(&v.readings[0].dictionary), "えいえん");
    assert!(v.readings[0].differs);
    let futari = furigana_timer("{\\k10}fu{\\k10}ta{\\k10}ri", "二人", false);
    assert_eq!(futari.view().unwrap().readings.len(), 2);
    for r in &futari.view().unwrap().readings {
        assert_eq!(s(&r.dictionary), "ふたり");
        assert!(!r.differs);
    }
    assert_eq!(s(v.output.as_ref().unwrap()), "{\\k65}永遠|とわ{\\k40}に");
}

// parity: KanjiTimer.RomajiThatIsNoKanaTakesTheDictionarysReading
#[test]
fn romaji_that_is_no_kana_takes_the_dictionarys_reading() {
    let mut timer = furigana_timer("{\\k45}love {\\k30}wo", "愛を", false);
    assert_eq!(readings_str(&timer), "愛|あい ");
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k45}愛|あい{\\k30}を"
    );
    timer.set_dictionary(None);
    assert_eq!(readings_str(&timer), "愛| ");
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k45}愛{\\k30}を"
    );
}

// parity: KanjiTimer.ATypedReadingStaysUntilTheSuggestionIsTakenBack
#[test]
fn a_typed_reading_stays_until_the_suggestion_is_taken_back() {
    let mut timer = furigana_timer("{\\k45}love {\\k30}wo", "愛を", false);
    assert!(timer.set_reading(&u("ラヴ")));
    assert!(!timer.set_reading(&u("ラヴ")));
    assert_eq!(readings_str(&timer), "愛|ラヴ ");
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k45}愛|ラヴ{\\k30}を"
    );
    assert!(timer.grow_characters());
    assert!(timer.shrink_characters());
    assert_eq!(readings_str(&timer), "愛|ラヴ ");
    assert!(timer.accept_line());
    assert_eq!(s(&timer.pending()[0].1), "{\\k45}愛|ラヴ{\\k30}を");
    assert!(timer.undo());
    assert!(timer.undo());
    assert!(timer.undo());
    assert!(timer.undo());
    assert_eq!(readings_str(&timer), "愛|あい ");
    assert!(timer.redo());
    assert!(timer.use_suggestion());
    assert!(!timer.use_suggestion());
    assert_eq!(readings_str(&timer), "愛|あい ");
    assert!(timer.set_reading(&[]));
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k45}愛{\\k30}を"
    );
    assert!(timer.link());
    assert!(!timer.set_reading(&u("お")));
}

// parity: KanjiTimer.AReadingPerKanjiRunSplitAtSpaces
#[test]
fn a_reading_per_kanji_run_split_at_spaces() {
    let syls = kanji_syllables(&u("{\\k10}u{\\k10}ma{\\k10}re{\\k10}ka{\\k10}wa"), 0, 0);
    let kanji = kanji_text(&u("生まれ変わ"));
    let one = [KanjiGroup {
        syllables: 5,
        characters: 5,
    }];
    let rs = kanji_readings(&syls, &kanji, &one, &[], &KanjiTyped::new(), true);
    assert_eq!(rs.len(), 2);
    assert_eq!(s(&rs[0].suggested), "う");
    assert_eq!(s(&rs[1].suggested), "か");

    let mut timer = KanjiTimer::new(classes());
    timer.set_furigana(true);
    timer.set_suggest(false);
    timer.set_lines(
        vec![line(
            1,
            "{\\k10}u{\\k10}ma{\\k10}re{\\k10}ka{\\k10}wa",
            0,
            500,
        )],
        vec![line(2, "生まれ変わ", 0, 500)],
    );
    for _ in 0..4 {
        assert!(timer.grow_syllables());
        assert!(timer.grow_characters());
    }
    assert!(timer.set_reading(&u("い\u{3000}が")));
    assert_eq!(readings_str(&timer), "生|い* 変|が* ");
    assert!(timer.set_reading(&u("うま れ か")));
    assert_eq!(readings_str(&timer), "生|うまれか* 変|* ");
}

// parity: KanjiTimer.AGroupOfKanjiAndKanaReadsOverItsKanjiOnly
#[test]
fn a_group_of_kanji_and_kana_reads_over_its_kanji_only() {
    let syls = kanji_syllables(&u("{\\k35}ga {\\k22}ki{\\k18}ko {\\k20}e"), 0, 0);
    let kanji = kanji_text(&u("が聞こえ"));
    let gs = [
        KanjiGroup {
            syllables: 1,
            characters: 1,
        },
        KanjiGroup {
            syllables: 2,
            characters: 2,
        },
        KanjiGroup {
            syllables: 1,
            characters: 1,
        },
    ];
    let rs = kanji_readings(&syls, &kanji, &gs, &[], &KanjiTyped::new(), true);
    assert_eq!(
        s(&kanji_output(&syls, &kanji, &gs, false, Some(&rs))),
        "{\\k35}が{\\k22}聞|き{\\k18}こ{\\k20}え"
    );
    let one = kanji_syllables(&u("{\\k35}ga {\\k40}kiko {\\k20}e"), 0, 0);
    let ones = [
        KanjiGroup {
            syllables: 1,
            characters: 1,
        },
        KanjiGroup {
            syllables: 1,
            characters: 2,
        },
        KanjiGroup {
            syllables: 1,
            characters: 1,
        },
    ];
    let rs1 = kanji_readings(&one, &kanji, &ones, &[], &KanjiTyped::new(), true);
    assert_eq!(
        s(&kanji_output(&one, &kanji, &ones, false, Some(&rs1))),
        "{\\k35}が{\\k40}聞こ|きこ{\\k20}え"
    );
    let mut typed_map = KanjiTyped::new();
    typed_map.insert((1, 2), u("きき"));
    let typed = kanji_readings(&syls, &kanji, &gs, &[], &typed_map, true);
    assert_eq!(
        s(&kanji_output(&syls, &kanji, &gs, false, Some(&typed))),
        "{\\k35}が{\\k22}聞|きき{\\k18}こ{\\k20}え"
    );
}

// parity: KanjiTimer.MultiHighlightGivesEachSyllableItsKana
#[test]
fn multi_highlight_gives_each_syllable_its_kana() {
    let timer = furigana_timer(KIMI, KIMI_KANJI, true);
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k18}君|き{\\k22}#|み{\\k30}の{\\k20}声|こ{\\k25}#|え{\\k35}が{\\k22}聞|き{\\k18}こ{\\k20}え{\\k60}る"
    );
    let mut towa = furigana_timer("{\\k30}to{\\k35}wa {\\k40}ni", "永遠に", true);
    assert!(towa.grow_syllables());
    assert!(towa.grow_characters());
    assert_eq!(
        s(towa.view().unwrap().output.as_ref().unwrap()),
        "{\\k30}永遠|と{\\k35}#|わ{\\k40}に"
    );
    assert!(towa.set_reading(&u("えいえん")));
    assert_eq!(
        s(towa.view().unwrap().output.as_ref().unwrap()),
        "{\\k30}永遠|えいえん{\\k35}#{\\k40}に"
    );
}

// parity: KanjiTimer.ALineOfManyFuriganaSyllablesReadsQuickly
#[test]
fn a_line_of_many_furigana_syllables_reads_quickly() {
    let mut text = String::with_capacity(128_000 * 16);
    for _ in 0..128_000 {
        text.push_str("{\\k1}君|き{\\k1}#|み");
    }
    let line = u(&text);
    let start = Instant::now();
    let read = kanji_text(&line);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(read.units.len(), 128_000);
    assert_eq!(read.readings.len(), 128_000);
    assert_eq!(
        read.readings.last().cloned(),
        Some(KanjiTextReading {
            begin: 127_999,
            end: 128_000,
            text: u("きみ"),
        })
    );
    assert_eq!(read.tagged.len(), 128_000);
}

// parity: KanjiTimer.TheReadingsOfALongLineComeQuickly
#[test]
fn the_readings_of_a_long_line_come_quickly() {
    let mut romaji = String::with_capacity(64_000 * 14);
    let mut text = String::with_capacity(64_000 * 3);
    for _ in 0..64_000 {
        romaji.push_str("{\\k1}ki{\\k1}mi");
        text.push('君');
    }
    let syls = kanji_syllables(&u(&romaji), 0, 0);
    let kanji = kanji_text(&u(&text));
    let groups = vec![
        KanjiGroup {
            syllables: 2,
            characters: 1
        };
        64_000
    ];
    let mut words = Vec::with_capacity(32_000);
    let base = u("君君");
    let sugg = u("きみきみ");
    for i in (0..64_000).step_by(2) {
        words.push(FuriganaRun {
            begin: i,
            end: i + 2,
            base: base.clone(),
            suggested: sugg.clone(),
            typed: None,
        });
    }
    let start = Instant::now();
    let rs = kanji_readings(&syls, &kanji, &groups, &words, &KanjiTyped::new(), true);
    let out = kanji_output(&syls, &kanji, &groups, true, Some(&rs));
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(rs.len(), 64_000);
    assert_eq!(s(&rs.last().unwrap().dictionary), "きみきみ");
    assert!(!rs.last().unwrap().differs);
    assert_eq!(s(&out[..16]), "{\\k1}君|き{\\k1}#|み");
}

// parity: KanjiTimer.ALongMixedBaseReadingIsClassifiedOnce
#[test]
fn a_long_mixed_base_reading_is_classified_once() {
    const COUNT: usize = 64_000;
    let mut text = vec!['あ' as u16; COUNT];
    let pair = u("漢あ");
    for _ in 0..COUNT {
        text.extend_from_slice(&pair);
    }
    let kanji = kanji_text(&text);
    let groups = [KanjiGroup {
        syllables: 1,
        characters: text.len(),
    }];
    let mut typed = KanjiTyped::new();
    typed.insert((0, text.len()), u("x"));
    let syls = [KanjiSyllable {
        text: u("x"),
        cs: 1,
        tag: Vec::new(),
    }];
    let start = Instant::now();
    let rs = kanji_readings(&syls, &kanji, &groups, &[], &typed, false);
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(rs.len(), COUNT);
    assert_eq!(rs[0].typed, Some(u("x")));
}

// parity: KanjiTimer.FuriganaReadsBackAsTypedReadings
#[test]
fn furigana_reads_back_as_typed_readings() {
    let read = kanji_text(&u(
        "{\\k40}君|きみ{\\k30}の{\\k20}声｜！こ{\\k25}#|え{\\k10}二人|ふたり",
    ));
    assert_eq!(s(&read.text), "君の声二人");
    assert_eq!(read.readings.len(), 3);
    assert_eq!(
        read.readings[0],
        KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("きみ")
        }
    );
    assert_eq!(
        read.readings[1],
        KanjiTextReading {
            begin: 2,
            end: 3,
            text: u("こえ")
        }
    );
    assert_eq!(
        read.readings[2],
        KanjiTextReading {
            begin: 3,
            end: 5,
            text: u("ふたり")
        }
    );
    assert_eq!(groups_str(&read.tagged), "1:1 1:1 2:1 1:2 ");
    let mixed = kanji_text(&u("{\\k40}聞こ|きこ{\\k20}え"));
    assert_eq!(mixed.readings.len(), 1);
    assert_eq!(
        mixed.readings[0],
        KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("き")
        }
    );
    assert_eq!(s(&kanji_text(&u("君|きみ")).text), "君|きみ");
    let mut timer = furigana_timer(
        KIMI,
        "{\\k40}君|キミ{\\k30}の{\\k45}声{\\k35}が{\\k22}聞{\\k18}こ{\\k20}え{\\k60}る",
        false,
    );
    assert_eq!(readings_str(&timer), "君|キミ* 声|こえ* 聞|き* ");
    assert!(timer.view().unwrap().readings[0].typed.is_some());
    timer.set_furigana(false);
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k40}君|キミ{\\k30}の{\\k45}声{\\k35}が{\\k22}聞{\\k18}こ{\\k20}え{\\k60}る"
    );
}

// parity: KanjiTimer.HashReadingsJoinTheirBaseThroughHighlightsWithNone
#[test]
fn hash_readings_join_their_base_through_highlights_with_none() {
    assert_eq!(
        kanji_text(&u("{\\k10}君{\\k10}#|き{\\k10}#|み")).readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("きみ")
        }]
    );
    assert_eq!(
        kanji_text(&u("{\\k10}君|き{\\k10}#{\\k10}#|み")).readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("きみ")
        }]
    );
    assert_eq!(
        kanji_text(&u("{\\k10}君|き{\\k10}#{\\i1}|み")).readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("きみ")
        }]
    );
    assert_eq!(
        kanji_text(&u("{\\k10}君|き{\\k10\\i1}＃|み")).readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("きみ")
        }]
    );
    assert_eq!(
        kanji_text(&u("{\\k10}君{\\k10}#{\\k10}声|こえ")).readings,
        vec![KanjiTextReading {
            begin: 1,
            end: 2,
            text: u("こえ")
        }]
    );
}

// parity: KanjiTimer.RegroupingKeepsTheReadingsOfTheLine
#[test]
fn regrouping_keeps_the_readings_of_the_line() {
    let mut timer = furigana_timer(
        "{\\k30}to{\\k30}wa{\\k20}ni",
        "{\\k60}永遠|えいえん{\\k20}に",
        false,
    );
    assert_eq!(readings_str(&timer), "永|えいえん* 遠|* ");
    timer.set_furigana(false);
    assert!(timer.accept_line());
    assert_eq!(
        s(&timer.pending()[0].1),
        "{\\k30}永|えいえん{\\k30}遠{\\k20}に"
    );

    let mut joined = furigana_timer("{\\k30}to{\\k35}wa {\\k40}ni", "永遠に", false);
    assert!(joined.set_reading(&u("とこ")));
    assert!(joined.link());
    assert!(joined.set_reading(&u("しえ")));
    assert!(joined.unlink());
    assert!(joined.grow_syllables());
    assert!(joined.grow_characters());
    assert_eq!(readings_str(&joined), "永遠|とこしえ* ");
    assert!(joined.set_reading(&u("とわ")));
    assert!(joined.shrink_syllables());
    assert!(joined.shrink_characters());
    assert_eq!(readings_str(&joined), "永|とわ* 遠|* ");
    assert!(joined.use_suggestion());
    assert_eq!(readings_str(&joined), "永|と* 遠|* ");
}

// parity: KanjiTimer.ALinesReadingThatSpellsNoneOfItsKanaStaysWhole
#[test]
fn a_lines_reading_that_spells_none_of_its_kana_stays_whole() {
    let read = kanji_text(&u("{\\k40}愛を|あいお"));
    assert_eq!(
        read.readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 2,
            text: u("あいお")
        }]
    );
    let mut timer = furigana_timer("{\\k40}aio", "{\\k40}愛を|あいお", false);
    assert_eq!(readings_str(&timer), "愛|あいお* ");
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k40}愛を|あいお"
    );
    timer.set_furigana(false);
    assert!(timer.accept_line());
    assert_eq!(s(&timer.pending()[0].1), "{\\k40}愛を|あいお");
    timer.set_furigana(true);
    assert!(timer.undo());
    assert!(timer.set_reading(&u("あい")));
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k40}愛を|あいを"
    );

    let mut apart = KanjiTimer::new(classes());
    apart.set_suggest(false);
    apart.set_lines(
        vec![line(1, "{\\k20}ai{\\k20}okimi", 0, 600)],
        vec![line(2, "{\\k40}愛を|あいお{\\k20}君|きみ", 0, 600)],
    );
    assert!(apart.enter());
    assert!(apart.grow_characters());
    assert!(apart.enter());
    assert!(apart.enter());
    assert_eq!(s(&apart.pending()[0].1), "{\\k20}愛|あいお{\\k20}を君|きみ");
}

// parity: KanjiTimer.AWholeBaseReadingJoinsTheRunItIsGroupedWith
#[test]
fn a_whole_base_reading_joins_the_run_it_is_grouped_with() {
    let mut timer = furigana_timer(
        "{\\k20}ai{\\k40}jouo",
        "{\\k20}愛|あい{\\k40}情を|じょうお",
        false,
    );
    timer.set_furigana(false);
    assert!(timer.grow_syllables());
    assert!(timer.grow_characters());
    assert!(timer.grow_characters());
    assert!(timer.accept_line());
    assert_eq!(s(&timer.pending()[0].1), "{\\k60}愛情を|あいじょうお");
}

// parity: KanjiTimer.AReadingOverNoKanjiIsKeptToo
#[test]
fn a_reading_over_no_kanji_is_kept_too() {
    let read = kanji_text(&u("{\\k40}きみ|キミ{\\k30}の"));
    assert_eq!(s(&read.text), "きみの");
    assert_eq!(
        read.readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 2,
            text: u("キミ")
        }]
    );
    let mut timer = furigana_timer("{\\k40}kimi{\\k30}no", "{\\k40}きみ|キミ{\\k30}の", false);
    assert_eq!(readings_str(&timer), "きみ|キミ ");
    timer.set_furigana(false);
    assert!(timer.accept_line());
    assert_eq!(s(&timer.pending()[0].1), "{\\k40}きみ|キミ{\\k30}の");
    timer.set_furigana(true);
    assert!(timer.undo());
    assert!(timer.set_reading(&u("きみ")));
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k40}きみ|きみ{\\k30}の"
    );
    assert!(timer.use_suggestion());
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k40}きみ{\\k30}の"
    );
}

// parity: KanjiTimer.AReadingOverNoKanjiAfterOneOverKanjiInTheSameGroup
#[test]
fn a_reading_over_no_kanji_after_one_over_kanji_in_the_same_group() {
    let mut timer = furigana_timer("{\\k40}kimi{\\k40}wa", "{\\k40}君|きみ{\\k40}は|わ", false);
    timer.set_furigana(false);
    assert!(timer.grow_syllables());
    assert!(timer.grow_characters());
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k80}君は|きみわ"
    );
    assert!(timer.set_reading(&u("きみ は")));
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k80}君は|きみは"
    );
    assert!(timer.set_reading(&[]));
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k80}君は"
    );
    assert!(timer.use_suggestion());
    assert!(!timer.use_suggestion());
    timer.set_furigana(true);
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k80}君は|きみは"
    );
}

// parity: KanjiTimer.TheReadingsAppliedAreTheLinesOwnAfter
#[test]
fn the_readings_applied_are_the_lines_own_after() {
    let mut timer = furigana_timer("{\\k40}kimi", "君", false);
    assert!(timer.accept_line());
    let out = s(&timer.pending()[0].1);
    assert_eq!(out, "{\\k40}君|きみ");
    timer.applied();
    timer.set_lines(
        vec![line(1, "{\\k40}kimi", 0, 3000)],
        vec![line(2, &out, 0, 3000)],
    );
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::Applied);
    timer.set_furigana(false);
    assert_eq!(s(timer.view().unwrap().output.as_ref().unwrap()), out);
    assert!(timer.view().is_some());
}

// parity: KanjiTimer.TheSpacesAfterAReadingStayInTheText
#[test]
fn the_spaces_after_a_reading_stay_in_the_text() {
    let read = kanji_text(&u("{\\k40}君|きみ {\\k30}の"));
    assert_eq!(s(&read.text), "君 の");
    assert_eq!(
        read.readings,
        vec![KanjiTextReading {
            begin: 0,
            end: 1,
            text: u("きみ")
        }]
    );
    let mut timer = furigana_timer("{\\k40}kimi {\\k30}no", "{\\k40}君|きみ {\\k30}の", false);
    timer.set_furigana(false);
    assert!(timer.grow_syllables());
    assert!(timer.grow_characters());
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k70}君 の|きみの"
    );
    let mut apart = furigana_timer("{\\k40}kimi {\\k30}no", "{\\k40}君|きみ {\\k30}の", false);
    apart.set_furigana(false);
    assert!(apart.accept_line());
    assert_eq!(s(&apart.pending()[0].1), "{\\k40}君|きみ {\\k30}の");
}

// parity: KanjiTimer.TheDictionaryReadsAKanjiRunThroughItsBlocks
#[test]
fn the_dictionary_reads_a_kanji_run_through_its_blocks() {
    let mut timer = furigana_timer("{\\k45}love", "愛{\\i1}情", false);
    timer.set_dictionary(Some(dictionary(&[("愛", "アイ"), ("情", "ジョウ")])));
    assert!(timer.grow_characters());
    assert_eq!(readings_str(&timer), "愛情|あいじょう ");
    assert_eq!(
        s(timer.view().unwrap().output.as_ref().unwrap()),
        "{\\k45}愛{\\i1}情|あいじょう"
    );
}

// parity: KanjiTimer.AReadingOfManyKanjiAndKanaReadsBackQuickly
#[test]
fn a_reading_of_many_kanji_and_kana_reads_back_quickly() {
    let mut line = String::from("{\\k10}");
    let mut reading = String::new();
    for _ in 0..2000 {
        line.push_str("漢あ");
        reading.push_str("あああ");
    }
    let read = kanji_text(&u(&format!("{line}|{reading}い")));
    assert_eq!(read.readings.len(), 1);
    assert_eq!(read.readings[0].begin, 0);
    assert_eq!(read.readings[0].end, 4000);
}

// parity: KanjiSpaces.EverySpaceInTheKanjiLineSeparatesButIsNoUnit
#[test]
fn every_space_in_the_kanji_line_separates_but_is_no_unit() {
    let syls = kanji_syllables(&u("{\\k20}ki{\\k20}mi{\\k30}no"), 0, 0);
    for space in SPACES {
        let line = format!("君{space}の");
        let kanji = kanji_text(&u(&line));
        assert_eq!(kanji.units.len(), 2, "{space}");
        assert_eq!(s(&kanji.units[1].text), "の", "{space}");
        let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
        assert_eq!(groups_str(&sug.groups), "2:1 1:1 ", "{space}");
        assert!(sug.clean, "{space}");
        assert_eq!(
            s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
            format!("{{\\k40}}君{space}{{\\k30}}の"),
            "{space}"
        );
    }
}

// parity: KanjiSpaces.LeadingTrailingAndDoubledSpacesStayWhereTheyWere
#[test]
fn leading_trailing_and_doubled_spaces_stay_where_they_were() {
    let syls = kanji_syllables(&u("{\\k20}ki{\\k20}mi{\\k30}no"), 0, 0);
    for space in SPACES {
        let line = format!("{space}君{space}{space}の{space}");
        let kanji = kanji_text(&u(&line));
        assert_eq!(kanji.units.len(), 2, "{space}");
        let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
        assert_eq!(groups_str(&sug.groups), "2:1 1:1 ", "{space}");
        assert!(sug.clean, "{space}");
        assert_eq!(
            s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
            format!("{space}{{\\k40}}君{space}{space}{{\\k30}}の{space}"),
            "{space}"
        );
    }
}

// parity: KanjiSpaces.ASpaceSyllableJoinsTheGroupBeforeIt
#[test]
fn a_space_syllable_joins_the_group_before_it() {
    let kanji = kanji_text(&u("君の"));
    for space in SPACES {
        let syls = kanji_syllables(
            &u(&format!(
                "{{\\k20}}ki{{\\k20}}mi{{\\k10}}{space}{{\\k30}}no"
            )),
            0,
            0,
        );
        let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
        assert_eq!(groups_str(&sug.groups), "3:1 1:1 ", "{space}");
        assert!(sug.clean, "{space}");
        assert_eq!(
            s(&kanji_output(&syls, &kanji, &sug.groups, false, None)),
            "{\\k50}君{\\k30}の",
            "{space}"
        );
    }
}

// parity: KanjiSpaces.ALeadingSpaceSyllableJoinsTheFirstGroup
#[test]
fn a_leading_space_syllable_joins_the_first_group() {
    let kanji = kanji_text(&u("君の"));
    for space in SPACES {
        let syls = kanji_syllables(
            &u(&format!(
                "{{\\k10}}{space}{{\\k20}}ki{{\\k20}}mi{{\\k30}}no"
            )),
            0,
            0,
        );
        let sug = suggest_groups(&syls, 0, &kanji, 0, &classes());
        assert_eq!(groups_str(&sug.groups), "3:1 1:1 ", "{space}");
        assert!(sug.clean, "{space}");
    }
}

// parity: KanjiSpaces.SteppingCharactersStepsOverSpaces
#[test]
fn stepping_characters_steps_over_spaces() {
    for space in SPACES {
        let mut timer = KanjiTimer::new(classes());
        timer.set_suggest(false);
        timer.set_lines(
            vec![line(1, "{\\k20}ki{\\k20}mi{\\k30}no", 0, 700)],
            vec![line(2, &format!("君{space}{space}の"), 0, 700)],
        );
        assert!(timer.view().is_some(), "{space}");
        assert_eq!(timer.view().unwrap().selection.characters, 1, "{space}");
        assert!(timer.grow_characters(), "{space}");
        assert_eq!(timer.view().unwrap().selection.characters, 2, "{space}");
        assert!(!timer.grow_characters(), "{space}");
    }
}

// parity: KanjiSpaces.AReadingSplitsAtEverySpaceAndNoneIsAReading
#[test]
fn a_reading_splits_at_every_space_and_none_is_a_reading() {
    for space in SPACES {
        if space.starts_with('\\') {
            continue;
        }
        let mut timer = KanjiTimer::new(classes());
        timer.set_furigana(true);
        timer.set_suggest(false);
        timer.set_lines(
            vec![line(
                1,
                "{\\k10}u{\\k10}ma{\\k10}re{\\k10}ka{\\k10}wa",
                0,
                500,
            )],
            vec![line(2, &format!("生まれ{space}変わ"), 0, 500)],
        );
        for _ in 0..4 {
            assert!(timer.grow_syllables(), "{space}");
            assert!(timer.grow_characters(), "{space}");
        }
        assert!(
            timer.set_reading(&u(&format!("{space}い{space}{space}が{space}"))),
            "{space}"
        );
        assert_eq!(readings_str(&timer), "生|い* 変|が* ", "{space}");
    }
}

// parity: KanjiSpaces.FuriganaKeepsTheSpacesOfTheLine
#[test]
fn furigana_keeps_the_spaces_of_the_line() {
    for space in SPACES {
        let mut timer = furigana_timer(
            "{\\k20}ki{\\k20}mi{\\k30}no{\\k45}ko{\\k35}e",
            &format!("君{space}の声"),
            false,
        );
        assert_eq!(readings_str(&timer), "君|きみ* 声|こえ* ", "{space}");
        assert!(timer.accept_line(), "{space}");
        assert_eq!(
            s(&timer.pending()[0].1),
            format!("{{\\k40}}君|きみ{space}{{\\k30}}の{{\\k80}}声|こえ"),
            "{space}"
        );
    }
}

// parity: KanjiTimerFile.ASkipIsSavedOnTheLineAndReadBack
#[test]
fn a_skip_is_saved_on_the_line_and_read_back() {
    let session = skipped_and_applied();
    assert_eq!(skip_mark(&session, 0).as_deref(), Some(b"1".as_slice()));
    assert!(skip_mark(&session, 2).is_none());
    let file = saved_text(&session);
    assert!(file.contains(",_hikari_kanji_skip,e1\n"), "{file}");
    let reopened = open_script(&file);
    let timer = timer_on(&reopened);
    assert_eq!(timer.pairs().len(), 3);
    assert_eq!(timer.pairs()[0].status, KanjiTimerStatus::NoKanji);
    assert_eq!(
        timer.pairs()[1].romaji.as_ref().unwrap().text,
        u("{\\k50}ho{\\k50}shi")
    );
    assert_eq!(timer.pairs()[1].kanji.as_ref().unwrap().text, u("夢"));
    assert!(!timer.has_pending());
}

// parity: KanjiTimerFile.UndoTakesTheSkipOffTheLine
#[test]
fn undo_takes_the_skip_off_the_line() {
    let mut session = skipped_and_applied();
    assert!(session.undo());
    assert!(skip_mark(&session, 0).is_none());
    assert_eq!(saved_text(&session), saved_text(&open_script(SKIP_SCRIPT)));
    assert_eq!(timer_on(&session).pairs().len(), 2);
}

// parity: KanjiTimerFile.PairAgainTakesTheSavedSkipOff
#[test]
fn pair_again_takes_the_saved_skip_off() {
    let mut reopened = open_script(&saved_text(&skipped_and_applied()));
    let mut timer = timer_on(&reopened);
    assert_eq!(timer.pairs().len(), 3);
    assert!(timer.pairs()[0].skipped);
    assert!(!timer.pairs()[1].skipped);
    assert!(!timer.pair_again(1));
    assert!(timer.pair_again(0));
    assert_eq!(timer.pairs().len(), 2);
    let line0 = reopened.document().lines().next().unwrap().id;
    assert_eq!(timer.pending_skips(), vec![(line0, false)]);
    apply_kanji_timer(&timer, &mut reopened).expect("apply");
    timer.applied();
    assert!(!timer.has_pending());
    assert!(skip_mark(&reopened, 0).is_none());
    let file = saved_text(&reopened);
    assert!(file.contains(",,{\\k50}yu{\\k50}me\n"), "{file}");
    assert!(skip_mark(&open_script(&file), 0).is_none());
    assert_eq!(timer_on(&open_script(&file)).pairs().len(), 2);
    assert!(reopened.undo());
    assert_eq!(skip_mark(&reopened, 0).as_deref(), Some(b"1".as_slice()));
    let (romaji, kanji) = kanji_timer_lines(reopened.document(), b"Romaji", b"Kanji");
    timer.set_lines(romaji, kanji);
    assert_eq!(timer.pairs().len(), 3);
    assert!(timer.pairs()[0].skipped);
}

// parity: KanjiTimerFile.TheTimersUndoTakesPairAgainBack
#[test]
fn the_timers_undo_takes_pair_again_back() {
    let reopened = open_script(&saved_text(&skipped_and_applied()));
    let mut timer = timer_on(&reopened);
    assert!(timer.pair_again(0));
    assert!(timer.undo());
    assert_eq!(timer.pairs().len(), 3);
    assert!(timer.pairs()[0].skipped);
    assert!(!timer.has_pending());
    assert!(timer.redo());
    assert_eq!(timer.pairs().len(), 2);
}

// parity: KanjiTimerFile.ASkipNotYetAppliedPairsAgainWithNothingToWrite
#[test]
fn a_skip_not_yet_applied_pairs_again_with_nothing_to_write() {
    let session = open_script(SKIP_SCRIPT);
    let mut timer = timer_on(&session);
    assert!(timer.skip_romaji());
    assert!(timer.pairs()[0].skipped);
    assert!(timer.pair_again(0));
    assert_eq!(timer.pairs().len(), 2);
    assert!(!timer.has_pending());
}

// parity: KanjiTimerFile.ASkipUndoneInTheTimerIsNotWritten
#[test]
fn a_skip_undone_in_the_timer_is_not_written() {
    let session = open_script(SKIP_SCRIPT);
    let mut timer = timer_on(&session);
    assert!(timer.skip_kanji());
    assert!(timer.has_pending());
    assert!(timer.undo());
    assert!(!timer.has_pending());
}

// parity: KanjiTimerFile.ASkippedKanjiLineIsSavedToo
#[test]
fn a_skipped_kanji_line_is_saved_too() {
    let mut session = open_script(SKIP_SCRIPT);
    let mut timer = timer_on(&session);
    assert!(timer.skip_kanji());
    apply_kanji_timer(&timer, &mut session).expect("apply");
    assert_eq!(skip_mark(&session, 1).as_deref(), Some(b"1".as_slice()));
    assert!(skip_mark(&session, 0).is_none());
}

// parity: KanjiTimerFile.HikarisSaveOfASkipIsTheGoldenFile
#[test]
fn hikaris_save_of_a_skip_is_the_golden_file() {
    let file = saved_text(&skipped_and_applied());
    assert_eq!(file, extradata_fixture("kanji-skip-hikari.ass"));
}

// parity: KanjiTimerFile.AegisubKeepsHikarisSkip
#[test]
fn aegisub_keeps_hikaris_skip() {
    assert_eq!(
        extradata_fixture("kanji-skip-hikari.lua-extra.txt"),
        "{\\k50}yu{\\k50}me\t_hikari_kanji_skip=1\n夢\n{\\k50}ho{\\k50}shi\n星\n"
    );
    let session = open_script(&extradata_fixture("kanji-skip-hikari.aegisub.ass"));
    assert_eq!(session.document().lines().count(), 4);
    assert_eq!(skip_mark(&session, 0).as_deref(), Some(b"1".as_slice()));
    let timer = timer_on(&session);
    assert_eq!(timer.pairs().len(), 3);
    assert!(timer.pairs()[0].skipped);
}
