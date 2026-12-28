#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    FilterSettings, GridColumn, GridSelection, HiddenBlockKind, LineFilterModel, LineTableModel,
    MadeRow, MadeRun, ShownRow, filter_by, filter_lines, hidden_block_after, hide_selected_lines,
    is_filtered, toggle_hidden_block,
};
use hikari_subtitle::{LineId, LineVisibility, SharedLine};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

const FOUR: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,b
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c
Dialogue: 0,0:00:07.00,0:00:08.00,Sign,,0,0,0,,d
";

fn hidden_str(session: &DocumentSession) -> String {
    session
        .document()
        .lines()
        .map(|l| match l.visibility {
            LineVisibility::Hidden => 'h',
            LineVisibility::Visible => 'v',
            LineVisibility::VisibleBlock => 'b',
        })
        .collect()
}

fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

#[test]
fn styles_comments_and_inversion() {
    let mut session = DocumentSession::new(load(FOUR), false);
    let steps = session.history_size();
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::STYLES,
            styles: vec![b"Sign".to_vec()],
            invert: false,
            add_to_filter: false,
        },
        None,
        false,
    )
    .expect("filter styles");
    assert_eq!(hidden_str(&session), "vhvh");
    assert_eq!(session.history_steps().last().unwrap().name, b"Filtering");
    assert_eq!(session.history_size(), steps + 1);
    assert!(is_filtered(session.document()));
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::COMMENTS,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("filter comments");
    assert_eq!(hidden_str(&session), "vhvv");
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::COMMENTS,
            styles: Vec::new(),
            invert: true,
            add_to_filter: false,
        },
        None,
        false,
    )
    .expect("filter comments inverted");
    assert_eq!(hidden_str(&session), "hvhh");
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(hidden_str(&session), "vhvh");
}

#[test]
fn hidden_blocks_open_and_close_from_the_line_before_them() {
    let mut session = DocumentSession::new(load(FOUR), false);
    let (b, c, d) = (LineId(2), LineId(3), LineId(4));
    select(&mut session, &[b, c], b);
    hide_selected_lines(&mut session, None).expect("hide b,c");
    assert_eq!(hidden_str(&session), "vhhv");
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Hidden
    );
    assert_eq!(
        hidden_block_after(session.document(), 3),
        HiddenBlockKind::None
    );
    toggle_hidden_block(&mut session, 0).expect("open block");
    assert_eq!(hidden_str(&session), "vbbv");
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Revealed
    );
    assert!(is_filtered(session.document()));
    toggle_hidden_block(&mut session, 0).expect("close block");
    assert_eq!(hidden_str(&session), "vhhv");
    toggle_hidden_block(&mut session, 0).expect("reopen block");
    select(&mut session, &[d], d);
    hide_selected_lines(&mut session, None).expect("hide d");
    assert_eq!(hidden_str(&session), "vbbh");
    assert_eq!(
        hidden_block_after(session.document(), 2),
        HiddenBlockKind::Hidden
    );
}

#[test]
fn hide_selected_finds_a_selection_past_the_first_words() {
    let header_end = FOUR.find("Dialogue:").unwrap();
    let mut text = FOUR[..header_end].to_string();
    for _ in 0..130 {
        text.push_str("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n");
    }
    let mut session = DocumentSession::new(load(&text), false);
    let last = common::line_at(session.document(), 129).id;
    select(&mut session, &[last], last);
    hide_selected_lines(&mut session, None).expect("hide last");
    let hidden_count = session
        .document()
        .lines()
        .filter(|l| l.visibility == LineVisibility::Hidden)
        .count();
    assert_eq!(hidden_count, 1);
    assert_eq!(
        common::line_at(session.document(), 129).visibility,
        LineVisibility::Hidden
    );
    assert!(hide_selected_lines(&mut session, None).is_err());
}

#[test]
fn translation_filters_show_only_the_lines_left_to_do() {
    let mut document = load(FOUR);
    let (a, c) = (LineId(1), LineId(3));
    common::set_unconfirmed(&mut document, c, true);
    let mut la = (**document.line(a).unwrap()).clone();
    la.set_translation(b"done".to_vec());
    assert!(document.replace_line(SharedLine::new(la)));
    let mut lc = (**document.line(c).unwrap()).clone();
    lc.set_translation(b"draft".to_vec());
    assert!(document.replace_line(SharedLine::new(lc)));

    let mut tl = DocumentSession::new(document, false);
    filter_lines(
        &mut tl,
        &FilterSettings {
            filter_by: filter_by::UNCONFIRMED,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("unconfirmed");
    let out: String = tl
        .document()
        .lines()
        .map(|l| {
            if l.visibility == LineVisibility::Hidden {
                'h'
            } else {
                'v'
            }
        })
        .collect();
    assert_eq!(out, "hhvh");
    filter_lines(
        &mut tl,
        &FilterSettings {
            filter_by: filter_by::UNCONFIRMED | filter_by::UNTRANSLATED,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("unconfirmed + untranslated");
    let out: String = tl
        .document()
        .lines()
        .map(|l| {
            if l.visibility == LineVisibility::Hidden {
                'h'
            } else {
                'v'
            }
        })
        .collect();
    assert_eq!(out, "hvvv");
}

fn ids(v: &[u64]) -> BTreeSet<LineId> {
    v.iter().copied().map(LineId).collect()
}

fn line_table(texts: &[&str]) -> LineTableModel {
    let lines: String = texts
        .iter()
        .map(|text| format!("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"))
        .collect();
    let mut model = LineTableModel::new();
    model.set_document(&load(&format!("[Events]\n{lines}")), None);
    model
}

fn six_lines_without_c_and_d() -> (LineTableModel, LineFilterModel) {
    let model = line_table(&["a", "b", "c", "d", "e", "f"]);
    let mut filter = LineFilterModel::new();
    filter.set_predicate(
        &model,
        Some(Box::new(|line| !matches!(&*line.text, b"c" | b"d"))),
    );
    (model, filter)
}

fn at(rules: &GridSelection, active: u64) -> Selection {
    rules.plain(&Selection::default(), LineId(active))
}

#[test]
fn plain_moves_and_resets_the_range() {
    let (model, filter) = six_lines_without_c_and_d();
    let rules = GridSelection::new(&model, &filter);
    let s = at(&rules, 2);
    assert_eq!(s.active, Some(LineId(2)));
    assert_eq!(s.selected, ids(&[2]));
    assert_eq!(s.anchor, Some(LineId(2)));
    assert_eq!(s.extent, None);
}

#[test]
fn shift_click_replaces_and_ctrl_shift_adds() {
    let (model, filter) = six_lines_without_c_and_d();
    let rules = GridSelection::new(&model, &filter);
    let mut s = rules.plain(&Selection::default(), LineId(6));
    s = rules.ctrl_click(&s, LineId(1));
    let replaced = rules.shift_click(&s, LineId(2), false);
    assert_eq!(replaced.selected, ids(&[1, 2]));
    assert_eq!(replaced.active, Some(LineId(2)));
    assert_eq!(replaced.anchor, Some(LineId(1)));
    let added = rules.shift_click(&s, LineId(2), true);
    assert_eq!(added.selected, ids(&[1, 2, 6]));
    assert_eq!(
        rules.shift_key(&replaced, 1).selected,
        ids(&[1, 2, 3, 4, 5])
    );
}

#[test]
fn grid_workflow_home_shift_down_select_all_and_plain_arrow() {
    let model = line_table(&["a", "b", "c", "d", "e"]);
    let mut filter = LineFilterModel::new();
    filter.rebuild(&model);
    let rules = GridSelection::new(&model, &filter);

    let step1 = rules.plain(&Selection::default(), LineId(1));
    assert_eq!(step1.selected.len(), 1);
    assert_eq!(step1.active, Some(LineId(1)));
    assert_eq!(model.display_text(0, GridColumn::Text), "a");

    let step2a = rules.shift_key(&step1, 1);
    let step2b = rules.shift_key(&step2a, 1);
    assert_eq!(step2b.selected.len(), 3);
    let active_row = model.row_of(step2b.active.unwrap()).unwrap();
    assert_eq!(model.display_text(active_row, GridColumn::Text), "c");

    let step3 = rules.select_all(&step2b);
    assert_eq!(step3.selected.len(), 5);

    let next_row = (model.row_of(step3.active.unwrap()).unwrap() + 1).min(model.row_count() - 1);
    let step4 = rules.plain(&step3, model.line_at(next_row).unwrap());
    assert_eq!(step4.selected.len(), 1);
}

#[test]
fn made_rows_sit_below_their_shown_source_and_never_join_the_selection() {
    let (model, mut filter) = six_lines_without_c_and_d();
    let made = |source: u64, last: u64, count: usize| MadeRun {
        source: LineId(source),
        last: LineId(last),
        count,
    };
    let runs = vec![made(5, 5, 2), made(1, 2, 3), made(3, 3, 4), made(6, 6, 0)];
    filter.set_made_runs(&model, runs);
    let shown = |filter: &LineFilterModel| -> Vec<(u64, Option<usize>)> {
        (0..filter.row_count())
            .map(|row| match filter.shown_row(row).unwrap() {
                ShownRow::Line(source) => {
                    assert_eq!(filter.proxy_row(source), Some(row));
                    (model.line_at(source).unwrap().0, None)
                }
                ShownRow::Made(made) => {
                    assert_eq!(filter.proxy_row_of_made(made), Some(row));
                    assert_eq!(MadeRow::from_key(made.key()), Some(made));
                    assert_eq!(filter.source_row(row), None);
                    (made.source.0 * 100, Some(made.index))
                }
            })
            .collect()
    };
    let line = |id: u64| (id, None);
    let shown_lines = [line(1), line(2), line(5), line(6)];
    assert_eq!(shown(&filter), shown_lines);
    for source in [1, 3, 6] {
        filter.set_made_run_open(&model, LineId(source), true);
    }
    let made = [0, 1, 2].map(|index| (100, Some(index)));
    let opened = [&shown_lines[..2], &made, &shown_lines[2..]].concat();
    assert_eq!(shown(&filter), opened);

    let rules = GridSelection::new(&model, &filter);
    let s = rules.shift_key(&at(&rules, 1), 2);
    assert_eq!(s.active, Some(LineId(5)));
    assert_eq!(s.selected, ids(&[1, 2, 3, 4, 5]));
}

#[test]
fn collapsed_groups_do_not_produce_filter_hidden_block_marks_and_count_members() {
    let grouped_only = load(
        "[Events]\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Outer\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_opened][tree_description],0,0,0,,Inner\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened][tree_closed],0,0,0,,a\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,[tree_opened][tree_closed],0,0,0,,b\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,[tree_opened],0,0,0,,c\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Closed\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,[tree_closed],0,0,0,,d\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,tail\n",
    );
    let mut model = LineTableModel::new();
    model.set_document(&grouped_only, None);
    assert!(!is_filtered(&grouped_only));
    assert!(!model.is_filtered());
    assert_eq!(model.header_block(), HiddenBlockKind::None);
    assert!(!model.group_closed(0));
    assert!(model.group_closed(1));
    assert!(model.group_closed(5));
    assert_eq!(model.group_member_count(0), 3);
    assert_eq!(model.group_member_count(1), 2);
    assert_eq!(model.group_member_count(5), 1);
    for row in 0..model.row_count() {
        assert_eq!(model.block_mark(row), HiddenBlockKind::None);
        assert_eq!(
            hidden_block_after(&grouped_only, row as isize),
            HiddenBlockKind::None
        );
    }

    let mixed = load(
        "[Events]\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,[hidden],0,0,0,,filtered_top\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Closed\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_closed],0,0,0,,member\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,shown\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,[hidden],0,0,0,,filtered_mid\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,end\n",
    );
    model.set_document(&mixed, None);
    assert!(is_filtered(&mixed));
    assert!(model.is_filtered());
    assert_eq!(model.header_block(), HiddenBlockKind::Hidden);
    assert!(model.group_closed(1));
    assert_eq!(model.block_mark(1), HiddenBlockKind::None);
    assert_eq!(hidden_block_after(&mixed, 1), HiddenBlockKind::None);
    assert_eq!(model.block_mark(3), HiddenBlockKind::Hidden);
    assert_eq!(hidden_block_after(&mixed, 3), HiddenBlockKind::Hidden);

    let adjacent = load(
        "[Events]\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Closed\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_closed],0,0,0,,m1\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,[tree_closed],0,0,0,,m2\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,[hidden],0,0,0,,f1\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,[hidden],0,0,0,,f2\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,tail\n",
    );
    let mut session = DocumentSession::new(adjacent, false);
    model.set_document(session.document(), None);
    assert!(is_filtered(session.document()));
    assert!(model.is_filtered());
    assert!(model.group_closed(0));
    assert_eq!(model.block_mark(0), HiddenBlockKind::Hidden);
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Hidden
    );

    toggle_hidden_block(&mut session, 0).expect("reveal adjacent filter block");
    assert_eq!(hidden_str(&session), "vhhbbv");
    model.set_document(session.document(), None);
    assert!(model.group_closed(0));
    assert_eq!(model.block_mark(0), HiddenBlockKind::Revealed);
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Revealed
    );
    assert_eq!(model.block_mark(3), HiddenBlockKind::None);
    assert_eq!(
        hidden_block_after(session.document(), 3),
        HiddenBlockKind::None
    );

    toggle_hidden_block(&mut session, 0).expect("re-hide adjacent filter block");
    assert_eq!(hidden_str(&session), "vhhhhv");
    model.set_document(session.document(), None);
    assert!(model.group_closed(0));
    assert_eq!(model.block_mark(0), HiddenBlockKind::Hidden);
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Hidden
    );
}
