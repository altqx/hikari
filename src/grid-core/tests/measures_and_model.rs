#![forbid(unsafe_code)]

mod common;

use std::collections::HashSet;

use hikari_document::{Selection, SubtitleDocument};
use hikari_grid_core::{
    GridColumn, LineFilterModel, LineTableModel, MeasureOptions, legacy_cps, measure_line,
};
use hikari_subtitle::{DocumentTime, Line, LineId, SharedLine, SubtitleFormat};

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
        let every_line: HashSet<LineId> = (0..m.row_count()).filter_map(|r| m.line_at(r)).collect();
        let passing: HashSet<LineId> = (0..m.row_count())
            .filter(|&r| f.passes(m, r))
            .filter_map(|r| m.line_at(r))
            .collect();
        assert_eq!(f.passing_lines(m).unwrap_or(every_line), passing);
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

#[test]
fn minimap_aggregates_row_kinds_and_external_marks() {
    use hikari_grid_core::{
        MinimapExternalMarks, MinimapProjection, SourceControlMark, overlapping_rows,
    };

    let mut model = LineTableModel::new();
    model.set_document(
        &load(
            "[Events]\n\
             Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Group\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened][bookmark],0,0,0,,a\n\
             Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,note\n\
             Dialogue: 0,0:00:01.50,0:00:06.00,Default,,0,0,0,fx,gen1\n\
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
    ext.search_hits.insert(id2);
    ext.source_control.insert(id1, SourceControlMark::Changed);

    let mut proj =
        MinimapProjection::build(&model, &filter, 4, &ext, &overlapping_rows(&model, &filter));
    proj.mark_current(&model, &filter);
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
    assert!(proj.buckets[2].has_search_hit);
    assert!(!proj.buckets[2].has_overlap);
    assert!(proj.buckets[3].has_folded_run);
    assert!(proj.buckets[3].has_overlap);
}

#[test]
fn minimap_handles_empty_model_and_zero_buckets() {
    use hikari_grid_core::{MinimapExternalMarks, MinimapProjection};

    let model = LineTableModel::new();
    let filter = LineFilterModel::new();
    let empty =
        MinimapProjection::build(&model, &filter, 16, &MinimapExternalMarks::default(), &[]);
    assert_eq!(empty.visible_row_count, 0);
    assert!(empty.buckets.is_empty());

    let mut populated = LineTableModel::new();
    populated.set_document(&load(LINES), None);
    let mut pf = LineFilterModel::new();
    pf.sync(&populated);
    populated.set_selection(sel(Some(1), &[1]), None);
    let mut zero =
        MinimapProjection::build(&populated, &pf, 0, &MinimapExternalMarks::default(), &[]);
    zero.mark_current(&populated, &pf);
    assert_eq!(zero.visible_row_count, 3);
    assert!(zero.buckets.is_empty());
}

#[test]
fn group_header_hides_fake_cells_and_tracks_real_member_span() {
    use hikari_subtitle::{DocumentTime, SharedLine, TimeField};

    let mut doc = load(
        "[Events]\n\
         Comment: 0,0:00:00.00,0:00:00.00,ED-ROMAJI,[tree_description],0,0,0,,ED\n\
         Dialogue: 0,0:00:12.50,0:00:15.00,ED-ROMAJI,[tree_opened],0,0,0,,first\n\
         Comment: 0,0:00:00.00,0:00:00.00,ED-ROMAJI,[tree_opened][tree_description],0,0,0,,Chorus\n\
         Dialogue: 0,0:00:20.00,0:00:25.25,ED-ROMAJI,[tree_opened][tree_opened],0,0,0,,nested\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Empty\n",
    );
    let mut model = LineTableModel::new();
    model.set_document(&doc, None);

    assert_eq!(model.display_text(0, GridColumn::Text), "ED");
    for col in [
        GridColumn::Number,
        GridColumn::Layer,
        GridColumn::Start,
        GridColumn::End,
        GridColumn::Style,
        GridColumn::Actor,
        GridColumn::Speaker,
        GridColumn::MarginLeft,
        GridColumn::MarginRight,
        GridColumn::MarginVertical,
        GridColumn::Effect,
        GridColumn::Status,
        GridColumn::Cps,
        GridColumn::Wraps,
        GridColumn::Translation,
    ] {
        assert_eq!(
            model.display_text(0, col),
            "",
            "group header leaked into {col:?}"
        );
    }
    assert_eq!(model.group_member_count(0), 2);
    assert_eq!(
        model.group_time_span(0),
        Some((
            DocumentTime::from_microseconds(12_500_000),
            DocumentTime::from_microseconds(25_250_000),
        ))
    );
    assert_eq!(model.group_member_count(2), 1);
    assert_eq!(
        model.group_time_span(2),
        Some((
            DocumentTime::from_microseconds(20_000_000),
            DocumentTime::from_microseconds(25_250_000),
        ))
    );
    assert_eq!(model.group_member_count(4), 0);
    assert_eq!(model.group_time_span(4), None);

    let first_id = model.line_at(1).unwrap();
    let mut edited_first = (**doc.line(first_id).unwrap()).clone();
    edited_first.start = TimeField::canonical(5_000);
    assert!(doc.replace_line(SharedLine::new(edited_first)));
    model.set_document(&doc, None);
    assert_eq!(
        model.group_time_span(0),
        Some((
            DocumentTime::from_microseconds(5_000_000),
            DocumentTime::from_microseconds(25_250_000),
        ))
    );

    let nested_id = model.line_at(3).unwrap();
    let mut edited_nested = (**doc.line(nested_id).unwrap()).clone();
    edited_nested.start = TimeField::canonical(3_000);
    edited_nested.end = TimeField::canonical(40_000);
    assert!(doc.replace_line(SharedLine::new(edited_nested)));
    model.set_document(&doc, None);
    assert_eq!(
        model.group_time_span(2),
        Some((
            DocumentTime::from_microseconds(3_000_000),
            DocumentTime::from_microseconds(40_000_000),
        ))
    );
    assert_eq!(
        model.group_time_span(0),
        Some((
            DocumentTime::from_microseconds(3_000_000),
            DocumentTime::from_microseconds(40_000_000),
        ))
    );

    let mut shrunk_nested = (**doc.line(nested_id).unwrap()).clone();
    shrunk_nested.start = TimeField::canonical(10_000);
    shrunk_nested.end = TimeField::canonical(12_000);
    assert!(doc.replace_line(SharedLine::new(shrunk_nested)));
    model.set_document(&doc, None);
    assert_eq!(
        model.group_time_span(2),
        Some((
            DocumentTime::from_microseconds(10_000_000),
            DocumentTime::from_microseconds(12_000_000),
        ))
    );
    assert_eq!(
        model.group_time_span(0),
        Some((
            DocumentTime::from_microseconds(5_000_000),
            DocumentTime::from_microseconds(15_000_000),
        ))
    );
}

#[test]
fn karaoke_rows_report_cps_and_wraps_matching_line_measures() {
    use hikari_grid_core::{SourceKind, SourceRow, StripSyllable};
    use hikari_hss::{SyllableText, TimedKaraoke};
    use std::collections::HashMap;
    use std::sync::Arc;

    let mut model = LineTableModel::new();
    let doc = load(
        "[Events]\n\
         Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{\\k50}Sa{\\k50}ku{\\k50}ra\\N{\\k50}bloom\n\
         Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,桜咲く\n\
         Comment: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{\\k50}Skip\n",
    );
    let kara_id = doc.lines().next().unwrap().id;
    let part_id = doc.lines().nth(1).unwrap().id;
    let comment_id = doc.lines().nth(2).unwrap().id;

    let mut source_rows = HashMap::new();
    source_rows.insert(
        kara_id,
        SourceRow {
            kind: Some(SourceKind::Karaoke(vec![
                StripSyllable {
                    text: "Sakura".to_owned(),
                    duration_ms: 1500,
                    word_break_after: true,
                },
                StripSyllable {
                    text: "bloom".to_owned(),
                    duration_ms: 500,
                    word_break_after: false,
                },
            ])),
            ..SourceRow::default()
        },
    );
    source_rows.insert(
        part_id,
        SourceRow {
            kind: Some(SourceKind::KaraokePart {
                block: kara_id,
                translation: false,
            }),
            ..SourceRow::default()
        },
    );
    source_rows.insert(
        comment_id,
        SourceRow {
            kind: Some(SourceKind::Karaoke(vec![StripSyllable {
                text: "Skip".to_owned(),
                duration_ms: 500,
                word_break_after: false,
            }])),
            ..SourceRow::default()
        },
    );
    model.set_source_rows(Some(Arc::new(source_rows)));
    model.set_document(&doc, None);

    let line0 = doc.line(kara_id).unwrap();
    let syl = SyllableText::of(TimedKaraoke {
        text: std::str::from_utf8(&line0.text).unwrap(),
        start: line0.start.value,
        end: line0.end.value,
    });
    let expected = measure_line(syl.drawn(), SubtitleFormat::Ass, MeasureOptions::default());
    let expected_cps = legacy_cps(expected.chars, 0, 2000).to_string();

    assert_eq!(model.display_text(0, GridColumn::Wraps), expected.wraps);
    assert_eq!(model.display_text(0, GridColumn::Cps), expected_cps);
    assert_eq!(model.display_text(1, GridColumn::Wraps), "3");
    assert_eq!(model.display_text(1, GridColumn::Cps), "1");
    assert_eq!(model.display_text(2, GridColumn::Cps), "");
    assert_eq!(model.display_text(2, GridColumn::Wraps), "");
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

#[test]
fn a_document_opened_after_closing_the_last_one_keeps_its_spell_marks() {
    let doc = load(LINES);
    let mut model = LineTableModel::new();
    model.set_spelling(Box::new(|text, _, _| vec![(0, text.len() - 1)]));
    model.set_document(&doc, None);
    model.clear_document();
    assert_eq!(model.row_count(), 0);
    model.set_document(&doc, None);
    assert_eq!(model.spell_marks_at(0), [(0, 6)]);
}

#[test]
fn a_folded_generated_run_follows_edits_inside_it() {
    let mut doc = load(
        "[Events]\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,fx 光,a\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,fx Sparkle (2),b\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,fx karaoke,c\n",
    );
    let mut model = LineTableModel::new();
    model.set_fold_generated(true);
    model.set_document(&doc, None);
    assert_eq!(model.display_text(0, GridColumn::Number), "1–2");
    assert_eq!(model.display_text(2, GridColumn::Number), "3");

    let edits: [fn(&mut Line); 4] = [
        |line| line.start.value = DocumentTime::from_microseconds(1_000_000),
        |line| line.end.value = DocumentTime::from_microseconds(2_000_000),
        |line| line.style = b"Sign".into(),
        |line| line.effect = b"fx Glow".to_vec(),
    ];
    let mut edited = common::line_at(&doc, 1).clone();
    for edit in edits {
        edit(&mut edited);
        assert!(doc.replace_line(SharedLine::new(edited.clone())));
        model.set_document(&doc, None);
        let mut reloaded = LineTableModel::new();
        reloaded.set_fold_generated(true);
        reloaded.set_document(&doc, None);
        for column in [
            GridColumn::Start,
            GridColumn::End,
            GridColumn::Style,
            GridColumn::Effect,
        ] {
            assert_eq!(
                model.display_text(0, column),
                reloaded.display_text(0, column)
            );
        }
    }
}
