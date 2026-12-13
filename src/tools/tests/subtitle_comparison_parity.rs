use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_subtitle::{Line, LineId, LineVisibility, SharedLine};
use hikari_tools::subtitle_comparison::{
    ComparedDocument, ComparisonResult, LEGACY_TEXT_UNITS, LineComparison, MarkedRun,
    SubtitleComparison, TextUnits, common_styles, compare_by, compare_subtitles, compare_texts_u16,
    compare_texts_u32, compared_text, marked_run,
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

fn row_id(doc: &SubtitleDocument, i: usize) -> LineId {
    doc.lines().nth(i).expect("row").id
}

fn edit_line(doc: &mut SubtitleDocument, id: LineId, f: impl FnOnce(&mut Line)) {
    let existing = doc.line(id).expect("line");
    let mut next = (**existing).clone();
    f(&mut next);
    doc.replace_line(SharedLine::new(next));
}

fn edit_row(doc: &mut SubtitleDocument, i: usize, f: impl FnOnce(&mut Line)) {
    let id = row_id(doc, i);
    edit_line(doc, id, f);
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo")
        .to_path_buf()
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

// parity: CompareTexts.RangesOfTheDifferingCharacters
#[test]
fn ranges_of_the_differing_characters() {
    let mut x = LineComparison::default();
    let mut y = LineComparison::default();
    compare_texts_u16(&mut x, &mut y, &u16s("cat"), &u16s("cut"));
    assert_eq!(x.marks, vec![1, 1, 1]);
    assert_eq!(y.marks, vec![1, 1, 1]);
    assert!(x.differences);
    assert!(x.mismatch());

    let mut p = LineComparison::default();
    let mut q = LineComparison::default();
    compare_texts_u16(
        &mut p,
        &mut q,
        &u16s("I saw a cat."),
        &u16s("I sawed the cat!"),
    );
    assert_eq!(p.marks, vec![1, 6, 6, 11, 11]);
    assert_eq!(q.marks, vec![1, 5, 6, 8, 10, 15, 15]);
}

// parity: CompareTexts.ATextContainedInTheOtherIsStillAMismatch
#[test]
fn a_text_contained_in_the_other_is_still_a_mismatch() {
    let mut x = LineComparison::default();
    let mut y = LineComparison::default();
    compare_texts_u16(&mut x, &mut y, &u16s("abc"), &u16s("abcde"));
    assert_eq!(x.marks, vec![1]);
    assert_eq!(y.marks, vec![1, 3, 4]);
    assert!(x.mismatch());

    let mut e = LineComparison::default();
    let mut f = LineComparison::default();
    compare_texts_u16(&mut e, &mut f, &u16s(""), &u16s("x"));
    assert_eq!(e.marks, vec![1]);
    assert_eq!(f.marks, vec![1, 0, 0]);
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

// parity: ComparisonTest.ByTimes
#[test]
fn by_times() {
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
        compare_by::TIMES,
        &[],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(pairs(&r), "0-0 2-2");
    assert_eq!(states(&r.first), "=.=");
    assert_eq!(states(&r.second), "=.=.");
}

// parity: ComparisonTest.ByStyles
#[test]
fn by_styles() {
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
        compare_by::STYLES,
        &[],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(pairs(&r), "0-0 1-1 2-3");
    assert_eq!(states(&r.first), "=xx");
    assert_eq!(states(&r.second), "=x.x");
}

// parity: ComparisonTest.BySelectedStyles
#[test]
fn by_selected_styles() {
    let a = first_doc();
    let b = second_doc();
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
    let r = compare_subtitles(&first, &second, 0, &[b"Sign".to_vec()], LEGACY_TEXT_UNITS);
    assert_eq!(pairs(&r), "1-1");
    assert_eq!(states(&r.first), ".x.");
    assert_eq!(states(&r.second), ".x..");
    assert_eq!(
        pairs(&compare_subtitles(
            &first,
            &second,
            compare_by::CHOSEN_STYLES,
            &[],
            LEGACY_TEXT_UNITS
        )),
        "0-0 1-1 2-2"
    );
}

// parity: ComparisonTest.ByVisibleLines
#[test]
fn by_visible_lines() {
    let mut a = first_doc();
    let mut b = second_doc();
    edit_row(&mut a, 1, |l| l.visibility = LineVisibility::Hidden);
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
        compare_by::VISIBLE,
        &[],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(pairs(&r), "0-0 2-1");
    assert_eq!(states(&r.first), "=.x");

    edit_row(&mut b, 1, |l| l.visibility = LineVisibility::Hidden);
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
        compare_by::VISIBLE,
        &[],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(pairs(&r), "0-0 2-2");
    assert_eq!(states(&r.second), "=.=.");
    assert_eq!(
        pairs(&compare_subtitles(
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
            LEGACY_TEXT_UNITS
        )),
        "0-0 1-1 2-2"
    );

    edit_row(&mut a, 1, |l| l.visibility = LineVisibility::VisibleBlock);
    assert_eq!(
        pairs(&compare_subtitles(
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
            compare_by::VISIBLE,
            &[],
            LEGACY_TEXT_UNITS
        )),
        "0-0 1-2 2-3"
    );
}

// parity: ComparisonTest.BySelections
#[test]
fn by_selections() {
    let a = first_doc();
    let b = second_doc();
    let selected_a = BTreeSet::from([row_id(&a, 1), row_id(&a, 2)]);
    let selected_b = BTreeSet::from([row_id(&b, 0), row_id(&b, 2)]);
    let r = compare_subtitles(
        &ComparedDocument {
            document: &a,
            selected: selected_a,
            translation_mode: false,
        },
        &ComparedDocument {
            document: &b,
            selected: selected_b,
            translation_mode: false,
        },
        compare_by::SELECTIONS,
        &[],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(pairs(&r), "1-0 2-2");
    assert_eq!(states(&r.first), ".x=");
    assert_eq!(states(&r.second), "x.=.");
}

// parity: ComparisonTest.CriteriaCombine
#[test]
fn criteria_combine() {
    let a = first_doc();
    let mut b = second_doc();
    let empty_a = ComparedDocument {
        document: &a,
        selected: BTreeSet::new(),
        translation_mode: false,
    };
    let empty_b = ComparedDocument {
        document: &b,
        selected: BTreeSet::new(),
        translation_mode: false,
    };
    assert_eq!(
        pairs(&compare_subtitles(
            &empty_a,
            &empty_b,
            compare_by::TIMES | compare_by::STYLES,
            &[],
            LEGACY_TEXT_UNITS
        )),
        "0-0"
    );
    let sel_a = BTreeSet::from([row_id(&a, 0), row_id(&a, 2)]);
    let sel_b = BTreeSet::from([row_id(&b, 0), row_id(&b, 1), row_id(&b, 2), row_id(&b, 3)]);
    assert_eq!(
        pairs(&compare_subtitles(
            &ComparedDocument {
                document: &a,
                selected: sel_a.clone(),
                translation_mode: false,
            },
            &ComparedDocument {
                document: &b,
                selected: sel_b.clone(),
                translation_mode: false,
            },
            compare_by::SELECTIONS | compare_by::TIMES,
            &[],
            LEGACY_TEXT_UNITS
        )),
        "0-0 2-2"
    );
    assert_eq!(
        pairs(&compare_subtitles(
            &ComparedDocument {
                document: &a,
                selected: sel_a.clone(),
                translation_mode: false,
            },
            &ComparedDocument {
                document: &b,
                selected: sel_b.clone(),
                translation_mode: false,
            },
            compare_by::SELECTIONS | compare_by::STYLES,
            &[],
            LEGACY_TEXT_UNITS
        )),
        "0-0 2-3"
    );
    edit_row(&mut b, 3, |l| l.visibility = LineVisibility::Hidden);
    assert_eq!(
        pairs(&compare_subtitles(
            &ComparedDocument {
                document: &a,
                selected: sel_a,
                translation_mode: false,
            },
            &ComparedDocument {
                document: &b,
                selected: sel_b,
                translation_mode: false,
            },
            compare_by::SELECTIONS | compare_by::STYLES | compare_by::VISIBLE,
            &[],
            LEGACY_TEXT_UNITS
        )),
        "0-0"
    );
    assert_eq!(
        pairs(&compare_subtitles(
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
            compare_by::TIMES,
            &[b"Default".to_vec(), b"Sign".to_vec()],
            LEGACY_TEXT_UNITS
        )),
        "0-0"
    );
}

// parity: ComparisonTest.TranslationModeComparesTheTranslations
#[test]
fn translation_mode_compares_the_translations() {
    let mut a = first_doc();
    let b = second_doc();
    edit_row(&mut a, 1, |l| l.translation = b"too".to_vec());
    let r = compare_subtitles(
        &ComparedDocument {
            document: &a,
            selected: BTreeSet::new(),
            translation_mode: true,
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
    assert_eq!(states(&r.first), "===");
    let plain = compare_subtitles(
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
    assert_eq!(states(&plain.first), "=x=");
}

// parity: ComparisonTest.TheDocumentsAreNotChanged
#[test]
fn the_documents_are_not_changed() {
    let a = first_doc();
    let b = second_doc();
    let before = b.lines().count();
    let text = b.lines().nth(1).unwrap().text.clone();
    let _ = compare_subtitles(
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
        compare_by::TIMES | compare_by::VISIBLE,
        &[b"Sign".to_vec()],
        LEGACY_TEXT_UNITS,
    );
    assert_eq!(b.lines().count(), before);
    assert_eq!(b.lines().nth(1).unwrap().text, text);
    assert!(!b.lines().nth(1).unwrap().edited);
}

// parity: ComparisonTest.CommonStyles
#[test]
fn common_styles_order() {
    let a = first_doc();
    let b = second_doc();
    assert_eq!(
        common_styles(&a, &b),
        vec![b"Default".to_vec(), b"Sign".to_vec()]
    );
    assert_eq!(
        common_styles(&b, &a),
        vec![b"Sign".to_vec(), b"Default".to_vec()]
    );
}

// parity: ComparisonMenu.OpeningTheMenuAddsTheCheckedStyles
#[test]
fn opening_the_menu_adds_the_checked_styles() {
    let mut c = SubtitleComparison::new();
    let common = vec![b"Default".to_vec(), b"Sign".to_vec()];
    let items = c.open_menu(&common, &[b"Sign".to_vec(), b"Missing".to_vec()]);
    assert_eq!(items.len(), 2);
    assert!(!items[0].checked);
    assert!(items[1].checked);
    assert!(c.chosen_styles_shown());
    assert_eq!(c.chosen_styles(), &[b"Sign".to_vec()]);

    let mut kind = compare_by::CHOSEN_STYLES;
    kind = c.toggle_style(kind, b"Sign", false);
    assert!(c.chosen_styles().is_empty());
    assert_eq!(kind, 0);
    kind = c.toggle_style(kind, b"Default", true);
    assert_eq!(c.chosen_styles(), &[b"Default".to_vec()]);
    assert_eq!(kind, compare_by::CHOSEN_STYLES);

    let mut twice = SubtitleComparison::new();
    twice.open_menu(&common, &[b"Sign".to_vec()]);
    twice.open_menu(&common, &[b"Sign".to_vec()]);
    assert_eq!(twice.chosen_styles(), &[b"Sign".to_vec()]);
    let kind = twice.toggle_style(
        compare_by::CHOSEN_STYLES | compare_by::TIMES,
        b"Sign",
        false,
    );
    assert!(twice.chosen_styles().is_empty());
    assert_eq!(kind, compare_by::TIMES);

    let mut kept = SubtitleComparison::new();
    kept.open_menu(&common, &[b"Sign".to_vec()]);
    kept.open_menu(&[b"Other".to_vec()], &[b"Sign".to_vec()]);
    assert_eq!(kept.chosen_styles(), &[b"Sign".to_vec()]);
}

// parity: ComparisonMenu.BitsFlip
#[test]
fn bits_flip() {
    let mut c = SubtitleComparison::new();
    assert_eq!(c.toggle_style(compare_by::CHOSEN_STYLES, b"X", false), 0);
    assert_eq!(
        c.toggle_style(compare_by::CHOSEN_STYLES, b"X", true),
        compare_by::CHOSEN_STYLES
    );
    assert_eq!(
        SubtitleComparison::toggle_bit(compare_by::TIMES, compare_by::TIMES),
        0
    );
    assert_eq!(
        SubtitleComparison::toggle_bit(compare_by::TIMES, compare_by::VISIBLE),
        compare_by::TIMES | compare_by::VISIBLE
    );
}

// parity: ComparisonTest.TablesFollowCompareRemoveAndReplace
#[test]
fn tables_follow_compare_remove_and_replace() {
    let a = first_doc();
    let b = second_doc();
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
    let mut c = SubtitleComparison::new();
    assert!(!c.active());
    c.compare(1, 2, &first, &second, 0);
    assert!(c.active());
    assert_eq!(states(c.table(1).unwrap()), "=x=");
    assert_eq!(states(c.table(2).unwrap()), "=x=.");

    let snap = c.snapshot_for(1, &a, false);
    assert!(snap.is_active());
    assert!(snap.for_line(row_id(&a, 0)).unwrap().is_match());
    assert!(snap.for_line(row_id(&a, 1)).unwrap().is_mismatch());

    c.compare(1, 3, &first, &second, compare_by::TIMES);
    assert_eq!(c.first(), Some(1));
    assert!(c.table(1).is_some());
    assert!(c.table(2).is_none());

    c.compare(3, 4, &first, &second, compare_by::TIMES);
    assert!(c.table(1).is_none());
    assert!(c.table(3).is_some());

    c.remove();
    assert!(!c.active());
    assert!(c.tabled().is_empty());
    assert!(c.first().is_none());
    c.remove();
    assert!(c.tabled().is_empty());

    c.compare(1, 2, &first, &second, 0);
    c.forget(1);
    assert!(c.table(1).is_none());
    c.remove();

    c.compare(1, 2, &first, &second, 0);
    c.replaced(1, 3);
    assert!(c.table(1).is_none());
    assert!(c.table(3).is_none());
    assert!(c.table(2).is_some());
    assert_eq!(c.first(), Some(3));
    assert!(c.active());
    c.recompare(&first, &second, 0);
    assert!(c.table(3).is_some());
}

struct CaseLine {
    start: i32,
    end: i32,
    visibility: i32,
    selected: bool,
    style: String,
    text: String,
    translation: String,
}

struct CaseRun {
    kind: i32,
    styles: Vec<Vec<u8>>,
    tl1: bool,
    tl2: bool,
}

struct Case {
    name: String,
    first: Vec<CaseLine>,
    second: Vec<CaseLine>,
    runs: Vec<CaseRun>,
}

fn read_cases(path: &std::path::Path) -> Vec<Case> {
    let text = fs::read_to_string(path).expect("cases");
    let mut cases: Vec<Case> = Vec::new();
    let mut tl1 = false;
    let mut tl2 = false;
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut f: Vec<&str> = line.split('\t').collect();
        if f.len() == 1
            && let Some((head, tail)) = line.split_once(' ')
        {
            f = vec![head, tail];
        }
        match f[0] {
            "case" => {
                cases.push(Case {
                    name: f[1].to_owned(),
                    first: Vec::new(),
                    second: Vec::new(),
                    runs: Vec::new(),
                });
                tl1 = false;
                tl2 = false;
            }
            "first" | "second" => {
                let l = CaseLine {
                    start: f[1].parse().expect("start"),
                    end: f[2].parse().expect("end"),
                    style: f[3].to_owned(),
                    visibility: f[4].parse().expect("vis"),
                    selected: f[5] == "1",
                    text: f[6].to_owned(),
                    translation: f.get(7).copied().unwrap_or("").to_owned(),
                };
                let cur = cases.last_mut().expect("case");
                if f[0] == "first" {
                    cur.first.push(l);
                } else {
                    cur.second.push(l);
                }
            }
            "tl" => {
                tl1 = f[1] == "1";
                tl2 = f[2] == "1";
            }
            "run" => {
                let styles = f
                    .get(2)
                    .copied()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.split(',').map(|st| st.as_bytes().to_vec()).collect())
                    .unwrap_or_default();
                cases.last_mut().expect("case").runs.push(CaseRun {
                    kind: f[1].parse().expect("type"),
                    styles,
                    tl1,
                    tl2,
                });
            }
            _ => {}
        }
    }
    cases
}

fn ass_time(ms: i32) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1_000) % 60,
        (ms % 1_000) / 10
    )
}

fn case_document(lines: &[CaseLine]) -> (SubtitleDocument, BTreeSet<LineId>) {
    let mut ass = String::from("[Events]\n");
    for l in lines {
        ass.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,x\n",
            ass_time(l.start),
            ass_time(l.end)
        ));
    }
    let mut d = load(&ass);
    assert_eq!(d.lines().count(), lines.len());
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    let mut selected = BTreeSet::new();
    for (i, l) in lines.iter().enumerate() {
        let id = ids[i];
        edit_line(&mut d, id, |r| {
            r.style = l.style.as_bytes().to_vec();
            r.text = l.text.as_bytes().to_vec();
            r.translation = l.translation.as_bytes().to_vec();
            r.visibility = match l.visibility {
                0 => LineVisibility::Hidden,
                2 => LineVisibility::VisibleBlock,
                _ => LineVisibility::Visible,
            };
        });
        if l.selected {
            selected.insert(id);
        }
    }
    (d, selected)
}

fn observed_form(rows: &[LineComparison]) -> serde_json::Value {
    let out: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let mut r = vec![
                serde_json::json!(row.matched_row.map_or(-1i64, |v| v as i64)),
                serde_json::json!(i32::from(row.differences)),
            ];
            for &mark in &row.marks {
                r.push(serde_json::json!(mark));
            }
            serde_json::Value::Array(r)
        })
        .collect();
    serde_json::Value::Array(out)
}

// parity: LegacyComparisonCapture.ReplaysTheLegacyObservations
#[test]
fn replays_the_legacy_observations() {
    let root = repo_root();
    let cases = read_cases(&root.join("tests/fixtures/legacy-cases/inputs/comparison-cases.txt"));
    assert!(cases.len() >= 14);
    let obs_text = fs::read_to_string(root.join(
        "tests/fixtures/legacy-observations/local-r1-comparison-20261005/observations.jsonl",
    ))
    .expect("observations");
    let mut observed: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for line in obs_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let obj: serde_json::Value = serde_json::from_str(trimmed).expect("json");
        let name = obj["case"].as_str().expect("case").to_owned();
        let runs = obj["runs"].as_array().expect("runs").clone();
        observed.insert(name, runs);
    }
    assert_eq!(observed.len(), cases.len());

    let mut runs = 0usize;
    let mut rows = 0usize;
    let mut widths_differ = BTreeSet::new();
    for c in &cases {
        let legacy_runs = observed.get(&c.name).expect("case observed");
        assert_eq!(legacy_runs.len(), c.runs.len());
        let (a, selected1) = case_document(&c.first);
        let (b, selected2) = case_document(&c.second);
        for (n, run) in c.runs.iter().enumerate() {
            let legacy = &legacy_runs[n];
            assert_eq!(legacy["type"].as_i64().unwrap() as i32, run.kind);
            assert_eq!(legacy["styles"].as_array().unwrap().len(), run.styles.len());
            let on_linux = &legacy["linux"];
            let on_windows = if legacy["windows"].is_string() {
                on_linux
            } else {
                widths_differ.insert(c.name.clone());
                &legacy["windows"]
            };
            let first = ComparedDocument {
                document: &a,
                selected: selected1.clone(),
                translation_mode: run.tl1,
            };
            let second = ComparedDocument {
                document: &b,
                selected: selected2.clone(),
                translation_mode: run.tl2,
            };
            for (units, build) in [
                (TextUnits::Utf16, on_windows),
                (TextUnits::CodePoints, on_linux),
            ] {
                assert!(build["unchanged"].as_bool().unwrap());
                assert!(build["repeatable"].as_bool().unwrap());
                let result = compare_subtitles(&first, &second, run.kind, &run.styles, units);
                assert_eq!(
                    observed_form(&result.first),
                    build["first"],
                    "case {} run {} ({units:?}) first",
                    c.name,
                    n
                );
                assert_eq!(
                    observed_form(&result.second),
                    build["second"],
                    "case {} run {} ({units:?}) second",
                    c.name,
                    n
                );
                runs += 1;
                rows += result.first.len() + result.second.len();
            }
        }
    }
    assert_eq!(runs, 2 * 207);
    assert_eq!(rows, 2 * 4_239);
    assert_eq!(
        widths_differ,
        BTreeSet::from(["rand-astral".to_owned(), "texts".to_owned()])
    );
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
