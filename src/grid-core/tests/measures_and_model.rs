#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_document::{Selection, SubtitleDocument};
use hikari_grid_core::{
    ComparisonKind, CurrentMisspell, DEFAULT_COMPARISON_COLOURS, FoldState, GridColumn,
    GridTagsMode, HiddenBlockKind, LabelSlot, LineComparison, LineFilterModel, LineTableModel,
    MeasureOptions, ReadingLimits, Rgb, label_slot, legacy_cps, measure_line, theme_label_colours,
};
use hikari_subtitle::{DocumentTime, Line, LineId, LineVisibility, SharedLine, SubtitleFormat};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

const LINES: &str = "\
[Events]
Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,charlie
Comment: 0,0:00:01.00,0:00:02.00,Default,Note,0,0,0,,alpha
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,bravo
";

fn sel(active: Option<u64>, selected: &[u64]) -> Selection {
    Selection {
        active: active.map(LineId),
        selected: selected.iter().copied().map(LineId).collect(),
        anchor: None,
        extent: None,
    }
}

fn id_at_proxy(filter: &LineFilterModel, model: &LineTableModel, proxy_row: usize) -> u64 {
    let src = filter.source_row(proxy_row).expect("valid proxy row");
    model.line_at(src).expect("valid source row").0
}

fn srt_doc(text: &str, start_us: i64, end_us: i64) -> SubtitleDocument {
    let mut doc = load("[Events]\n");
    doc.set_format(SubtitleFormat::Srt);
    let mut line = Line {
        text: text.as_bytes().to_vec(),
        ..Line::default()
    };
    line.start.value = DocumentTime::from_microseconds(start_us);
    line.end.value = DocumentTime::from_microseconds(end_us);
    doc.append_line(&SharedLine::new(line));
    doc
}

fn tmp_doc(rows: &[(&str, i64)]) -> SubtitleDocument {
    let mut doc = load("[Events]\n");
    doc.set_format(SubtitleFormat::TmPlayer);
    for &(text, start_us) in rows {
        let mut line = Line {
            text: text.as_bytes().to_vec(),
            ..Line::default()
        };
        line.start.value = DocumentTime::from_microseconds(start_us);
        doc.append_line(&SharedLine::new(line));
    }
    doc
}

#[test]
fn letters_and_numbers_are_counted_per_wrap() {
    let opts = MeasureOptions::default();
    let m = measure_line("Hello world", SubtitleFormat::Ass, opts);
    assert_eq!(m.chars, 10);
    assert_eq!(m.wraps, "10");
    assert!(!m.bad_wraps);

    let m = measure_line("{\\i1}Hello{\\i0}\\Nworld, 2nd!", SubtitleFormat::Ass, opts);
    assert_eq!(m.wraps, "5/8");
    assert_eq!(m.chars, 13);

    assert_eq!(measure_line("don't", SubtitleFormat::Ass, opts).chars, 5);
    assert_eq!(measure_line("a\\hb", SubtitleFormat::Ass, opts).wraps, "2");
    assert_eq!(measure_line("", SubtitleFormat::Ass, opts).wraps, "0");
}

#[test]
fn drawings_and_blocks_are_skipped() {
    let opts = MeasureOptions::default();
    assert_eq!(
        measure_line("{\\p1}m 0 0 l 10 10{\\p0}text", SubtitleFormat::Ass, opts).chars,
        4
    );
    let srt = measure_line("<i>abc</i>\\N{d}", SubtitleFormat::Srt, opts);
    assert_eq!(srt.wraps, "3/1");
    assert_eq!(
        measure_line("abc|de", SubtitleFormat::MicroDvd, opts).wraps,
        "3/2"
    );
}

#[test]
fn bad_wraps_are_too_long_or_too_many() {
    let opts = MeasureOptions::default();
    assert!(!measure_line("a\\Nb", SubtitleFormat::Ass, opts).bad_wraps);
    assert!(measure_line("a\\Nb\\Nc", SubtitleFormat::Ass, opts).bad_wraps);
    assert!(!measure_line(&"x".repeat(43), SubtitleFormat::Ass, opts).bad_wraps);
    assert!(measure_line(&"x".repeat(44), SubtitleFormat::Ass, opts).bad_wraps);
}

#[test]
fn bad_wraps_follow_the_limits_given() {
    let limits = MeasureOptions {
        line_length: 5,
        max_lines: 3,
        ..Default::default()
    };
    assert!(!measure_line("abcde\\Nb\\Nc", SubtitleFormat::Ass, limits).bad_wraps);
    assert!(measure_line("abcdef", SubtitleFormat::Ass, limits).bad_wraps);
    assert!(measure_line("a\\Nb\\Nc\\Nd", SubtitleFormat::Ass, limits).bad_wraps);
    assert!(
        measure_line(
            "a\\Nb",
            SubtitleFormat::Ass,
            MeasureOptions {
                max_lines: 1,
                ..Default::default()
            }
        )
        .bad_wraps
    );
}

#[test]
fn all_characters_when_asked() {
    let all = MeasureOptions {
        all_chars_for_cps: true,
        all_chars_for_wraps: true,
        ..Default::default()
    };
    let m = measure_line("Hi, you!\\Na\\hb", SubtitleFormat::Ass, all);
    assert_eq!(m.wraps, "8/3");
    assert_eq!(m.chars, 11);
}

#[test]
fn cps_is_truncated_and_capped() {
    assert_eq!(legacy_cps(10, 0, 2000), 5);
    assert_eq!(legacy_cps(10, 0, 3000), 3);
    assert_eq!(legacy_cps(0, 0, 2000), 0);
    assert_eq!(legacy_cps(10, 1000, 1000), 999);
    assert_eq!(legacy_cps(0, 1000, 1000), 999);
    assert_eq!(legacy_cps(10, 2000, 1000), 999);
    assert_eq!(legacy_cps(5000, 0, 1000), 999);
}

// parity: LineModelTest::passesTheModelTester
#[test]
fn passes_the_model_tester() {
    let mut model = LineTableModel::new();
    let mut filter = LineFilterModel::new();
    let check_invariants = |m: &LineTableModel, f: &LineFilterModel| {
        assert_eq!(m.column_count(), GridColumn::ALL.len());
        for r in 0..m.row_count() {
            let id = m.line_at(r).expect("row id");
            assert_eq!(m.row_of(id), Some(r));
            for &col in &GridColumn::ALL {
                let _ = m.display_text(r, col);
            }
        }
        for pr in 0..f.row_count() {
            let sr = f.source_row(pr).expect("proxy -> source");
            assert!(sr < m.row_count());
            assert_eq!(f.proxy_row(sr), Some(pr));
        }
    };

    model.set_document(&load(LINES), None);
    filter.sync(&model);
    check_invariants(&model, &filter);

    filter.set_predicate(&model, Some(Box::new(|l| !l.comment)));
    check_invariants(&model, &filter);

    model.set_selection(sel(Some(1), &[1, 2]), Some(LineId(1)));
    model.set_document(&load(LINES), None);
    filter.sync(&model);
    check_invariants(&model, &filter);

    filter.set_text(&model, "a");
    check_invariants(&model, &filter);

    model.set_document(&load(LINES), None);
    filter.sync(&model);
    check_invariants(&model, &filter);

    filter.set_text(&model, "");
    filter.set_predicate(&model, None);
    check_invariants(&model, &filter);
    assert_eq!(filter.row_count(), 3);
}

// parity: LineModelTest::rowsFollowDocumentOrderWithStableIds
#[test]
fn rows_follow_document_order_with_stable_ids() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    assert_eq!(model.row_count(), 3);
    assert_eq!(model.column_count(), GridColumn::ALL.len());
    assert_eq!(model.display_text(0, GridColumn::Text), "charlie");
    assert_eq!(model.display_text(1, GridColumn::Start), "0:00:01.00");
    assert!(model.record_at(1).unwrap().comment);
    assert_eq!(
        model.record_at(2).unwrap().start.value.microseconds(),
        5_000_000
    );
    assert_eq!(model.line_at(0), Some(LineId(1)));
    assert_eq!(model.row_of(LineId(3)), Some(2));
    assert_eq!(model.row_of(LineId(42)), None);
}

// parity: LineModelTest::nestedGroupsGiveEachRowItsDepthAndEachDescriptionItsOwnState
#[test]
fn nested_groups_give_each_row_its_depth_and_each_description_its_own_state() {
    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Events]\n\
             Comment: 0,0:00:00.00,0:00:00.00,D,[tree_description],0,0,0,,S\n\
             Comment: 0,0:00:00.00,0:00:00.00,D,[tree_opened][tree_description],0,0,0,,C\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened][tree_closed],0,0,0,,c\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,D,,0,0,0,,z\n",
        ),
        None,
    );
    assert_eq!(model.group_depth_at(0), 0);
    assert_eq!(model.group_depth_at(1), 1);
    assert_eq!(model.group_depth_at(2), 2);
    assert_eq!(model.group_depth_at(3), 0);
    assert!(!model.group_closed(0));
    assert!(model.group_closed(1));
}

// parity: LineModelTest::legacyColumnsAndMeasures
#[test]
fn legacy_columns_and_measures() {
    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Events]\n\
             Dialogue: 3,0:0:1.5,0:00:03.50,Sign,Ann,1,2,3,fx,Hello\\Nworld\n\
             Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a note\n\
             Dialogue: 0,0:00:05.00,0:00:05.50,Default,,0,0,0,,much too fast here\n",
        ),
        None,
    );
    assert_eq!(model.header_text(GridColumn::Layer), "L.");
    assert_eq!(model.header_tooltip(GridColumn::Layer), Some("Layer"));
    assert_eq!(
        model.header_tooltip(GridColumn::MarginVertical),
        Some("Vertical margin")
    );
    assert_eq!(
        model.header_tooltip(GridColumn::Cps),
        Some("Characters per second")
    );
    assert_eq!(model.header_tooltip(GridColumn::Start), None);
    assert_eq!(model.header_tooltip(GridColumn::Number), None);
    assert_eq!(model.display_text(0, GridColumn::Layer), "3");
    assert_eq!(model.display_text(0, GridColumn::Start), "0:00:00.00");
    assert_eq!(model.display_text(0, GridColumn::MarginVertical), "3");
    assert_eq!(model.display_text(0, GridColumn::Effect), "fx");
    assert_eq!(model.display_text(0, GridColumn::Wraps), "5/5");
    assert_eq!(model.display_text(0, GridColumn::Cps), "2");
    assert_eq!(model.cps_severity_at(0), 0.0);
    assert_eq!(model.display_text(1, GridColumn::Cps), "");
    assert_eq!(model.display_text(1, GridColumn::Wraps), "");
    assert_eq!(model.display_text(2, GridColumn::Cps), "30");
    assert_eq!(model.cps_severity_at(2), 1.0);
}

// parity: LineModelTest::readingLimitsComeFromTheProfileAndTheScriptInfo
#[test]
fn reading_limits_come_from_the_profile_and_the_script_info() {
    let document = |info: &str| {
        load(&format!(
            "[Script Info]\nScriptType: v4.00+\n{info}\n[Events]\n\
             Dialogue: 0,0:00:05.00,0:00:05.50,Default,,0,0,0,,much too fast here\n\
             Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello\\Nworld\n"
        ))
    };
    let mut model = LineTableModel::new();
    model.set_document(&document(""), None);
    assert_eq!(model.display_text(0, GridColumn::Cps), "30");
    assert_eq!(model.cps_severity_at(0), 1.0);
    assert!(!model.bad_wraps_at(1));

    let changed = model.set_reading_limits(ReadingLimits {
        cps_warning: 20,
        cps_error: 39,
        line_length: 4,
        max_lines: 2,
    });
    assert!(changed);
    assert!((model.cps_severity_at(0) - 11.0 / 20.0).abs() < 1e-12);
    assert!(model.bad_wraps_at(1));
    assert!(!model.set_reading_limits(ReadingLimits {
        cps_warning: 20,
        cps_error: 39,
        line_length: 4,
        max_lines: 2,
    }));

    model.set_document(
        &document("Hikari CPS Warning: 30\nHikari Line Length: 5\n"),
        None,
    );
    assert_eq!(model.cps_severity_at(0), 0.0);
    assert!(!model.bad_wraps_at(1));
    assert_eq!(
        model.reading_limits(),
        ReadingLimits {
            cps_warning: 30,
            cps_error: 39,
            line_length: 5,
            max_lines: 2,
        }
    );
}

// parity: LineModelTest::formatsAndHidingChooseTheColumns
#[test]
fn formats_and_hiding_choose_the_columns() {
    let mut model = LineTableModel::new();
    model.set_document(&srt_doc("hi", 1_000_000, 2_500_000), None);
    assert!(!model.column_shown(GridColumn::Layer));
    assert!(!model.column_shown(GridColumn::Style));
    assert!(model.column_shown(GridColumn::End));
    assert!(model.column_shown(GridColumn::Cps));
    assert_eq!(model.display_text(0, GridColumn::Start), "00:00:01,000");

    model.set_document(&tmp_doc(&[("hi", 1_000_000), ("there", 3_000_000)]), None);
    assert!(!model.column_shown(GridColumn::End));
    assert!(!model.column_shown(GridColumn::Cps));
    assert!(model.column_shown(GridColumn::Wraps));

    model.set_document(&load(LINES), None);
    assert!(model.set_hidden_columns(GridColumn::Actor.hide_bit() | GridColumn::Wraps.hide_bit()));
    assert!(!model.column_shown(GridColumn::Actor));
    assert!(!model.column_shown(GridColumn::Wraps));
    assert!(model.column_shown(GridColumn::Style));
    assert!(model.column_shown(GridColumn::Number));
    assert!(model.column_shown(GridColumn::Text));
}

// parity: LineModelTest::emptyColumnsHideThemselves
#[test]
fn empty_columns_hide_themselves() {
    let mut model = LineTableModel::new();
    let all = GridColumn::Layer.hide_bit()
        | GridColumn::Actor.hide_bit()
        | GridColumn::MarginLeft.hide_bit()
        | GridColumn::MarginRight.hide_bit()
        | GridColumn::MarginVertical.hide_bit()
        | GridColumn::Effect.hide_bit();
    let empty = "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
         Comment: 0,0:00:02.00,0:00:03.00,Sign,  ,0000,0,0,,two\n";
    model.set_document(&load(empty), None);
    assert!(!model.auto_hide_columns());
    assert_eq!(model.empty_columns(), 0);
    for &c in &GridColumn::ALL[..GridColumn::ALL.len() - 1] {
        assert!(model.column_shown(c), "{c:?}");
    }
    assert!(model.set_auto_hide_columns(true));
    assert_eq!(model.empty_columns(), all);
    for c in [
        GridColumn::Layer,
        GridColumn::Actor,
        GridColumn::MarginLeft,
        GridColumn::MarginRight,
        GridColumn::MarginVertical,
        GridColumn::Effect,
    ] {
        assert!(!model.column_shown(c), "{c:?}");
    }
    for c in [
        GridColumn::Number,
        GridColumn::Start,
        GridColumn::End,
        GridColumn::Style,
        GridColumn::Cps,
        GridColumn::Wraps,
        GridColumn::Text,
    ] {
        assert!(model.column_shown(c), "{c:?}");
    }

    let filled = [
        (
            "Comment: 2,0:00:02.00,0:00:03.00,Sign,,0,0,0,,two\n",
            GridColumn::Layer,
        ),
        (
            "Comment: 0,0:00:02.00,0:00:03.00,Sign,Ann,0,0,0,,two\n",
            GridColumn::Actor,
        ),
        (
            "Comment: 0,0:00:02.00,0:00:03.00,Sign,,10,0,0,,two\n",
            GridColumn::MarginLeft,
        ),
        (
            "Comment: 0,0:00:02.00,0:00:03.00,Sign,,0,10,0,,two\n",
            GridColumn::MarginRight,
        ),
        (
            "Comment: 0,0:00:02.00,0:00:03.00,Sign,,0,0,10,,two\n",
            GridColumn::MarginVertical,
        ),
        (
            "Comment: 0,0:00:02.00,0:00:03.00,Sign,,0,0,0,fx,two\n",
            GridColumn::Effect,
        ),
    ];
    for (line, column) in filled {
        model.set_document(
            &load(&format!(
                "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n{line}"
            )),
            None,
        );
        assert_eq!(model.empty_columns(), all & !column.hide_bit());
        assert!(model.column_shown(column));
    }

    model.set_document(&load(&format!("[Events]\n{}", filled[0].0)), None);
    model.set_hidden_columns(GridColumn::Layer.hide_bit() | GridColumn::Style.hide_bit());
    assert!(!model.column_shown(GridColumn::Layer));
    assert!(!model.column_shown(GridColumn::Style));
    assert!(!model.column_shown(GridColumn::Actor));
    assert!(model.set_auto_hide_columns(false));
    assert!(!model.column_shown(GridColumn::Layer));
    assert!(!model.column_shown(GridColumn::Style));
    assert!(model.column_shown(GridColumn::Actor));
    model.set_hidden_columns(0);

    model.set_auto_hide_columns(true);
    model.set_document(&load(empty), None);
    let mut draft = model.record_at(0).unwrap().clone();
    draft.actor = b"Ann".to_vec();
    let d1 = model.set_draft(Some(draft.clone()));
    assert!(d1.empty_columns_changed);
    assert!(model.column_shown(GridColumn::Actor));
    assert_eq!(model.display_text(0, GridColumn::Actor), "Ann");
    draft.text = b"typing on".to_vec();
    let d2 = model.set_draft(Some(draft));
    assert!(!d2.empty_columns_changed);
    model.set_draft(None);
    assert!(!model.column_shown(GridColumn::Actor));
}

// parity: LineModelTest::translationColumnFollowsShowOriginal
#[test]
fn translation_column_follows_show_original() {
    let document = load(
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Wall\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,\n",
    );
    let mut model = LineTableModel::new();
    model.set_document(&document, None);
    assert_eq!(model.row_count(), 2);
    assert!(!model.column_shown(GridColumn::Translation));
    assert_eq!(model.header_text(GridColumn::Text), "Text");
    assert_eq!(model.display_text(0, GridColumn::Text), "Brama");
    assert_eq!(model.display_text(1, GridColumn::Text), "Wall");

    model.set_show_original(true);
    model.set_document(&document, None);
    assert!(model.column_shown(GridColumn::Translation));
    assert_eq!(model.header_text(GridColumn::Text), "Original text");
    assert_eq!(model.header_text(GridColumn::Translation), "Translation");
    assert_eq!(model.display_text(0, GridColumn::Text), "Gate");
    assert_eq!(model.display_text(0, GridColumn::Translation), "Brama");
    assert_eq!(model.display_text(1, GridColumn::Translation), "");
    model.set_hidden_columns(0xFFFF);
    assert!(model.column_shown(GridColumn::Text));
    assert!(model.column_shown(GridColumn::Translation));

    model.set_show_original(false);
    model.set_hidden_columns(0);
    let mut off = document;
    off.remove_script_info(b"TLMode");
    model.set_document(&off, None);
    assert_eq!(model.display_text(0, GridColumn::Text), "Gate");
}

// parity: LineModelTest::textFilterMatchesTextWithoutTagsActorEffectAndStyle
#[test]
fn text_filter_matches_text_without_tags_actor_effect_and_style() {
    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\\an8}Charlie\n\
             Comment: 0,0:00:03.00,0:00:04.00,Default,Note,0,0,0,,alpha\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,fx,bravo\n",
        ),
        None,
    );
    let mut filter = LineFilterModel::new();
    let mut shown = |text: &str| -> Vec<u64> {
        filter.set_text(&model, text);
        (0..filter.row_count())
            .map(|r| id_at_proxy(&filter, &model, r))
            .collect()
    };
    assert_eq!(shown("cHARL"), vec![1]);
    assert_eq!(shown("an8"), Vec::<u64>::new());
    assert_eq!(shown("NOTE"), vec![2]);
    assert_eq!(shown("fx"), vec![3]);
    assert_eq!(shown("sign"), vec![1]);
    assert_eq!(shown(""), vec![1, 2, 3]);
}

// parity: LineModelTest::textFilterAndsWithTheVisibilityFilterAndClearingRestoresIt
#[test]
fn text_filter_ands_with_the_visibility_filter_and_clearing_restores_it() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let mut filter = LineFilterModel::new();
    filter.set_predicate(&model, Some(Box::new(|l| !l.comment)));
    filter.set_text(&model, "A");
    assert_eq!(filter.row_count(), 2);
    filter.set_text(&model, "alpha");
    assert_eq!(filter.row_count(), 0);
    filter.set_text(&model, "");
    assert_eq!(filter.row_count(), 2);
    assert_eq!(id_at_proxy(&filter, &model, 0), 1);
    assert_eq!(id_at_proxy(&filter, &model, 1), 3);
}

// parity: LineModelTest::textFilterMatchesTheTranslationInTranslationMode
#[test]
fn text_filter_matches_the_translation_in_translation_mode() {
    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Wall\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,\n",
        ),
        None,
    );
    let mut filter = LineFilterModel::new();
    filter.set_text(&model, "brama");
    assert_eq!(filter.row_count(), 1);
    filter.set_text(&model, "gate");
    assert_eq!(filter.row_count(), 1);
    filter.set_text(&model, "wall");
    assert_eq!(filter.row_count(), 1);
}

// parity: LineModelTest::textFilterKeepsAMatchingActiveLineShownWhileItIsActive
#[test]
fn text_filter_keeps_a_matching_active_line_shown_while_it_is_active() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let mut filter = LineFilterModel::new();
    model.set_selection(sel(Some(3), &[3]), Some(LineId(3)));
    filter.set_text(&model, "bravo");
    assert_eq!(filter.row_count(), 1);
    let edited = LINES.replace("bravo", "delta");
    model.set_document(&load(&edited), None);
    filter.sync(&model);
    assert_eq!(filter.row_count(), 1);
    assert_eq!(id_at_proxy(&filter, &model, 0), 3);
    model.set_selection(sel(Some(1), &[1]), Some(LineId(1)));
    filter.on_active_changed(&model);
    assert_eq!(filter.row_count(), 0);
    filter.set_text(&model, "charlie");
    model.set_selection(sel(Some(3), &[3]), Some(LineId(3)));
    filter.on_active_changed(&model);
    assert_eq!(filter.row_count(), 1);
    assert_eq!(id_at_proxy(&filter, &model, 0), 1);
}

// parity: LineModelTest::identitySurvivesFilteringAndSorting
#[test]
fn identity_survives_filtering_and_sorting() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let mut filter = LineFilterModel::new();
    filter.set_predicate(&model, Some(Box::new(|l| !l.comment)));
    assert_eq!(filter.row_count(), 2);
    assert_eq!(id_at_proxy(&filter, &model, 0), 1);
    assert_eq!(id_at_proxy(&filter, &model, 1), 3);
    let mut sorted: Vec<usize> = (0..filter.row_count())
        .map(|pr| filter.source_row(pr).unwrap())
        .collect();
    sorted.sort_by_key(|&r| model.record_at(r).unwrap().start.value.microseconds());
    assert_eq!(model.line_at(sorted[0]), Some(LineId(1)));
    filter.set_predicate(&model, None);
    let mut sorted_all: Vec<usize> = (0..filter.row_count())
        .map(|pr| filter.source_row(pr).unwrap())
        .collect();
    sorted_all.sort_by_key(|&r| model.record_at(r).unwrap().start.value.microseconds());
    assert_eq!(sorted_all.len(), 3);
    assert_eq!(model.line_at(sorted_all[0]), Some(LineId(2)));
    assert_eq!(model.line_at(0), Some(LineId(1)));
}

// parity: LineModelTest::selectionIsStateNotContent
#[test]
fn selection_is_state_not_content() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let gen_before = model.structure_generation();
    let ch = model.set_selection(sel(Some(3), &[2, 3]), Some(LineId(2)));
    assert_eq!(ch.changed_runs, vec![(1, 2)]);
    assert_eq!(model.structure_generation(), gen_before);
    assert!(model.is_active(2));
    assert!(model.is_selected(1));
    assert!(model.is_anchor(1));
    assert!(!model.is_selected(0));

    let mut apart = LineTableModel::new();
    apart.set_document(&load(LINES), None);
    let ch2 = apart.set_selection(sel(Some(1), &[1, 3]), Some(LineId(1)));
    assert_eq!(ch2.changed_runs, vec![(0, 0), (2, 2)]);
}

// parity: LineModelTest::linesOnFrameSignalOnlyTheRowsThatChange
#[test]
fn lines_on_frame_signal_only_the_rows_that_change() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    assert!(!model.is_on_frame(0) && !model.is_on_frame(1) && !model.is_on_frame(2));
    let changed = model.set_lines_on_frame(&[LineId(1), LineId(3)]);
    assert!(model.is_on_frame(0) && !model.is_on_frame(1) && model.is_on_frame(2));
    assert_eq!(model.changed_row_runs(&changed), vec![(0, 0), (2, 2)]);

    let unchanged = model.set_lines_on_frame(&[LineId(3), LineId(1)]);
    assert!(unchanged.is_empty());

    let changed2 = model.set_lines_on_frame(&[LineId(3), LineId(2)]);
    assert!(!model.is_on_frame(0) && model.is_on_frame(1) && model.is_on_frame(2));
    assert_eq!(model.changed_row_runs(&changed2), vec![(0, 1)]);

    let changed3 = model.set_lines_on_frame(&[]);
    assert!(!model.is_on_frame(0) && !model.is_on_frame(1) && !model.is_on_frame(2));
    assert_eq!(model.changed_row_runs(&changed3), vec![(1, 2)]);
}

// parity: LineModelTest::marksAndSelectionDoNotRefilter
#[test]
fn marks_and_selection_do_not_refilter() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let mut filter = LineFilterModel::new();
    let asked = Arc::new(AtomicUsize::new(0));
    let asked_clone = Arc::clone(&asked);
    filter.set_predicate(
        &model,
        Some(Box::new(move |l| {
            asked_clone.fetch_add(1, Ordering::Relaxed);
            !l.comment
        })),
    );
    assert_eq!(filter.row_count(), 2);
    asked.store(0, Ordering::Relaxed);

    model.set_selection(sel(Some(3), &[1, 2, 3]), Some(LineId(1)));
    model.set_run_marks(true);
    model.set_comparison_colours([
        Rgb::new(1, 1, 1),
        Rgb::new(2, 2, 2),
        Rgb::new(3, 3, 3),
        Rgb::new(4, 4, 4),
        Rgb::new(5, 5, 5),
    ]);
    model.set_lines_on_frame(&[LineId(1), LineId(3)]);
    filter.sync(&model);
    assert_eq!(asked.load(Ordering::Relaxed), 0);

    let draft = model.record_at(0).unwrap().clone();
    model.set_draft(Some(draft));
    filter.sync(&model);
    assert!(asked.load(Ordering::Relaxed) > 0);
    assert_eq!(filter.row_count(), 2);
}

// parity: LineModelTest::hiddenSelectionIsKeptAndCounted
#[test]
fn hidden_selection_is_kept_and_counted() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let mut filter = LineFilterModel::new();
    model.set_selection(sel(Some(1), &[1, 2]), None);
    filter.set_predicate(&model, Some(Box::new(|l| !l.comment)));
    assert_eq!(filter.hidden_selected_count(&model), 1);
    assert_eq!(model.selection().selected.len(), 2);
    filter.set_predicate(&model, None);
    assert_eq!(filter.hidden_selected_count(&model), 0);
}

// parity: LineModelTest::newSnapshotDropsSelectionOfRemovedLines
#[test]
fn new_snapshot_drops_selection_of_removed_lines() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    model.set_selection(sel(Some(3), &[3]), Some(LineId(3)));
    model.set_document(
        &load(
            "[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,a\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,D,,0,0,0,,b\n",
        ),
        None,
    );
    assert_eq!(model.selection().active, None);
    assert!(model.selection().selected.is_empty());
}

// parity: LineModelTest::comparisonRolesFollowTheTable
#[test]
fn comparison_roles_follow_the_table() {
    let mut model = LineTableModel::new();
    let mut table = vec![LineComparison::default(), LineComparison::default()];
    table[0].differences = false;
    table[1].marks = vec![1, 0, 1, 4, 4];
    model.set_document(&load(LINES), Some(&table));
    assert_eq!(model.comparison_kind(0), ComparisonKind::Match);
    assert_eq!(model.comparison_kind(1), ComparisonKind::Mismatch);
    assert_eq!(model.comparison_marks(1), vec![(0, 1), (4, 4)]);
    assert_eq!(model.comparison_kind(2), ComparisonKind::None);
    assert!(model.comparison_marks(0).is_empty());

    table[0] = LineComparison::default();
    table[0].marks = vec![1];
    model.set_document(&load(LINES), Some(&table));
    assert_eq!(model.comparison_kind(0), ComparisonKind::Mismatch);
    assert!(model.comparison_marks(0).is_empty());

    table[0] = LineComparison::default();
    model.set_document(&load(LINES), Some(&table));
    assert_eq!(model.comparison_kind(0), ComparisonKind::None);
    model.set_document(&load(LINES), None);
    assert_eq!(model.comparison_kind(1), ComparisonKind::None);

    assert_eq!(model.comparison_colours(), DEFAULT_COMPARISON_COLOURS);
    let custom = [
        Rgb::new(1, 2, 3),
        Rgb::new(4, 5, 6),
        Rgb::new(7, 8, 9),
        Rgb::new(10, 11, 12),
        Rgb::new(13, 14, 15),
    ];
    assert!(model.set_comparison_colours(custom));
    assert_eq!(model.comparison_colours()[4], Rgb::new(13, 14, 15));
}

// parity: LineModelTest::hiddenTagsAreSwappedInTheTextColumn
#[test]
fn hidden_tags_are_swapped_in_the_text_column() {
    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Hello{\\i0} there\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{a}b}c{d\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,<i>kept</i>\n",
        ),
        None,
    );
    assert_eq!(
        model.display_text(0, GridColumn::Text),
        "{\\i1}Hello{\\i0} there"
    );
    assert!(model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "\u{2600}"));
    assert_eq!(
        model.display_text(0, GridColumn::Text),
        "\u{2600}Hello\u{2600} there"
    );
    assert_eq!(model.display_text(1, GridColumn::Text), "\u{2600}c{d");
    assert_eq!(model.display_text(2, GridColumn::Text), "<i>kept</i>");
    model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "[&]");
    assert_eq!(
        model.display_text(0, GridColumn::Text),
        "[{\\i1}]Hello[{\\i0}] there"
    );
    model.set_tags_mode(GridTagsMode::Hide, "\u{2600}");
    assert_eq!(model.display_text(0, GridColumn::Text), "Hello there");
    assert_eq!(model.display_text(1, GridColumn::Text), "c{d");
    model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "");
    assert_eq!(model.display_text(0, GridColumn::Text), "Hello there");
    model.set_tags_mode(GridTagsMode::Show, "\u{2600}");
    assert_eq!(
        model.display_text(0, GridColumn::Text),
        "{\\i1}Hello{\\i0} there"
    );

    model.set_document(&srt_doc("<i>Hi</i> {x}", 1_000_000, 2_000_000), None);
    model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "*");
    assert_eq!(model.display_text(0, GridColumn::Text), "*Hi* {x}");
    model.set_tags_mode(GridTagsMode::Hide, "*");
    assert_eq!(model.display_text(0, GridColumn::Text), "Hi {x}");

    model.set_document(
        &load(
            "[Script Info]\nTLMode: Yes\n[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}x\n",
        ),
        None,
    );
    assert_eq!(model.display_text(0, GridColumn::Text), "{\\b1}x");
}

// parity: LineModelTest::hiddenTagsGiveTheSpellingTheSwapLength
#[test]
fn hidden_tags_give_the_spelling_the_swap_length() {
    let mut model = LineTableModel::new();
    let seen_len = Arc::new(std::sync::Mutex::new(Some(999_usize)));
    let seen_clone = Arc::clone(&seen_len);
    model.set_spelling(Box::new(move |_raw, _fmt, replace_len| {
        *seen_clone.lock().unwrap() = replace_len;
        vec![(1, 2)]
    }));
    model.set_document(
        &load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}ab\n"),
        None,
    );
    assert_eq!(model.spell_marks_at(0), vec![(1, 2)]);
    assert_eq!(*seen_len.lock().unwrap(), None);
    model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "ab");
    let _ = model.spell_marks_at(0);
    assert_eq!(*seen_len.lock().unwrap(), Some(2));
    model.set_tags_mode(GridTagsMode::Hide, "ab");
    let _ = model.spell_marks_at(0);
    assert_eq!(*seen_len.lock().unwrap(), Some(0));
}

// parity: LineModelTest::currentMisspellFindsItsWordWhenTagsAreSwapped
#[test]
fn current_misspell_finds_its_word_when_tags_are_swapped() {
    let mut model = LineTableModel::new();
    model.set_spelling(Box::new(|raw, _fmt, replace_len| {
        let mut shown = raw.to_owned();
        if let Some(len) = replace_len {
            let mut out = String::new();
            let bytes = shown.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'{'
                    && let Some(end) = shown[i + 1..].find('}')
                {
                    for _ in 0..len {
                        out.push('*');
                    }
                    i += end + 2;
                    continue;
                }
                let ch = shown[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            shown = out;
        }
        let teh = shown.find("Teh").unwrap();
        let wrold = shown.find("wrold").unwrap();
        vec![(teh, teh + 2), (wrold, wrold + 4)]
    }));
    model.set_document(
        &load("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}Teh wrold\n"),
        None,
    );
    let line0 = model.line_at(0).unwrap();
    model.set_current_misspell(Some(CurrentMisspell {
        line: line0,
        start: 5,
        end: 7,
    }));
    assert_eq!(model.current_spell_mark_at(0), Some((5, 7)));
    model.set_tags_mode(GridTagsMode::Hide, "*");
    assert_eq!(model.current_spell_mark_at(0), Some((0, 2)));
    model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "*");
    assert_eq!(model.current_spell_mark_at(0), Some((1, 3)));
}

// parity: LineModelTest::lineStateAndLabelColours
#[test]
fn line_state_and_label_colours() {
    let mut model = LineTableModel::new();
    model.set_change_state(Box::new(|l| match l.id.0 {
        1 => 1,
        2 => 2,
        _ => 0,
    }));
    let mut document = load(
        "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[bookmark],0,0,0,,c\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,d\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e\n",
    );
    let id3 = common::line_at(&document, 3).id;
    assert!(common::set_unconfirmed(&mut document, id3, true));
    model.set_document(&document, None);
    let states: Vec<u32> = (0..model.row_count())
        .map(|r| model.line_state_at(r))
        .collect();
    assert_eq!(states, vec![1, 2, 8, 4, 0]);
    assert_eq!(label_slot(0), LabelSlot::Normal);
    assert_eq!(label_slot(1), LabelSlot::Modified);
    assert_eq!(label_slot(2), LabelSlot::Saved);
    for doubtful in [4, 5, 6, 8, 9, 12] {
        assert_eq!(label_slot(doubtful), LabelSlot::Doubtful);
    }
    let colours = model.label_colours();
    assert_eq!(colours[0], Rgb::new(0x2F, 0x31, 0x36));
    assert_eq!(colours[1], Rgb::new(0x32, 0x2F, 0x4E));
    assert_eq!(colours[2], Rgb::new(0x20, 0x22, 0x25));
    assert_eq!(colours[3], Rgb::new(0x92, 0x5B, 0x1F));
    assert_eq!(theme_label_colours(false)[1], Rgb::new(0xB0, 0xAD, 0xD8));
}

// parity: LineModelTest::draftShowsInItsRowUncommitted
#[test]
fn draft_shows_in_its_row_uncommitted() {
    let mut model = LineTableModel::new();
    let mut filter = LineFilterModel::new();
    model.set_document(&load(LINES), None);
    filter.set_predicate(&model, Some(Box::new(|l| l.text != b"zulu")));

    let mut draft = model.record_at(2).unwrap().clone();
    draft.text = b"zulu, longer and faster".to_vec();
    draft.end.value = DocumentTime::from_microseconds(5_500_000);
    let ch = model.set_draft(Some(draft));
    assert_eq!(ch.changed_rows, vec![2]);
    assert_eq!(
        model.display_text(2, GridColumn::Text),
        "zulu, longer and faster"
    );
    assert_eq!(model.display_text(2, GridColumn::End), "0:00:05.50");
    assert!(model.cps_severity_at(2) > 0.0);
    assert!(model.is_draft_row(2));
    assert!(!model.is_draft_row(0) && !model.is_draft_row(1));
    assert_eq!(model.record_at(2).unwrap().text, b"bravo");
    filter.sync(&model);
    assert_eq!(filter.row_count(), 3);
    assert_eq!(model.line_state_at(2), 0);
    assert_eq!(model.display_text(0, GridColumn::Text), "charlie");

    let mut draft = model.record_at(0).unwrap().clone();
    draft.text = b"charlie!".to_vec();
    let ch2 = model.set_draft(Some(draft.clone()));
    assert_eq!(ch2.changed_rows, vec![0, 2]);
    assert_eq!(model.display_text(2, GridColumn::Text), "bravo");
    assert!(!model.is_draft_row(2));
    assert_eq!(model.display_text(0, GridColumn::Text), "charlie!");
    model.set_draft(None);
    assert_eq!(model.display_text(0, GridColumn::Text), "charlie");
    assert!(!model.is_draft_row(0));

    model.set_draft(Some(draft.clone()));
    model.set_document(&load(LINES), None);
    assert_eq!(model.display_text(0, GridColumn::Text), "charlie");
    assert!(!model.is_draft_row(0));
    draft.id = LineId(99);
    model.set_draft(Some(draft));
    for r in 0..model.row_count() {
        assert!(!model.is_draft_row(r));
    }
}

// parity: LineModelTest::draftDropsAStaleComparison
#[test]
fn draft_drops_a_stale_comparison() {
    let mut model = LineTableModel::new();
    let mut table = vec![LineComparison::default(), LineComparison::default()];
    table[0].differences = false;
    table[1].marks = vec![1, 0, 1];
    model.set_document(&load(LINES), Some(&table));

    let mut draft = model.record_at(1).unwrap().clone();
    draft.actor = b"Someone".to_vec();
    model.set_draft(Some(draft.clone()));
    assert_eq!(model.comparison_kind(1), ComparisonKind::Mismatch);
    assert_eq!(model.comparison_marks(1), vec![(0, 1)]);

    draft.text.push(b'!');
    model.set_draft(Some(draft));
    assert_eq!(model.comparison_kind(1), ComparisonKind::None);
    assert!(model.comparison_marks(1).is_empty());
    assert_eq!(model.comparison_kind(0), ComparisonKind::Match);

    let mutations: [fn(&mut Line); 3] = [
        |l| l.start.value = DocumentTime::from_microseconds(1),
        |l| l.end.value = DocumentTime::from_microseconds(9_000_000),
        |l| l.style = b"Other".to_vec(),
    ];
    for mutate in mutations {
        let mut d = model.record_at(0).unwrap().clone();
        mutate(&mut d);
        model.set_draft(Some(d));
        assert_eq!(model.comparison_kind(0), ComparisonKind::None);
    }
    model.set_draft(None);
    assert_eq!(model.comparison_kind(0), ComparisonKind::Match);
    assert_eq!(model.comparison_kind(1), ComparisonKind::Mismatch);
    assert_eq!(model.comparison_marks(1), vec![(0, 1)]);

    let mut d = model.record_at(0).unwrap().clone();
    d.translation = b"other".to_vec();
    model.set_draft(Some(d));
    assert_eq!(model.comparison_kind(0), ComparisonKind::Match);

    model.set_document(
        &load(
            "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Wall\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,\n",
        ),
        Some(&table),
    );
    assert!(!model.record_at(0).unwrap().translation.is_empty());
    assert!(model.record_at(1).unwrap().translation.is_empty());
    let mut d0 = model.record_at(0).unwrap().clone();
    d0.text.push(b'!');
    model.set_draft(Some(d0.clone()));
    assert_eq!(model.comparison_kind(0), ComparisonKind::Match);
    d0.translation.push(b'!');
    model.set_draft(Some(d0));
    assert_eq!(model.comparison_kind(0), ComparisonKind::None);
    let mut d1 = model.record_at(1).unwrap().clone();
    d1.text.push(b'!');
    model.set_draft(Some(d1));
    assert_eq!(model.comparison_kind(1), ComparisonKind::None);
}

// parity: LineModelTest::draftFollowsHiddenTags
#[test]
fn draft_follows_hidden_tags() {
    let mut model = LineTableModel::new();
    model.set_document(&load(LINES), None);
    let mut draft = model.record_at(0).unwrap().clone();
    draft.text = b"{\\b1}charlie".to_vec();
    model.set_draft(Some(draft));
    assert_eq!(model.display_text(0, GridColumn::Text), "{\\b1}charlie");
    model.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "*");
    assert_eq!(model.display_text(0, GridColumn::Text), "*charlie");
}

// parity: LineModelTest::aLongRunNamesItsFirstStyles
#[test]
fn a_long_run_names_its_first_styles() {
    let mut text = String::from("[Events]\n");
    for i in 0..20 {
        text.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,S{i},,0,0,0,fx,x\n"
        ));
    }
    let mut model = LineTableModel::new();
    model.set_document(&load(&text), None);
    model.set_fold_generated(true);
    assert_eq!(
        model.display_text(0, GridColumn::Style),
        "S0, S1, S2, S3, S4, S5, S6, S7, …"
    );
    assert_eq!(model.display_text(0, GridColumn::Effect), "fx");
}

// parity: LineModelTest::aFoldedRunShowsWhileAnyOfItsLinesPasses
#[test]
fn a_folded_run_shows_while_any_of_its_lines_passes() {
    let text = "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,before\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,fx,first\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,second\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,third\n";
    let mut model = LineTableModel::new();
    let mut filter = LineFilterModel::new();
    model.set_document(&load(text), None);
    model.set_fold_generated(true);
    filter.set_predicate(&model, Some(Box::new(|l| l.style != b"Sign")));
    assert_eq!(filter.row_count(), 1);
    let src = filter.source_row(0).unwrap();
    assert_eq!(src, 1);
    assert_eq!(
        model.display_text(src, GridColumn::Text),
        "3 generated lines"
    );
    let first = model.line_at(1).unwrap();
    let second = model.line_at(2).unwrap();
    model.set_selection(
        Selection {
            active: Some(first),
            selected: BTreeSet::from([first, second]),
            anchor: None,
            extent: None,
        },
        Some(first),
    );
    assert_eq!(filter.hidden_selected_count(&model), 1);
    filter.set_predicate(&model, Some(Box::new(|l| l.style == b"Nothing")));
    assert_eq!(filter.row_count(), 0);
}

// parity: LineModelTest::aFoldedRunKeepsTheHiddenBlockAfterIt
#[test]
fn a_folded_run_keeps_the_hidden_block_after_it() {
    for (actor, block_row) in [("", 3_usize), ("[hidden]", 2_usize)] {
        let text = format!(
            "[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,before\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,first\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,second\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,{actor},0,0,0,fx,third\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,[hidden],0,0,0,,hidden\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,after\n"
        );
        let mut model = LineTableModel::new();
        let mut filter = LineFilterModel::new();
        model.set_document(&load(&text), None);
        model.set_fold_generated(true);
        filter.set_predicate(
            &model,
            Some(Box::new(|l| l.visibility != LineVisibility::Hidden)),
        );
        assert_eq!(filter.row_count(), 3);
        let folded_src = filter.source_row(1).unwrap();
        assert_eq!(model.fold_state(folded_src), FoldState::Folded);
        assert_eq!(model.block_mark(folded_src), HiddenBlockKind::Hidden);
        assert_eq!(folded_src, 1);
        assert_eq!(model.hidden_block_row(folded_src), block_row);
        let first_id = model.line_at(1).unwrap();
        model.set_run_folded(first_id, false);
        filter.sync(&model);
        let unfolded_src = filter.source_row(1).unwrap();
        assert_eq!(model.block_mark(unfolded_src), HiddenBlockKind::None);
    }
}

#[test]
fn minimap_aggregates_row_kinds_and_external_marks() {
    use hikari_grid_core::{MinimapExternalMarks, MinimapProjection, SourceControlMark};

    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Events]\n\
             Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Group\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened][bookmark],0,0,0,,a\n\
             Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,note\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,fx,gen1\n\
             Dialogue: 0,0:00:06.00,0:00:07.00,Default,,0,0,0,fx,gen2\n",
        ),
        None,
    );
    model.set_fold_generated(true);
    let mut filter = LineFilterModel::new();
    filter.sync(&model);
    let id1 = model.line_at(1).unwrap();
    let id2 = model.line_at(2).unwrap();
    model.set_selection(sel(Some(id1.0), &[id1.0]), Some(id1));
    model.set_lines_on_frame(&[id1]);

    let mut ext = MinimapExternalMarks::default();
    ext.problems.insert(id1, 2);
    ext.overlaps.insert(id2, true);
    ext.source_control.insert(id1, SourceControlMark::Changed);

    let proj = MinimapProjection::build(&model, &filter, 4, &ext);
    assert_eq!(proj.visible_row_count, 4);
    assert_eq!(proj.buckets.len(), 4);
    assert!(proj.buckets[0].has_group_header);
    assert!(proj.buckets[1].has_dialogue);
    assert!(proj.buckets[1].has_selected);
    assert!(proj.buckets[1].has_active);
    assert!(proj.buckets[1].has_playing_frame);
    assert!(proj.buckets[1].has_bookmark);
    assert_eq!(proj.buckets[1].worst_problem, 2);
    assert_eq!(proj.buckets[1].source_control, SourceControlMark::Changed);
    assert!(proj.buckets[2].has_comment);
    assert!(proj.buckets[2].has_overlap);
    assert!(proj.buckets[3].has_folded_run);
}

#[test]
fn minimap_handles_empty_model_and_zero_buckets() {
    use hikari_grid_core::{MinimapExternalMarks, MinimapProjection};

    let model = LineTableModel::new();
    let filter = LineFilterModel::new();
    let empty = MinimapProjection::build(&model, &filter, 16, &MinimapExternalMarks::default());
    assert_eq!(empty.visible_row_count, 0);
    assert!(empty.buckets.is_empty());

    let mut populated = LineTableModel::new();
    populated.set_document(&load(LINES), None);
    let mut pf = LineFilterModel::new();
    pf.sync(&populated);
    let zero = MinimapProjection::build(&populated, &pf, 0, &MinimapExternalMarks::default());
    assert_eq!(zero.visible_row_count, 3);
    assert!(zero.buckets.is_empty());
}

#[test]
fn in_place_edit_updates_text_filter_and_predicate_membership() {
    use hikari_document::DocumentSession;

    let mut session = DocumentSession::new(load(LINES), false);
    let mut model = LineTableModel::new();
    model.set_document(session.document(), None);
    let mut filter = LineFilterModel::new();
    filter.set_text(&model, "bravo");
    assert_eq!(filter.row_count(), 1);
    assert_eq!(id_at_proxy(&filter, &model, 0), 3);
    let gen_before = model.structure_generation();

    let id1 = model.line_at(0).unwrap();
    let id3 = model.line_at(2).unwrap();

    let refilters_before = filter.refilter_count();
    assert!(session.edit_draft_text(id1, b"charlie edited".to_vec()));
    assert!(session.commit_draft());
    model.set_document(session.document(), None);
    assert_eq!(model.structure_generation(), gen_before);
    filter.sync(&model);
    assert_eq!(filter.refilter_count(), refilters_before);
    assert_eq!(filter.row_count(), 1);

    assert!(session.edit_draft_text(id3, b"zebra".to_vec()));
    assert!(session.commit_draft());
    model.set_document(session.document(), None);
    assert_eq!(model.structure_generation(), gen_before);
    filter.sync(&model);
    assert_eq!(filter.row_count(), 0);

    assert!(session.edit_draft_text(id3, b"bravo again".to_vec()));
    assert!(session.commit_draft());
    model.set_document(session.document(), None);
    filter.sync(&model);
    assert_eq!(filter.row_count(), 1);
    assert_eq!(id_at_proxy(&filter, &model, 0), 3);

    filter.set_text(&model, "");
    filter.set_predicate(&model, Some(Box::new(|l| l.text != b"hidden")));
    assert_eq!(filter.row_count(), 3);
    assert!(session.edit_draft_text(id1, b"hidden".to_vec()));
    assert!(session.commit_draft());
    model.set_document(session.document(), None);
    assert!(session.edit_draft_text(id3, b"still shown".to_vec()));
    assert!(session.commit_draft());
    model.set_document(session.document(), None);
    filter.sync(&model);
    assert_eq!(filter.row_count(), 2);
}

#[test]
fn draft_text_edit_keeps_structure_filter_and_minimap_generations_stable() {
    let doc = load(
        "[Events]\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,alpha\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,bravo\n",
    );
    let id1 = doc.lines().next().unwrap().id;
    let mut model = LineTableModel::new();
    model.set_document(&doc, None);
    let mut filter = LineFilterModel::new();
    filter.sync(&model);

    let struct_gen = model.structure_generation();
    let minimap_gen = model.minimap_generation();
    let draft_gen = model.draft_generation();
    let refilters = filter.refilter_count();

    let mut draft = (**doc.line(id1).unwrap()).clone();
    draft.text = b"alpha edited".to_vec();
    let change = model.set_draft(Some(draft.clone()));
    assert_eq!(change.changed_rows, vec![0]);
    assert_eq!(model.display_text(0, GridColumn::Text), "alpha edited");
    assert_eq!(model.structure_generation(), struct_gen);
    assert_eq!(model.minimap_generation(), minimap_gen);
    assert_eq!(model.draft_generation(), draft_gen + 1);
    filter.sync(&model);
    assert_eq!(filter.refilter_count(), refilters);

    draft.comment = true;
    model.set_draft(Some(draft));
    assert_eq!(model.structure_generation(), struct_gen);
    assert_eq!(model.minimap_generation(), minimap_gen + 1);
}
