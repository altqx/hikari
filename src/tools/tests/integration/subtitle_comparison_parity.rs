use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_subtitle::Line;
use hikari_tools::subtitle_comparison::{
    ComparedDocument, ComparisonResult, LEGACY_TEXT_UNITS, LineComparison, MarkedRun, TextUnits,
    compare_subtitles, compare_texts_u16, compare_texts_u32, compared_text, marked_run,
};

const STYLES_HEADER: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
";

const STYLE_REST: &str = ",Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n";

fn styles_section(names: &[&str]) -> String {
    let mut out = String::from(STYLES_HEADER);
    for name in names {
        out.push_str("Style: ");
        out.push_str(name);
        out.push_str(STYLE_REST);
    }
    out
}

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn first_doc() -> SubtitleDocument {
    let mut text = styles_section(&["Default", "Sign"]);
    text.push_str(
        "\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,two\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n",
    );
    load(&text)
}

fn second_doc() -> SubtitleDocument {
    let mut text = styles_section(&["Sign", "Other", "Default"]);
    text.push_str(
        "\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
         Dialogue: 0,0:00:03.50,0:00:04.00,Sign,,0,0,0,,too\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Sign,,0,0,0,,three\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,four\n",
    );
    load(&text)
}

fn states(rows: &[LineComparison]) -> String {
    rows.iter()
        .map(|r| {
            if r.mismatch() {
                'x'
            } else if r.is_match() {
                '='
            } else {
                '.'
            }
        })
        .collect()
}

fn pairs(result: &ComparisonResult) -> String {
    let mut out = String::new();
    for (i, row) in result.first.iter().enumerate() {
        if let Some(j) = row.matched_row {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&format!("{i}-{j}"));
            assert_eq!(result.second[j].matched_row, Some(i));
        }
    }
    out
}

fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn u32s(s: &str) -> Vec<u32> {
    s.chars().map(u32::from).collect()
}

fn legacy_compare_texts<T: PartialEq>(
    first_compare: &mut LineComparison,
    second_compare: &mut LineComparison,
    first: &[T],
    second: &[T],
) {
    if first == second {
        first_compare.differences = false;
        second_compare.differences = false;
        return;
    }
    first_compare.marks.push(1);
    second_compare.marks.push(1);
    let l1 = first.len();
    let l2 = second.len();
    let w = l2 + 1;
    let mut dpt = vec![0usize; (l1 + 1) * w];
    for i1 in 1..=l1 {
        for i2 in 1..=l2 {
            if first[l1 - i1] == second[l2 - i2] {
                dpt[w * i1 + i2] = dpt[w * (i1 - 1) + (i2 - 1)] + 1;
            } else if dpt[w * (i1 - 1) + i2] > dpt[w * i1 + (i2 - 1)] {
                dpt[w * i1 + i2] = dpt[w * (i1 - 1) + i2];
            } else {
                dpt[w * i1 + i2] = dpt[w * i1 + (i2 - 1)];
            }
        }
    }
    let mut sfirst = -1i32;
    let mut ssecond = -1i32;
    let mut i1 = l1;
    let mut i2 = l2;
    loop {
        if i1 > 0 && i2 > 0 && first[l1 - i1] == second[l2 - i2] {
            if sfirst >= 0 {
                first_compare.marks.push(sfirst);
                first_compare.marks.push((l1 - i1) as i32 - 1);
                sfirst = -1;
            }
            if ssecond >= 0 {
                second_compare.marks.push(ssecond);
                second_compare.marks.push((l2 - i2) as i32 - 1);
                ssecond = -1;
            }
            i1 -= 1;
            i2 -= 1;
            continue;
        }
        if i1 > 0 && (i2 == 0 || dpt[w * (i1 - 1) + i2] >= dpt[w * i1 + (i2 - 1)]) {
            if sfirst == -1 {
                sfirst = (l1 - i1) as i32;
            }
            i1 -= 1;
            continue;
        }
        if i2 > 0 && (i1 == 0 || dpt[w * (i1 - 1) + i2] < dpt[w * i1 + (i2 - 1)]) {
            if ssecond == -1 {
                ssecond = (l2 - i2) as i32;
            }
            i2 -= 1;
            continue;
        }
        break;
    }
    if sfirst >= 0 {
        first_compare.marks.push(sfirst);
        first_compare.marks.push((l1 - i1) as i32 - 1);
    }
    if ssecond >= 0 {
        second_compare.marks.push(ssecond);
        second_compare.marks.push((l2 - i2) as i32 - 1);
    }
}

// parity: CompareTexts.EqualTextsMatch
#[test]
fn equal_texts_match() {
    let mut x = LineComparison::default();
    let mut y = LineComparison::default();
    compare_texts_u16(&mut x, &mut y, &u16s("same"), &u16s("same"));
    assert!(!x.differences);
    assert!(!y.differences);
    assert!(x.marks.is_empty());
    assert!(x.is_match());
    assert!(!x.mismatch());
}

// parity: CompareTexts.OffsetsAreUtf16CodeUnits
#[test]
fn offsets_are_utf16_code_units() {
    let mut x = LineComparison::default();
    let mut y = LineComparison::default();
    compare_texts_u16(&mut x, &mut y, &u16s("a\u{1F600}b"), &u16s("ab"));
    assert_eq!(x.marks, vec![1, 1, 2]);
    assert_eq!(y.marks, vec![1]);

    let mut p = LineComparison::default();
    let mut q = LineComparison::default();
    compare_texts_u16(&mut p, &mut q, &u16s("\u{1F600}"), &u16s("\u{1F601}"));
    assert_eq!(p.marks, vec![1, 1, 1]);
}

// parity: CompareTexts.OffsetsAreCodePointsOnTheLinuxBuild
#[test]
fn offsets_are_code_points_on_the_linux_build() {
    let mut x = LineComparison::default();
    let mut y = LineComparison::default();
    compare_texts_u32(&mut x, &mut y, &u32s("a\u{1F600}b"), &u32s("ab"));
    assert_eq!(x.marks, vec![1, 1, 1]);
    assert_eq!(y.marks, vec![1]);

    let mut p = LineComparison::default();
    let mut q = LineComparison::default();
    compare_texts_u32(&mut p, &mut q, &u32s("\u{1F600}"), &u32s("\u{1F601}"));
    assert_eq!(p.marks, vec![1, 0, 0]);
}

// parity: CompareTexts.EachPlatformCountsAsItsLegacyBuild
#[test]
fn each_platform_counts_as_its_legacy_build() {
    #[cfg(windows)]
    assert_eq!(LEGACY_TEXT_UNITS, TextUnits::Utf16);
    #[cfg(not(windows))]
    assert_eq!(LEGACY_TEXT_UNITS, TextUnits::CodePoints);

    let a = load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\u{1F600}y\n");
    let b = load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\u{1F601}y\n");
    let first = ComparedDocument {
        document: &a,
        selected: BTreeSet::new(),
        translation_mode: false,
    };
    let second = ComparedDocument {
        document: &b,
        selected: BTreeSet::new(),
        translation_mode: false,
    };
    assert_eq!(
        compare_subtitles(&first, &second, 0, &[], TextUnits::Utf16).first[0].marks,
        vec![1, 2, 2]
    );
    assert_eq!(
        compare_subtitles(&first, &second, 0, &[], TextUnits::CodePoints).first[0].marks,
        vec![1, 1, 1]
    );
}

// parity: CompareTexts.MarkedRunsInTheShownText
#[test]
fn marked_runs_in_the_shown_text() {
    let shown = u16s("a\u{1F600}b\u{1F601}");
    assert_eq!(
        marked_run(&shown, 1, 1, TextUnits::CodePoints),
        Some(MarkedRun {
            start: 1,
            length: 2
        })
    );
    assert_eq!(
        marked_run(&shown, 2, 3, TextUnits::CodePoints),
        Some(MarkedRun {
            start: 3,
            length: 3
        })
    );
    assert_eq!(
        marked_run(&shown, 0, 9, TextUnits::CodePoints),
        Some(MarkedRun {
            start: 0,
            length: 6
        })
    );
    assert_eq!(
        marked_run(&shown, 3, 3, TextUnits::CodePoints),
        Some(MarkedRun {
            start: 4,
            length: 2
        })
    );
    assert_eq!(marked_run(&shown, 4, 4, TextUnits::CodePoints), None);
    assert_eq!(
        marked_run(&shown, 1, 1, TextUnits::Utf16),
        Some(MarkedRun {
            start: 1,
            length: 1
        })
    );
    assert_eq!(
        marked_run(&shown, 2, 3, TextUnits::Utf16),
        Some(MarkedRun {
            start: 2,
            length: 2
        })
    );
    assert_eq!(
        marked_run(&shown, 4, 9, TextUnits::Utf16),
        Some(MarkedRun {
            start: 4,
            length: 2
        })
    );
    assert_eq!(marked_run(&shown, 6, 6, TextUnits::Utf16), None);
    assert_eq!(marked_run(&[], 0, 0, TextUnits::CodePoints), None);
    assert_eq!(marked_run(&[], 0, 0, TextUnits::Utf16), None);
}

// parity: CompareTexts.AgreesWithTheLegacyTranscription
#[test]
fn agrees_with_the_legacy_transcription() {
    let mut seed = 193u64;
    let mut next_u64 = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed
    };
    let alphabet = [b'a' as u16, b'b' as u16, b' ' as u16, b'{' as u16];
    for _ in 0..4_000 {
        let la = (next_u64() % 13) as usize;
        let lb = (next_u64() % 13) as usize;
        let a: Vec<u16> = (0..la)
            .map(|_| alphabet[(next_u64() % 4) as usize])
            .collect();
        let b: Vec<u16> = (0..lb)
            .map(|_| alphabet[(next_u64() % 4) as usize])
            .collect();
        let (mut x, mut y, mut lx, mut ly) = (
            LineComparison::default(),
            LineComparison::default(),
            LineComparison::default(),
            LineComparison::default(),
        );
        compare_texts_u16(&mut x, &mut y, &a, &b);
        legacy_compare_texts(&mut lx, &mut ly, &a, &b);
        assert_eq!(x, lx);
        assert_eq!(y, ly);
    }
    let astral = ['a' as u32, 0x1F600, 0x1F601, ' ' as u32];
    for _ in 0..4_000 {
        let la = (next_u64() % 13) as usize;
        let lb = (next_u64() % 13) as usize;
        let a: Vec<u32> = (0..la).map(|_| astral[(next_u64() % 4) as usize]).collect();
        let b: Vec<u32> = (0..lb).map(|_| astral[(next_u64() % 4) as usize]).collect();
        let (mut x, mut y, mut lx, mut ly) = (
            LineComparison::default(),
            LineComparison::default(),
            LineComparison::default(),
            LineComparison::default(),
        );
        compare_texts_u32(&mut x, &mut y, &a, &b);
        legacy_compare_texts(&mut lx, &mut ly, &a, &b);
        assert_eq!(x, lx);
        assert_eq!(y, ly);
    }
}

// parity: CompareTexts.TheTranslationIsComparedInTranslationMode
#[test]
fn the_translation_is_compared_in_translation_mode() {
    let mut line = Line {
        text: b"original".to_vec(),
        ..Line::default()
    };
    assert_eq!(compared_text(&line, true), u16s("original"));
    line.translation = b"translated".to_vec();
    assert_eq!(compared_text(&line, true), u16s("translated"));
    assert_eq!(compared_text(&line, false), u16s("original"));
}

// parity: ComparisonTest.WithoutCriteriaLinesPairInOrder
#[test]
fn without_criteria_lines_pair_in_order() {
    let a = first_doc();
    let b = second_doc();
    let r = compare_subtitles(
        &ComparedDocument {
            document: &a,
            selected: BTreeSet::new(),
            translation_mode: false,
        },
        &ComparedDocument {
            document: &b,
            selected: BTreeSet::new(),
            translation_mode: false,
        },
        0,
        &[],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(pairs(&r), "0-0 1-1 2-2");
    assert_eq!(states(&r.first), "=x=");
    assert_eq!(states(&r.second), "=x=.");
}

#[test]
fn large_lines_exceeding_diff_cell_cap_mark_different_without_oom() {
    let mut a = LineComparison::default();
    let mut b = LineComparison::default();
    let first: Vec<u16> = vec![b'a' as u16; 3_000];
    let second: Vec<u16> = vec![b'b' as u16; 3_000];
    compare_texts_u16(&mut a, &mut b, &first, &second);
    assert!(a.differences);
    assert!(b.differences);
    assert_eq!(a.marks, vec![1]);
    assert_eq!(b.marks, vec![1]);
}
