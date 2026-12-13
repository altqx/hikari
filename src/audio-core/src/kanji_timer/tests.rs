use std::sync::Arc;

use hikari_document::LineId;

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
