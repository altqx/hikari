use hikari_spelling::{
    SpellMarkKind, WordSegment, WordSegmenter, check_text, check_text_and_brackets,
    is_all_upper_case, legacy_case_mapping, legacy_spelling_text, right_case,
};
use hikari_subtitle::SubtitleFormat;
use std::collections::BTreeSet;
use std::sync::Arc;

fn words(text: &str) -> Vec<(&str, bool, bool)> {
    legacy_spelling_text(false)
        .segment
        .segment(text)
        .into_iter()
        .map(|s| (&text[s.start..s.end], s.letters, s.number))
        .collect()
}

#[test]
fn follows_icu_word_rules() {
    assert_eq!(
        words("don't 3.14 abc123, 42!"),
        vec![
            ("don't", true, false),
            (" ", false, false),
            ("3.14", false, true),
            (" ", false, false),
            ("abc123", false, true),
            (",", false, false),
            (" ", false, false),
            ("42", false, true),
            ("!", false, false),
        ]
    );
    assert_eq!(words("4ever"), vec![("4ever", true, false)]);

    let pl = words("Zażółć 世界");
    assert_eq!(pl.len(), 3);
    assert_eq!(pl[0], ("Zażółć", true, false));
    assert_eq!(pl[2], ("世界", true, false));
    assert_eq!(
        words("ภาษา สวัสดี"),
        vec![
            ("ภาษา", true, false),
            (" ", false, false),
            ("สวัสดี", true, false),
        ]
    );

    let gothic = "a \u{10330}\u{10331} b";
    let segments = legacy_spelling_text(false).segment.segment(gothic);
    assert_eq!(segments.len(), 5);
    assert_eq!(
        &gothic[segments[2].start..segments[2].end],
        "\u{10330}\u{10331}"
    );
    assert!(segments[2].letters);
    assert_eq!(&gothic[segments[4].start..segments[4].end], "b");
    assert!(words("").is_empty());
}

#[test]
fn tag_aware_marks() {
    let spelling = legacy_spelling_text(false);
    let dictionary = ["gęślą", "don't"];
    let text = r"{\i1}Zażółć{\i0} gęślą don't\Ndont {\p1}m 0 0{\p0}";
    let marks = check_text_and_brackets(
        text,
        SubtitleFormat::Ass,
        &spelling.segment,
        Some(|w: &str| dictionary.contains(&w)),
        None,
    );
    assert_eq!(marks.marks.len(), 2);
    assert_eq!(&text[marks.marks[0].range.clone()], "Zażółć");
    assert_eq!(&text[marks.marks[1].range.clone()], "dont");
    match &marks.marks[0].kind {
        SpellMarkKind::Misspell(m) => assert_eq!(m.word, "Zażółć"),
        SpellMarkKind::Bracket => panic!("expected misspell"),
    }

    assert_eq!(right_case("żółw", "Zólw", spelling.cases), "żółw");
    assert!(!is_all_upper_case("ŻÓŁW", spelling.cases));
    let every_letter = legacy_spelling_text(true);
    assert_eq!(right_case("żółw", "Zólw", every_letter.cases), "Żółw");
    assert!(is_all_upper_case("ŻÓŁW", every_letter.cases));
}

#[test]
fn follows_the_interface_language() {
    let c = legacy_case_mapping(false);
    assert_eq!(c.to_lower('A'), 'a');
    assert_eq!(c.to_upper('z'), 'Z');
    assert_eq!(c.to_lower('Ł'), 'Ł');
    assert_eq!(c.to_upper('ł'), 'ł');
    assert_eq!(c.to_lower('À'), 'À');
    assert!(!c.is_upper('Ł'));
    assert!(c.is_upper('Q'));

    let e = legacy_case_mapping(true);
    assert_eq!(e.to_lower('Ł'), 'ł');
    assert_eq!(e.to_upper('ł'), 'Ł');
    assert_eq!(e.to_lower('Σ'), 'σ');
    assert!(e.is_upper('Ł'));
}

fn thai_dict(words: &[&str]) -> impl FnMut(&str) -> bool {
    let set: BTreeSet<String> = words.iter().map(|s| (*s).to_owned()).collect();
    move |w: &str| set.contains(w)
}

fn misspell_words_and_slices<'a>(
    text: &'a str,
    segmenter: &WordSegmenter,
    dict: &[&str],
) -> Vec<(String, &'a str)> {
    let marks = check_text_and_brackets(
        text,
        SubtitleFormat::Ass,
        segmenter,
        Some(thai_dict(dict)),
        None,
    );
    marks
        .marks
        .into_iter()
        .filter_map(|m| match m.kind {
            SpellMarkKind::Misspell(ms) => Some((ms.word, &text[m.range])),
            SpellMarkKind::Bracket => None,
        })
        .collect()
}

#[test]
fn thai_spaceless_sentences_reconcile_without_false_positives() {
    let seg = WordSegmenter::Icu;
    let dict = [
        "คง",
        "เพราะ",
        "ว่า",
        "แมง",
        "มุม",
        "ตัว",
        "นี้",
        "ที่",
        "เป็น",
        "ฉัน",
        "ยัง",
        "ไม่",
        "มี",
        "ชื่อ",
        "ไง",
        "ก็",
        "ดู",
        "น่า",
        "สนุก",
        "ดี",
        "ขอ",
        "ช่าง",
        "มัน",
        "ช่างมัน",
        "แล้ว",
        "กัน",
        "ออก",
        "ไป",
        "หา",
        "อะไร",
        "กิน",
        "หน่อย",
        "ละ",
        "พอ",
        "ท้อง",
        "หิว",
        "แรง",
        "ข้าว",
        "ต้ม",
        "แน่นอน",
        "อยู่",
        "แต่",
        "เดิม",
        "ได้",
        "ไหน",
        "แน่",
        "กรุงเทพ",
        "ผู้หญิง",
        "น้ำ",
    ];

    let sentence = "คงเพราะว่าแมงมุมตัวนี้ที่เป็นฉันยังไม่มีชื่อ?";
    let segmented = seg.segment(sentence);
    let letter_tokens: Vec<&str> = segmented
        .iter()
        .filter(|s| s.letters)
        .map(|s| &sentence[s.start..s.end])
        .collect();
    assert!(
        letter_tokens.len() >= 10,
        "expected spaceless Thai sentence to split into words, got {letter_tokens:?}"
    );
    for tok in &letter_tokens {
        let first = tok.chars().next().unwrap();
        assert!(
            !matches!(first, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}'),
            "combining mark split from base consonant in token {tok:?}"
        );
    }

    for line in [
        sentence,
        r"ยังไงก็ดูน่าสนุกดี\Nขอช่างมันแล้วกัน!",
        "ออกไปหาอะไรกินหน่อยละกัน",
        "พอท้องหิวคงไม่มีแรงข้าวต้มแน่นอน",
        "อยู่แต่ที่เดิม ๆ คงไม่ได้ไปไหนพอดี",
        "แน่ๆ กรุงเทพฯ ฯลฯ ๏ ๚ ๛ ฿๑๒๓๔๕๖๗๘๙๐",
        "ที่น้ำผู้หญิงก็แน่ๆ",
    ] {
        assert_eq!(
            misspell_words_and_slices(line, &seg, &dict),
            Vec::<(String, &str)>::new(),
            "unexpected false positive in {line:?}"
        );
        assert!(
            check_text(line, SubtitleFormat::Ass, &seg, Some(thai_dict(&dict))).is_empty(),
            "check_text flagged false positive in {line:?}"
        );
    }

    let marks_line = "แน่ๆ เดิม ๆ กรุงเทพฯ ฯลฯ ๏๚๛ ฿๑๒๓";
    let mark_segs = words(marks_line);
    assert!(mark_segs.contains(&("แน่", true, false)));
    assert!(mark_segs.contains(&("ๆ", false, false)));
    assert!(mark_segs.contains(&("กรุง", true, false)));
    assert!(mark_segs.contains(&("เทพ", true, false)));
    assert!(mark_segs.contains(&("ฯ", false, false)));
    assert!(mark_segs.contains(&("ฯลฯ", false, false)));
    assert!(mark_segs.contains(&("๑๒๓", false, true)));
    assert!(!mark_segs.iter().any(|&(tok, letters, _)| {
        letters && matches!(tok, "ๆ" | "ฯ" | "ฯลฯ" | "๏" | "๚" | "๛" | "฿")
    }));
}

#[test]
fn thai_typos_and_dictionary_boundary_reconciliation_preserve_exact_ranges() {
    let seg = WordSegmenter::Icu;
    let base_dict = [
        "คง",
        "เพราะ",
        "ว่า",
        "แมง",
        "มุม",
        "ตัว",
        "นี้",
        "ยัง",
        "ไง",
        "ก็",
        "ดู",
        "น่า",
        "สนุก",
        "ดี",
        "ไม่",
        "รู้",
        "ด้วย",
        "ซ้ำ",
        "จะ",
        "หรือ",
        "ต้อง",
        "ก่อน",
        "ถึง",
        "ชาติ",
        "เรา",
        "เป็น",
        "นี่",
        "นะ",
        "อยู่",
        "แล้ว",
        "ล่ะ",
    ];

    let typo_line = "คงเพราะว่าแมงมุทตัวนี้";
    let mut dict_with_mu = base_dict.to_vec();
    dict_with_mu.push("มุ");
    assert_eq!(
        misspell_words_and_slices(typo_line, &seg, &dict_with_mu),
        vec![("มุท".to_owned(), "มุท")]
    );
    let walk_typo = check_text(
        typo_line,
        SubtitleFormat::Ass,
        &seg,
        Some(thai_dict(&dict_with_mu)),
    );
    assert_eq!(walk_typo.len(), 1);
    assert_eq!(walk_typo[0].word, "มุท");
    assert_eq!(&typo_line[walk_typo[0].range.clone()], "มุท");

    let tagged = r"คงเพราะว่า{\i1}แมงมุท{\i0}ตัวนี้\Nยังไงก็ดูน่าสนุกดี";
    assert_eq!(
        misspell_words_and_slices(tagged, &seg, &dict_with_mu),
        vec![("มุท".to_owned(), "มุท")]
    );

    let mid_word_tagged = r"คงเพราะว่าแมง{\i1}มุท{\i0}ตัวนี้";
    let merged_seg = WordSegmenter::Custom(Arc::new(|text, out| {
        out.clear();
        let parts = ["คง", "เพราะว่า", "แมงมุทตัวนี้"];
        let mut cursor = 0;
        for part in parts {
            if let Some(rel) = text[cursor..].find(part) {
                let start = cursor + rel;
                let end = start + part.len();
                out.push(WordSegment {
                    start,
                    end,
                    letters: true,
                    number: false,
                });
                cursor = end;
            }
        }
    }));
    let dict_no_maeng = ["คง", "เพราะ", "ว่า", "แมงมุม", "ตัว", "นี้"];
    let split_marks = check_text_and_brackets(
        mid_word_tagged,
        SubtitleFormat::Ass,
        &merged_seg,
        Some(thai_dict(&dict_no_maeng)),
        None,
    );
    assert_eq!(split_marks.marks.len(), 2);
    assert_eq!(&mid_word_tagged[split_marks.marks[0].range.clone()], "แมง");
    assert_eq!(&mid_word_tagged[split_marks.marks[1].range.clone()], "มุท");
    match &split_marks.marks[0].kind {
        SpellMarkKind::Misspell(ms) => {
            assert_eq!(ms.word, "แมงมุท");
            assert_eq!(&mid_word_tagged[ms.range.clone()], r"แมง{\i1}มุท");
        }
        SpellMarkKind::Bracket => panic!("expected misspell"),
    }
    assert_eq!(
        misspell_words_and_slices(typo_line, &merged_seg, &dict_no_maeng),
        vec![("แมงมุท".to_owned(), "แมงมุท")]
    );

    let whole_token_seg = WordSegmenter::Custom(Arc::new(|text, out| {
        out.clear();
        out.push(WordSegment {
            start: 0,
            end: text.len(),
            letters: true,
            number: false,
        });
    }));
    for merged_word in ["เพราะว่า", "ตัวนี้", "อยู่แล้ว", "แล้วล่ะ"]
    {
        assert_eq!(
            misspell_words_and_slices(merged_word, &whole_token_seg, &base_dict),
            Vec::<(String, &str)>::new(),
            "expected subword split to accept {merged_word:?}"
        );
    }

    let oov_line = "หรือว่าต้องเลเวลอัปก่อนถึงจะรู้?";
    assert_eq!(
        misspell_words_and_slices(oov_line, &seg, &base_dict),
        vec![("เลเวลอัป".to_owned(), "เลเวลอัป")]
    );
    let mut dict_with_levelup = base_dict.to_vec();
    dict_with_levelup.push("เลเวลอัป");
    assert_eq!(
        misspell_words_and_slices(oov_line, &seg, &dict_with_levelup),
        Vec::<(String, &str)>::new()
    );

    let shifted_line = "ไม่รู้ด้วยซ้ำว่าจะอัปเลเวลยังไง";
    assert_eq!(
        misspell_words_and_slices(shifted_line, &seg, &base_dict),
        vec![("อัปเลเวล".to_owned(), "อัปเลเวล")]
    );
    let mut dict_split_up_level = base_dict.to_vec();
    dict_split_up_level.extend(["อัป", "เลเวล"]);
    assert_eq!(
        misspell_words_and_slices(shifted_line, &seg, &dict_split_up_level),
        Vec::<(String, &str)>::new()
    );
    let mut dict_compound_up_level = base_dict.to_vec();
    dict_compound_up_level.push("อัปเลเวล");
    assert_eq!(
        misspell_words_and_slices(shifted_line, &seg, &dict_compound_up_level),
        Vec::<(String, &str)>::new()
    );

    assert_eq!(
        misspell_words_and_slices("ไม่มี", &seg, &["ไม่มี"]),
        Vec::<(String, &str)>::new()
    );

    let two_seg_custom = WordSegmenter::Custom(Arc::new(|text, out| {
        out.clear();
        let a = "เกม".len();
        out.push(WordSegment {
            start: 0,
            end: a,
            letters: true,
            number: false,
        });
        out.push(WordSegment {
            start: a,
            end: text.len(),
            letters: true,
            number: false,
        });
    }));
    assert_eq!(
        misspell_words_and_slices("เกมเมอร์", &two_seg_custom, &["เกม", "เกมเมอร์"]),
        Vec::<(String, &str)>::new()
    );

    let three_seg_custom = WordSegmenter::Custom(Arc::new(|text, out| {
        out.clear();
        let a = "เล".len();
        let b = a + "เวล".len();
        for (start, end) in [(0, a), (a, b), (b, text.len())] {
            out.push(WordSegment {
                start,
                end,
                letters: true,
                number: false,
            });
        }
    }));
    assert_eq!(
        misspell_words_and_slices("เลเวลอัป", &three_seg_custom, &["เลเวลอัป"]),
        Vec::<(String, &str)>::new()
    );

    let long_gibberish = "กข".repeat(40);
    let long_marks = misspell_words_and_slices(&long_gibberish, &seg, &base_dict);
    assert!(!long_marks.is_empty());

    for (sample, mark) in [("ສະບາຍດີບໍ່ໆ", "ໆ"), ("မင်္ဂလာပါ။", "။"), ("សួស្តីកម្ពុជា។", "។")]
    {
        let segs = words(sample);
        assert!(
            segs.iter().any(|&(_, letters, _)| letters),
            "expected letter segments for {sample:?}"
        );
        assert!(
            segs.contains(&(mark, false, false)),
            "expected {mark:?} to be non-letter punctuation in {segs:?}"
        );
    }
}
